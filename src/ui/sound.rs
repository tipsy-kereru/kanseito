//! 메모리 PCM WAV 합성·비차단 재생. 선택적 로그의 `played`는 재생 큐 수락 여부다.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
#[cfg(any(windows, target_os = "macos", test))]
use std::sync::OnceLock;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{SystemTime, UNIX_EPOCH};

use seal_timer::schedule::ScheduleKind;

pub const SOUND_LOG_ENV: &str = "SEAL_TIMER_SOUND_LOG";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundCue {
    Countdown,
    Interval,
    Alarm,
    Failed,
    Approval,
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
    pub fn slug(self) -> &'static str {
        match self {
            Self::Countdown => "countdown",
            Self::Interval => "interval",
            Self::Alarm => "alarm",
            Self::Failed => "failed",
            Self::Approval => "approval",
        }
    }

    pub fn duration_ms(self) -> u32 {
        match self {
            Self::Countdown => 460,
            Self::Interval => 320,
            Self::Alarm => 820,
            Self::Failed => 560,
            Self::Approval => 290,
        }
    }

    fn profile(self) -> &'static str {
        match self {
            Self::Countdown => "eva_countdown_lock",
            Self::Interval => "eva_interval_telemetry",
            Self::Alarm => "eva_alarm_klaxon",
            Self::Failed => "eva_command_fault",
            Self::Approval => "eva_approval_ping",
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

/// 44.1 kHz, 16-bit 모노 PCM. 펄스마다 위상과 DC 차단 필터를 초기화한다.
#[cfg(any(windows, target_os = "macos", test))]
pub fn synthesize_cue_wav(cue: SoundCue) -> Vec<u8> {
    use std::f64::consts::TAU;

    // 시작·길이(ms), 시작·목표 주파수(Hz), 활주·감쇠(ms), 진폭
    struct Pulse(u32, u32, f64, f64, f64, f64, f64);
    // 저역의 공명 비율과 어택 질감을 분리해 작은 스피커에서도 리듬과 음정으로 구별한다.
    let (body, index, click, pulses): (f64, f64, f64, &[Pulse]) = match cue {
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

    let rate = f64::from(SAMPLE_RATE);
    for &Pulse(start, length, f0, f1, glide, decay, gain) in pulses {
        out.resize(44 + 2 * frames(start) as usize, 0);
        let n = frames(length);
        let (mut prev, mut hp) = (0., 0.);
        for j in 0..n {
            let t = f64::from(j) / rate;
            let m = 1000.0 * t;
            // 순간 주파수가 아니라 지수 활주의 적분으로 위상을 구한다.
            let phi = TAU * (f1 * t + (f0 - f1) * (glide / 1000.) * (1. - (-m / glide).exp()));
            let e = (-m / decay).exp();
            let metal = (2.71 * phi + index * (-m / 32.).exp() * (1.46 * phi).sin()).sin();
            let resonance = (body * phi).sin() * smooth(m / 12.);
            let carrier = match cue {
                SoundCue::Alarm | SoundCue::Failed => {
                    phi.sin() + 0.32 * (3. * phi).sin() + 0.15 * (5. * phi).sin()
                }
                _ => phi.sin(),
            };
            let gate = match cue {
                SoundCue::Alarm => 0.81 + 0.19 * (TAU * 19. * t).cos(),
                SoundCue::Failed => 0.80 + 0.20 * (TAU * 24. * t).cos(),
                _ => 1.,
            };
            let tick = ((TAU * 3230. * t).sin() + 0.62 * (TAU * 4817. * t).sin()
                - 0.37 * (TAU * 6133. * t).sin())
                * (-m / 2.8).exp();
            let raw = gain
                * (gate * e * (0.64 * carrier + 0.27 * resonance + 0.15 * (2. * phi).sin())
                    + e * e * (0.20 * metal + 0.05 * (4.09 * phi).sin())
                    + click * tick);
            hp = raw - prev + 0.997 * hp;
            prev = raw;
            let value = 20000.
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
    handle_event_with(cue, sound_on, log_path().as_deref(), enqueue_play);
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

pub fn preview(cue: SoundCue) {
    preview_with(cue, log_path().as_deref(), enqueue_play);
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

fn enqueue_play(cue: SoundCue) -> bool {
    static AUDIO_TX: LazyLock<SyncSender<SoundCue>> = LazyLock::new(|| {
        let (tx, rx) = sync_channel::<SoundCue>(8);
        let _ = std::thread::Builder::new()
            .name("seal-timer-audio".into())
            .spawn(move || {
                while let Ok(cue) = rx.recv() {
                    play_blocking(cue);
                }
            });
        tx
    });
    AUDIO_TX.try_send(cue).is_ok()
}

#[cfg(any(windows, target_os = "macos", test))]
fn cache_slot<T>(slots: &[OnceLock<Vec<T>>; 5], cue: SoundCue) -> &OnceLock<Vec<T>> {
    let [countdown, interval, alarm, failed, approval] = slots;
    match cue {
        SoundCue::Countdown => countdown,
        SoundCue::Interval => interval,
        SoundCue::Alarm => alarm,
        SoundCue::Failed => failed,
        SoundCue::Approval => approval,
    }
}

#[cfg(any(windows, test))]
fn cached_wav_u16(cue: SoundCue) -> &'static [u16] {
    static SLOTS: [OnceLock<Vec<u16>>; 5] = [const { OnceLock::new() }; 5];
    cache_slot(&SLOTS, cue).get_or_init(|| {
        synthesize_cue_wav(cue)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_ne_bytes(*c))
            .collect()
    })
}

#[cfg(windows)]
fn play_blocking(cue: SoundCue) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
    use windows::core::PCWSTR;
    let wav = cached_wav_u16(cue);
    // SAFETY: `wav`는 `'static` 수명의 2바이트 정렬된 유효한 RIFF/WAVE 버퍼이며
    // `SND_SYNC`로 호출 동안 버퍼가 유지되고 `SND_MEMORY`가 바이트 이미지로 해석한다.
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr()),
            None,
            SND_MEMORY | SND_SYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(any(target_os = "macos", test))]
fn cached_wav_bytes(cue: SoundCue) -> &'static [u8] {
    static SLOTS: [OnceLock<Vec<u8>>; 5] = [const { OnceLock::new() }; 5];
    cache_slot(&SLOTS, cue).get_or_init(|| synthesize_cue_wav(cue))
}

#[cfg(target_os = "macos")]
fn play_blocking(cue: SoundCue) {
    // NamedTempFile은 임의 이름·O_EXCL·0600으로 만들고 afplay 종료 후 삭제된다.
    let Ok(mut tmp) = tempfile::Builder::new()
        .prefix("seal-timer-sound-")
        .suffix(".wav")
        .tempfile()
    else {
        return;
    };
    if tmp.write_all(cached_wav_bytes(cue)).is_ok() && tmp.flush().is_ok() {
        let _ = std::process::Command::new("/usr/bin/afplay")
            .arg(tmp.path())
            .status();
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn play_blocking(_: SoundCue) {}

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
            assert!(cached_wav_bytes(cue) == wav);
            assert!(
                cached_wav_u16(cue)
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
        ] {
            assert_eq!(energy(cue, from, to), 0);
            assert!(energy(cue, to, to + 40) > 0);
        }
        assert!(energy(SoundCue::Approval, 0, 180) * 2 < energy(SoundCue::Alarm, 0, 180));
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
