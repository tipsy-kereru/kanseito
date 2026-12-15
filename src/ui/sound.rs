//! 메모리 PCM WAV 합성·비차단 재생. 선택적 로그의 `played`는 재생 큐 수락 여부다.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(any(windows, target_os = "macos", test))]
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, RecvError, SyncSender, sync_channel};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use seal_timer::schedule::ScheduleKind;
use seal_timer::settings::{AlertTone, Volume};

pub const SOUND_LOG_ENV: &str = "SEAL_TIMER_SOUND_LOG";

// 동시 경보 중 CODE 102가 일반 사이렌보다 우선한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SoundCue {
    Countdown,
    Interval,
    Alarm,
    Failed,
    Approval,
    Ding,
    Siren,
    Code102,
    Code102Loop,
}

impl From<ScheduleKind> for SoundCue {
    fn from(kind: ScheduleKind) -> Self {
        match kind {
            ScheduleKind::Countdown => Self::Countdown,
            ScheduleKind::Interval => Self::Interval,
            ScheduleKind::Alarm => Self::Alarm,
        }
    }
}

impl SoundCue {
    pub fn for_timer(kind: ScheduleKind, tone: AlertTone) -> Self {
        match tone {
            AlertTone::Standard => kind.into(),
            AlertTone::Ding => Self::Ding,
            AlertTone::Siren => Self::Siren,
            AlertTone::Code102 => Self::Code102,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Countdown => "countdown",
            Self::Interval => "interval",
            Self::Alarm => "alarm",
            Self::Failed => "failed",
            Self::Approval => "approval",
            Self::Ding => "ding",
            Self::Siren => "siren",
            Self::Code102 | Self::Code102Loop => "code102",
        }
    }

    pub fn duration_ms(self) -> u32 {
        match self {
            Self::Countdown => 460,
            Self::Interval => 320,
            Self::Alarm => 820,
            Self::Failed => 560,
            Self::Approval => 290,
            Self::Ding => 260,
            Self::Siren => 1900,
            Self::Code102 => 1320,
            Self::Code102Loop => 10565,
        }
    }

    fn profile(self) -> &'static str {
        match self {
            Self::Countdown => "eva_countdown_lock",
            Self::Interval => "eva_interval_telemetry",
            Self::Alarm => "eva_alarm_klaxon",
            Self::Failed => "eva_command_fault",
            Self::Approval => "eva_approval_ping",
            Self::Ding => "glass_ding",
            Self::Siren => "red_alert_sweep",
            Self::Code102 | Self::Code102Loop => "emergency_code_102",
        }
    }
}

// 기존 ScheduleKind 호출자를 위한 호환 API. 앱 내부는 실패·승인을 포함하는 SoundCue를 쓴다.
#[cfg_attr(not(test), expect(dead_code))]
pub fn kind_slug(kind: ScheduleKind) -> &'static str {
    SoundCue::from(kind).slug()
}

#[cfg_attr(not(test), expect(dead_code))]
pub fn profile_name(kind: ScheduleKind) -> &'static str {
    SoundCue::from(kind).profile()
}

#[cfg(any(windows, target_os = "macos", test))]
#[cfg_attr(not(test), expect(dead_code))]
pub fn synthesize_wav(kind: ScheduleKind) -> Vec<u8> {
    synthesize_cue_wav(kind.into())
}

#[expect(dead_code)]
pub fn handle_fired(kind: ScheduleKind, sound_on: bool) {
    handle_event(kind.into(), sound_on);
}

#[cfg(any(windows, target_os = "macos", test))]
pub const SAMPLE_RATE: u32 = 44_100;

// 개인 테마에 설치된 원본 PCM만 사용한다. 외부 파일을 검증 없이 PlaySound에 넘기지 않는다.
#[cfg(any(windows, target_os = "macos", test))]
fn code102_source() -> Option<&'static [u8]> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    static SOURCE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    SOURCE
        .get_or_init(|| {
            let file =
                std::fs::File::open(seal_timer::home().ok()?.join("theme/code102.wav")).ok()?;
            let mut bytes = Vec::new();
            file.take(2_000_000).read_to_end(&mut bytes).ok()?;
            (format!("{:x}", Sha256::digest(&bytes))
                == "9ad2215bc4b83a76cf4a904c52c71f93407c18259e4bacc3af938a05409a3944")
                .then_some(bytes)
        })
        .as_deref()
}

#[cfg(any(windows, target_os = "macos", test))]
fn code102_wav(source: &[u8], cue: SoundCue, volume: Volume) -> Vec<u8> {
    let short = cue == SoundCue::Code102;
    let mut wav = if short {
        // 미리 듣기와 단발 팝업은 두 박자만 재생하고 마지막 20ms를 감쇠한다.
        let n = SAMPLE_RATE * cue.duration_ms() / 1000 * 4;
        let mut clip = source[..44 + n as usize].to_vec();
        clip[4..8].copy_from_slice(&(n + 36).to_le_bytes());
        clip[40..44].copy_from_slice(&n.to_le_bytes());
        clip
    } else {
        source.to_vec()
    };
    if !short && volume == Volume::Normal {
        return wav;
    }
    let gain = match volume {
        Volume::Low => 0.35,
        Volume::Normal => 1.,
        Volume::High => 1.4,
    };
    for (i, sample) in wav[44..]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .rev()
        .enumerate()
    {
        let fade = if short {
            ((i / 2) as f32 / 882.).min(1.)
        } else {
            1.
        };
        *sample =
            ((f32::from(i16::from_le_bytes(*sample)) * gain * fade).round() as i16).to_le_bytes();
    }
    wav
}

/// 44.1 kHz, 16-bit PCM. 합성음은 모노, CODE 102 원음은 스테레오다.
#[cfg(any(windows, target_os = "macos", test))]
pub fn synthesize_cue_wav(cue: SoundCue) -> Vec<u8> {
    synthesize_at(cue, Volume::Normal)
}

#[cfg(any(windows, target_os = "macos", test))]
fn synthesize_at(cue: SoundCue, volume: Volume) -> Vec<u8> {
    use std::f64::consts::TAU;

    // 시작·길이(ms), 시작·목표 주파수(Hz), 활주·감쇠(ms), 진폭
    struct Pulse(u32, u32, f64, f64, f64, f64, f64);
    // 저역의 공명 비율과 어택 질감을 분리해 작은 스피커에서도 리듬과 음정으로 구별한다.
    let (body, index, click, pulses): (f64, f64, f64, &[Pulse]) = match cue {
        SoundCue::Code102 | SoundCue::Code102Loop => {
            return code102_source().map_or_else(
                || synthesize_at(SoundCue::Siren, volume),
                |src| code102_wav(src, cue, volume),
            );
        }
        SoundCue::Ding => (0., 0., 0., &[Pulse(0, 260, 1175., 1175., 1., 69., 0.60)]),
        SoundCue::Siren => (
            0.5,
            0.,
            0.,
            &[
                Pulse(0, 860, 335., 705., 1., 3000., 0.86),
                Pulse(1040, 860, 335., 705., 1., 3000., 0.86),
            ],
        ),
        SoundCue::Countdown => (
            0.5,
            0.82,
            0.16,
            &[
                Pulse(0, 84, 493., 587., 11., 47., 0.75),
                Pulse(90, 370, 784., 880., 16., 145., 0.90),
            ],
        ),
        SoundCue::Interval => (
            0.75,
            0.42,
            0.09,
            &[
                Pulse(0, 100, 1319., 1175., 7., 36., 0.62),
                Pulse(130, 190, 1568., 1319., 9., 60., 0.67),
            ],
        ),
        SoundCue::Alarm => (
            0.506,
            1.28,
            0.20,
            &[
                Pulse(0, 190, 611., 622., 6., 230., 0.96),
                Pulse(260, 190, 611., 622., 6., 230., 0.96),
                Pulse(520, 300, 739., 831., 24., 226., 1.0),
            ],
        ),
        SoundCue::Failed => (
            0.707,
            1.52,
            0.19,
            &[
                Pulse(0, 200, 415., 370., 12., 127., 0.92),
                Pulse(220, 340, 294., 220., 18., 164., 1.0),
            ],
        ),
        SoundCue::Approval => (
            0.5,
            0.24,
            0.06,
            &[Pulse(0, 290, 988., 1175., 14., 94., 0.48)],
        ),
    };
    fn frames(ms: u32) -> u32 {
        SAMPLE_RATE * ms / 1000
    }
    fn smooth(z: f64) -> f64 {
        let u = z.min(1.0);
        u * u * (3.0 - 2.0 * u)
    }
    let data_bytes = 2 * pulses.last().map_or(0, |p| frames(p.0) + frames(p.1));
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    let amplitude = match volume {
        Volume::Low => 7000.,
        Volume::Normal => 20000.,
        Volume::High => 28000.,
    };
    let rate = f64::from(SAMPLE_RATE);
    for &Pulse(start, length, f0, f1, glide, decay, gain) in pulses {
        out.resize(44 + 2 * frames(start) as usize, 0);
        let n = frames(length);
        let (mut prev, mut hp) = (0., 0.);
        for j in 0..n {
            let t = f64::from(j) / rate;
            let m = 1000.0 * t;
            // 순간 주파수가 아니라 지수 활주의 적분으로 위상을 구한다.
            let phi = if cue == SoundCue::Siren {
                // 한 번 부드럽게 상승했다 하강하는 주파수 곡선을 적분한다.
                let sweep = TAU * 1000. / f64::from(length);
                TAU * (f0 * t + (f1 - f0) * (t - (sweep * t).sin() / sweep) / 2.)
            } else {
                TAU * (f1 * t + (f0 - f1) * (glide / 1000.) * (1. - (-m / glide).exp()))
            };
            let e = (-m / decay).exp();
            let metal = (2.71 * phi + index * (-m / 32.).exp() * (1.46 * phi).sin()).sin();
            let resonance = (body * phi).sin() * smooth(m / 12.);
            let carrier = match cue {
                SoundCue::Alarm | SoundCue::Failed | SoundCue::Siren => {
                    phi.sin() + 0.32 * (3. * phi).sin() + 0.15 * (5. * phi).sin()
                }
                _ => phi.sin(),
            };
            let gate = match cue {
                SoundCue::Siren => smooth(m / 68.) * (0.93 + 0.07 * (TAU * 5.5 * t).cos()),
                SoundCue::Alarm => 0.81 + 0.19 * (TAU * 19. * t).cos(),
                SoundCue::Failed => 0.80 + 0.20 * (TAU * 24. * t).cos(),
                _ => 1.,
            };
            let tick = ((TAU * 3230. * t).sin() + 0.62 * (TAU * 4817. * t).sin()
                - 0.37 * (TAU * 6133. * t).sin())
                * (-m / 2.8).exp();
            let raw = match cue {
                SoundCue::Ding => gain * e * (phi.sin() + 0.18 * e * (2.76 * phi).sin()),
                SoundCue::Siren => {
                    gain * gate * e * (0.80 * carrier + 0.28 * resonance + 0.14 * (2. * phi).sin())
                }
                _ => {
                    gain * (gate
                        * e
                        * (0.64 * carrier + 0.27 * resonance + 0.15 * (2. * phi).sin())
                        + e * e * (0.20 * metal + 0.05 * (4.09 * phi).sin())
                        + click * tick)
                }
            };
            hp = raw - prev + 0.997 * hp;
            prev = raw;
            let value = amplitude
                * (1.18 * hp).tanh()
                * smooth(m / 3.)
                * smooth(f64::from(n - 1 - j) * 1000. / rate / 24.);
            out.extend_from_slice(&(value.round() as i16).to_le_bytes());
        }
    }
    out
}

fn log_path() -> Option<PathBuf> {
    std::env::var_os(SOUND_LOG_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub fn handle_event(cue: SoundCue, sound_on: bool) {
    handle_event_at(cue, sound_on, Volume::Normal);
}

pub fn handle_event_at(cue: SoundCue, sound_on: bool, volume: Volume) {
    handle_event_with(cue, sound_on, log_path().as_deref(), |cue| {
        AUDIO_TX.try_send(AudioRequest::Event(cue, volume)).is_ok()
    });
}

fn handle_event_with(
    cue: SoundCue,
    sound_on: bool,
    path: Option<&Path>,
    play: impl FnOnce(SoundCue) -> bool,
) {
    let played = sound_on && play(cue);
    log_request(path, cue, sound_on, played, "event");
}

pub fn preview(cue: SoundCue, volume: Volume) {
    preview_with(cue, log_path().as_deref(), |cue| {
        AUDIO_TX
            .try_send(AudioRequest::Preview(cue, volume))
            .is_ok()
    });
}

fn preview_with(cue: SoundCue, path: Option<&Path>, play: impl FnOnce(SoundCue) -> bool) {
    log_request(path, cue, true, play(cue), "preview");
}

fn log_request(path: Option<&Path>, cue: SoundCue, sound: bool, played: bool, source: &str) {
    if let Some(path) = path
        && let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path)
    {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let _ = writeln!(
            f,
            "ts_ms={ts} kind={} profile={} sound={sound} played={played} source={source}",
            cue.slug(),
            cue.profile()
        );
    }
}

enum AudioRequest {
    Event(SoundCue, Volume),
    Preview(SoundCue, Volume),
    // 알림창의 현재 상태만 읽고 반복 재생은 큐에 쌓지 않는다.
    Refresh,
}
static SIREN: Mutex<Option<(SoundCue, Volume)>> = Mutex::new(None);
static AUDIO_TX: LazyLock<SyncSender<AudioRequest>> = LazyLock::new(|| {
    let (tx, rx) = sync_channel(8);
    let _ = std::thread::Builder::new()
        .name("seal-timer-audio".into())
        .spawn(move || {
            let mut request = rx.recv();
            while let Ok(job) = request {
                match job {
                    AudioRequest::Event(cue, volume) => play_blocking(cue, volume),
                    AudioRequest::Preview(cue, volume) => {
                        // 새 미리 듣기가 이전 미리 듣기를 바로 대체하게 한다.
                        #[cfg(windows)]
                        play_windows(cue, volume, windows::Win32::Media::Audio::SND_ASYNC);
                        #[cfg(not(windows))]
                        play_blocking(cue, volume);
                    }
                    AudioRequest::Refresh => {}
                }
                // 첫 실행과 연속 변경에서 대기 중인 신호를 먼저 소비해 같은 사이렌을 재시작하지 않는다.
                let siren = *SIREN.lock().unwrap();
                request = match (rx.try_recv(), siren) {
                    (Ok(next), _) => Ok(next),
                    (_, Some(v)) => siren_until_request(v, &rx),
                    (_, None) => rx.recv(),
                };
            }
        });
    tx
});

pub fn set_siren(sound: Option<(SoundCue, Volume)>) {
    let mut current = SIREN.lock().unwrap();
    if *current != sound {
        *current = sound;
        // 큐가 가득 차도 작업자가 다음 요청 처리 전에 최신 상태를 확인한다.
        let _ = AUDIO_TX.try_send(AudioRequest::Refresh);
    }
}

#[cfg(any(windows, target_os = "macos", test))]
const CUE_COUNT: usize = SoundCue::Code102Loop as usize + 1;
#[cfg(any(windows, target_os = "macos", test))]
type Cache<T> = [[OnceLock<Vec<T>>; 3]; CUE_COUNT];

#[cfg(any(windows, test))]
fn cached_wav_u16(cue: SoundCue, volume: Volume) -> &'static [u16] {
    static SLOTS: Cache<u16> = [const { [const { OnceLock::new() }; 3] }; CUE_COUNT];
    SLOTS[cue as usize][volume as usize].get_or_init(|| {
        synthesize_at(cue, volume)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_ne_bytes(*c))
            .collect()
    })
}

#[cfg(windows)]
fn play_windows(
    cue: SoundCue,
    volume: Volume,
    mode: windows::Win32::Media::Audio::SND_FLAGS,
) -> bool {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT};
    use windows::core::PCWSTR;
    let wav = cached_wav_u16(cue, volume);
    // SAFETY: 정렬된 'static PCM 버퍼가 비동기 반복을 중지할 때까지 유효하다.
    unsafe {
        PlaySoundW(
            PCWSTR(wav.as_ptr()),
            None,
            SND_MEMORY | mode | SND_NODEFAULT,
        )
        .as_bool()
    }
}

#[cfg(windows)]
fn play_blocking(cue: SoundCue, volume: Volume) {
    play_windows(cue, volume, windows::Win32::Media::Audio::SND_SYNC);
}

#[cfg(windows)]
fn siren_until_request(
    (cue, volume): (SoundCue, Volume),
    rx: &Receiver<AudioRequest>,
) -> Result<AudioRequest, RecvError> {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_LOOP, SND_SYNC};
    use windows::core::PCWSTR;
    let played = play_windows(cue, volume, SND_ASYNC | SND_LOOP);
    log_request(log_path().as_deref(), cue, true, played, "loop_start");
    let next = rx.recv();
    // SAFETY: null은 이 프로세스의 PlaySound 재생 중지를 뜻한다.
    let stopped = unsafe { PlaySoundW(PCWSTR::null(), None, SND_SYNC).as_bool() };
    log_request(log_path().as_deref(), cue, false, stopped, "loop_stop");
    next
}

#[cfg(any(target_os = "macos", test))]
fn cached_wav_bytes(cue: SoundCue, volume: Volume) -> &'static [u8] {
    static SLOTS: Cache<u8> = [const { [const { OnceLock::new() }; 3] }; CUE_COUNT];
    SLOTS[cue as usize][volume as usize].get_or_init(|| synthesize_at(cue, volume))
}

#[cfg(target_os = "macos")]
fn sound_file(cue: SoundCue, volume: Volume) -> std::io::Result<tempfile::NamedTempFile> {
    let mut tmp = tempfile::Builder::new()
        .prefix("seal-timer-sound-")
        .suffix(".wav")
        .tempfile()?;
    tmp.write_all(cached_wav_bytes(cue, volume))?;
    tmp.flush()?;
    Ok(tmp)
}

#[cfg(target_os = "macos")]
fn play_blocking(cue: SoundCue, volume: Volume) {
    if let Ok(tmp) = sound_file(cue, volume) {
        let _ = std::process::Command::new("/usr/bin/afplay")
            .arg(tmp.path())
            .status();
    }
}

#[cfg(target_os = "macos")]
fn siren_until_request(
    (cue, volume): (SoundCue, Volume),
    rx: &Receiver<AudioRequest>,
) -> Result<AudioRequest, RecvError> {
    use std::sync::mpsc::RecvTimeoutError;
    let Ok(tmp) = sound_file(cue, volume) else {
        return rx.recv();
    };
    while let Ok(mut child) = std::process::Command::new("/usr/bin/afplay")
        .arg(tmp.path())
        .spawn()
    {
        loop {
            match rx.recv_timeout(std::time::Duration::from_millis(35)) {
                Err(RecvTimeoutError::Timeout) => match child.try_wait() {
                    Ok(None) => continue,
                    Ok(Some(status)) if status.success() => break,
                    _ => return rx.recv(),
                },
                next => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return next.map_err(|_| RecvError);
                }
            }
        }
    }
    rx.recv()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn play_blocking(_: SoundCue, _: Volume) {}

#[cfg(not(any(windows, target_os = "macos")))]
fn siren_until_request(
    _: (SoundCue, Volume),
    rx: &Receiver<AudioRequest>,
) -> Result<AudioRequest, RecvError> {
    rx.recv()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_are_distinct_deterministic_pcm_with_soft_edges_and_headroom() {
        let mut previous = Vec::new();
        for (cue, frames, duration) in [
            (SoundCue::Countdown, 20286usize, 380..=520),
            (SoundCue::Interval, 14112, 260..=380),
            (SoundCue::Alarm, 36162, 650..=950),
            (SoundCue::Failed, 24696, 420..=620),
            (SoundCue::Approval, 12789, 220..=360),
            (SoundCue::Ding, 11466, 220..=300),
            (SoundCue::Siren, 83790, 1800..=2000),
        ] {
            let wav = synthesize_cue_wav(cue);
            assert_eq!(wav.len(), 44 + frames * 2);
            assert_eq!(
                frames * 1000,
                cue.duration_ms() as usize * SAMPLE_RATE as usize
            );
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(&wav[4..8], &((wav.len() - 8) as u32).to_le_bytes());
            assert_eq!(&wav[8..24], b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
            assert_eq!(&wav[24..28], &44100u32.to_le_bytes());
            assert_eq!(&wav[28..32], &88200u32.to_le_bytes());
            assert_eq!(&wav[32..40], b"\x02\0\x10\0data");
            assert_eq!(&wav[40..44], &((frames * 2) as u32).to_le_bytes());
            assert!(duration.contains(&(frames * 1000 / 44100)));
            let samples = wav[44..].as_chunks::<2>().0;
            let mut sum = 0i64;
            let mut peak = 0;
            for (i, bytes) in samples.iter().enumerate() {
                let sample = i16::from_le_bytes(*bytes);
                sum += i64::from(sample);
                peak = peak.max(sample.unsigned_abs());
                if i < 16 || i >= frames - 16 {
                    assert!(sample.unsigned_abs() < 500, "{cue:?} edge {i}");
                }
            }
            assert_eq!(samples[0], [0, 0]);
            assert_eq!(samples[frames - 1], [0, 0]);
            assert!(
                (2000..=22000).contains(&peak) && peak < 31000,
                "{cue:?}: {peak}"
            );
            assert!(sum.abs() < 150 * frames as i64, "{cue:?}: DC offset");
            assert!(wav == synthesize_cue_wav(cue));
            assert!(cached_wav_bytes(cue, Volume::Normal) == wav);
            assert!(
                cached_wav_u16(cue, Volume::Normal)
                    .iter()
                    .flat_map(|w| w.to_ne_bytes())
                    .eq(wav.iter().copied())
            );
            assert!(!previous.contains(&wav));
            previous.push(wav);
        }
    }

    #[test]
    fn alert_pulses_leave_silence_and_approval_stays_quiet() {
        let energy = |cue, start_ms, end_ms| {
            let wav = synthesize_cue_wav(cue);
            let pos = |ms: usize| 44 + (ms * SAMPLE_RATE as usize / 1000) * 2;
            wav[pos(start_ms)..pos(end_ms)]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&v| i64::from(i16::from_le_bytes(v)).pow(2))
                .sum::<i64>()
        };
        for (cue, from, to) in [
            (SoundCue::Countdown, 84, 90),
            (SoundCue::Interval, 100, 130),
            (SoundCue::Alarm, 190, 260),
            (SoundCue::Alarm, 450, 520),
            (SoundCue::Failed, 200, 220),
            (SoundCue::Siren, 860, 1040),
        ] {
            assert_eq!(energy(cue, from, to), 0);
            assert!(energy(cue, to, to + 40) > 0);
        }
        assert!(energy(SoundCue::Approval, 0, 180) * 2 < energy(SoundCue::Alarm, 0, 180));
    }

    #[test]
    fn code102_keeps_stereo_source_and_limits_the_preview() {
        let loop_cue = SoundCue::Code102Loop;
        let Some(source) = code102_source() else {
            assert!(
                synthesize_at(loop_cue, Volume::Normal)
                    == synthesize_at(SoundCue::Siren, Volume::Normal)
            );
            return;
        };
        assert_eq!(u16::from_le_bytes(source[22..24].try_into().unwrap()), 2);
        assert_eq!(
            u32::from_le_bytes(source[24..28].try_into().unwrap()),
            SAMPLE_RATE
        );
        assert_eq!(source.len(), 44 + 465920 * 4);
        assert!(synthesize_at(loop_cue, Volume::Normal) == source);
        assert!(
            cached_wav_u16(loop_cue, Volume::Normal)
                .iter()
                .flat_map(|v| v.to_ne_bytes())
                .eq(source.iter().copied())
        );
        let clip = synthesize_at(SoundCue::Code102, Volume::Normal);
        assert_eq!(clip.len(), 44 + 58212 * 4);
        assert_eq!(
            u32::from_le_bytes(clip[40..44].try_into().unwrap()),
            58212 * 4
        );
        assert!(clip[44..44 + 57330 * 4] == source[44..44 + 57330 * 4]);
        assert_eq!(&clip[clip.len() - 4..], &[0; 4]);
        let peaks = [Volume::Low, Volume::Normal, Volume::High].map(|volume| {
            cached_wav_bytes(loop_cue, volume)[44..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b).unsigned_abs())
                .max()
                .unwrap()
        });
        assert_eq!(peaks, [4307, 12306, 17228]);
    }

    #[test]
    fn volume_steps_are_distinct_and_peak_bounded() {
        for cue in [SoundCue::Ding, SoundCue::Countdown, SoundCue::Siren] {
            let [low, normal, high] = [Volume::Low, Volume::Normal, Volume::High].map(|volume| {
                cached_wav_bytes(cue, volume)[44..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|bytes| i16::from_le_bytes(*bytes).unsigned_abs())
                    .max()
                    .unwrap()
            });
            assert!(low > 0 && low < normal / 2 && normal < high && high <= 28000);
        }
    }

    #[test]
    fn schedule_api_maps_to_the_same_cues() {
        for (kind, cue, slug, profile) in [
            (
                ScheduleKind::Countdown,
                SoundCue::Countdown,
                "countdown",
                "eva_countdown_lock",
            ),
            (
                ScheduleKind::Interval,
                SoundCue::Interval,
                "interval",
                "eva_interval_telemetry",
            ),
            (
                ScheduleKind::Alarm,
                SoundCue::Alarm,
                "alarm",
                "eva_alarm_klaxon",
            ),
        ] {
            assert_eq!(SoundCue::from(kind), cue);
            assert_eq!(kind_slug(kind), slug);
            assert_eq!(profile_name(kind), profile);
            assert!(synthesize_wav(kind) == synthesize_cue_wav(cue));
        }
    }

    #[test]
    fn mute_skips_playback_and_logs_distinguish_rejection_from_mute() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("sound.log");
        handle_event_with(SoundCue::Failed, false, Some(&log), |_| panic!("muted"));
        let (tx, rx) = sync_channel(1);
        for cue in [SoundCue::Failed, SoundCue::Approval] {
            for _ in 0..2 {
                let play = |c| tx.try_send(c).is_ok();
                if cue == SoundCue::Failed {
                    handle_event_with(cue, true, Some(&log), play);
                } else {
                    preview_with(cue, Some(&log), play);
                }
            }
            assert_eq!(rx.try_recv(), Ok(cue));
        }
        let text = std::fs::read_to_string(log).unwrap();
        let lines: Vec<_> = text
            .lines()
            .map(|line| {
                let (ts, rest) = line.split_once(' ').unwrap();
                assert!(ts.strip_prefix("ts_ms=").unwrap().parse::<u64>().is_ok());
                rest
            })
            .collect();
        assert_eq!(
            lines,
            [
                "kind=failed profile=eva_command_fault sound=false played=false source=event",
                "kind=failed profile=eva_command_fault sound=true played=true source=event",
                "kind=failed profile=eva_command_fault sound=true played=false source=event",
                "kind=approval profile=eva_approval_ping sound=true played=true source=preview",
                "kind=approval profile=eva_approval_ping sound=true played=false source=preview",
            ]
        );
    }
}
