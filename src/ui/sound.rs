//! 타이머 종류별 알림 소리 합성·비차단 재생(N12c 요구 6).
//! - 외부 오디오 파일·전역 OS 설정 없이 메모리 PCM WAV를 합성한다.
//! - Windows: 전용 백그라운드 스레드에서 `PlaySoundW(SND_MEMORY | SND_SYNC | SND_NODEFAULT)`.
//! - macOS: 전용 백그라운드 스레드에서 임시 WAV + `/usr/bin/afplay` 실행 후 삭제.
//! - Linux/기타: 안전 no-op.
//! - `SEAL_TIMER_SOUND_LOG=<경로>` 설정 시 재생 요청(종류·프로파일·켜짐/꺼짐·실제 재생 여부)을 기록한다.

#[cfg(any(windows, target_os = "macos", test))]
use std::f32::consts::TAU;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{SystemTime, UNIX_EPOCH};

use seal_timer::schedule::ScheduleKind;

pub const SOUND_LOG_ENV: &str = "SEAL_TIMER_SOUND_LOG";
#[cfg(any(windows, target_os = "macos", test))]
pub const SAMPLE_RATE: u32 = 44_100;

#[cfg(any(windows, target_os = "macos", test))]
struct ToneSeg {
    /// `0.0`이면 무음 구간.
    freq_hz: f32,
    duration_ms: u32,
}

pub fn kind_slug(kind: ScheduleKind) -> &'static str {
    match kind {
        ScheduleKind::Countdown => "countdown",
        ScheduleKind::Interval => "interval",
        ScheduleKind::Alarm => "alarm",
    }
}

pub fn profile_name(kind: ScheduleKind) -> &'static str {
    match kind {
        ScheduleKind::Countdown => "countdown_rise",
        ScheduleKind::Interval => "interval_pulse",
        ScheduleKind::Alarm => "alarm_chime",
    }
}

#[cfg(any(windows, target_os = "macos", test))]
fn pattern(kind: ScheduleKind) -> &'static [ToneSeg] {
    match kind {
        // 카운트다운: 2음 상승(C5 → G5)
        ScheduleKind::Countdown => &[
            ToneSeg {
                freq_hz: 523.25,
                duration_ms: 110,
            },
            ToneSeg {
                freq_hz: 0.0,
                duration_ms: 25,
            },
            ToneSeg {
                freq_hz: 783.99,
                duration_ms: 180,
            },
        ],
        // 반복: 짧고 경쾌한 2연 펄스(A5 × 2)
        ScheduleKind::Interval => &[
            ToneSeg {
                freq_hz: 880.0,
                duration_ms: 65,
            },
            ToneSeg {
                freq_hz: 0.0,
                duration_ms: 55,
            },
            ToneSeg {
                freq_hz: 880.0,
                duration_ms: 65,
            },
        ],
        // 알람: 밝은 3음 차임(E5 → G#5 → B5)
        ScheduleKind::Alarm => &[
            ToneSeg {
                freq_hz: 659.25,
                duration_ms: 110,
            },
            ToneSeg {
                freq_hz: 0.0,
                duration_ms: 25,
            },
            ToneSeg {
                freq_hz: 830.61,
                duration_ms: 110,
            },
            ToneSeg {
                freq_hz: 0.0,
                duration_ms: 25,
            },
            ToneSeg {
                freq_hz: 987.77,
                duration_ms: 220,
            },
        ],
    }
}

/// 44.1kHz 16-bit 모노 PCM WAV 바이트를 합성한다(부드러운 어택·릴리즈 엔벨로프, 과도한 볼륨 방지).
#[cfg(any(windows, target_os = "macos", test))]
pub fn synthesize_wav(kind: ScheduleKind) -> Vec<u8> {
    let segs = pattern(kind);
    let total_samples: usize = segs
        .iter()
        .map(|s| (SAMPLE_RATE as usize * s.duration_ms as usize) / 1000)
        .sum();
    let data_bytes = (total_samples * 2) as u32;
    let riff_size = 36 + data_bytes;

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    let ramp = (SAMPLE_RATE as usize * 8) / 1000; // 8ms 부드러운 페이드
    let gain = 0.24_f32;
    for seg in segs {
        let count = (SAMPLE_RATE as usize * seg.duration_ms as usize) / 1000;
        if seg.freq_hz <= 0.0 {
            out.resize(out.len() + count * 2, 0);
            continue;
        }
        let fade = ramp.min(count / 3).max(1);
        for i in 0..count {
            let env = if i < fade {
                i as f32 / fade as f32
            } else if i + fade >= count {
                (count - 1 - i) as f32 / fade as f32
            } else {
                1.0
            };
            let t = i as f32 / SAMPLE_RATE as f32;
            let raw =
                (TAU * seg.freq_hz * t).sin() * 0.8 + (TAU * seg.freq_hz * 2.0 * t).sin() * 0.2;
            let sample = (raw * env * gain * i16::MAX as f32).round() as i16;
            out.extend_from_slice(&sample.to_le_bytes());
        }
    }
    out
}

/// 발화 시 소리 설정(`sound_on`)을 해석해 비차단 재생하고 선택적 로그(`SEAL_TIMER_SOUND_LOG`)를 남긴다.
/// `sound_on == false`이면 절대 재생하지 않는다.
pub fn handle_fired(kind: ScheduleKind, sound_on: bool) {
    let log_path = std::env::var_os(SOUND_LOG_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    handle_fired_with(kind, sound_on, log_path.as_deref(), enqueue_play);
}

fn handle_fired_with(
    kind: ScheduleKind,
    sound_on: bool,
    log_path: Option<&Path>,
    play_fn: impl FnOnce(ScheduleKind),
) {
    if sound_on {
        play_fn(kind);
    }
    if let Some(p) = log_path {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(
                f,
                "ts_ms={ts} kind={} profile={} sound={} played={}",
                kind_slug(kind),
                profile_name(kind),
                sound_on,
                sound_on,
            );
        }
    }
}

fn enqueue_play(kind: ScheduleKind) {
    static AUDIO_TX: OnceLock<SyncSender<ScheduleKind>> = OnceLock::new();
    let tx = AUDIO_TX.get_or_init(|| {
        let (tx, rx) = sync_channel::<ScheduleKind>(8);
        let _ = std::thread::Builder::new()
            .name("seal-timer-audio".into())
            .spawn(move || {
                while let Ok(k) = rx.recv() {
                    play_blocking(k);
                }
            });
        tx
    });
    // UI 스레드를 절대 막지 않는다.
    let _ = tx.try_send(kind);
}

#[cfg(windows)]
fn cached_wav_u16(kind: ScheduleKind) -> &'static [u16] {
    static COUNTDOWN: OnceLock<Vec<u16>> = OnceLock::new();
    static INTERVAL: OnceLock<Vec<u16>> = OnceLock::new();
    static ALARM: OnceLock<Vec<u16>> = OnceLock::new();
    let slot = match kind {
        ScheduleKind::Countdown => &COUNTDOWN,
        ScheduleKind::Interval => &INTERVAL,
        ScheduleKind::Alarm => &ALARM,
    };
    slot.get_or_init(|| {
        let bytes = synthesize_wav(kind);
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_ne_bytes(*c))
            .collect()
    })
}

#[cfg(windows)]
fn play_blocking(kind: ScheduleKind) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
    use windows::core::PCWSTR;
    let wav = cached_wav_u16(kind);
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

#[cfg(target_os = "macos")]
fn cached_wav_bytes(kind: ScheduleKind) -> &'static [u8] {
    static COUNTDOWN: OnceLock<Vec<u8>> = OnceLock::new();
    static INTERVAL: OnceLock<Vec<u8>> = OnceLock::new();
    static ALARM: OnceLock<Vec<u8>> = OnceLock::new();
    let slot = match kind {
        ScheduleKind::Countdown => &COUNTDOWN,
        ScheduleKind::Interval => &INTERVAL,
        ScheduleKind::Alarm => &ALARM,
    };
    slot.get_or_init(|| synthesize_wav(kind))
}

#[cfg(target_os = "macos")]
fn play_blocking(kind: ScheduleKind) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!(
        "seal-timer-sound-{}-{}-{seq}.wav",
        std::process::id(),
        kind_slug(kind)
    ));
    if std::fs::write(&tmp, cached_wav_bytes(kind)).is_ok() {
        let _ = std::process::Command::new("/usr/bin/afplay")
            .arg(&tmp)
            .status();
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn play_blocking(kind: ScheduleKind) {
    let _ = kind;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn parse_samples(wav: &[u8]) -> Vec<i16> {
        assert!(wav.len() >= 44);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1, "PCM");
        assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 1, "mono");
        assert_eq!(
            u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]),
            SAMPLE_RATE
        );
        assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16, "16-bit");
        assert_eq!(&wav[36..40], b"data");
        let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
        assert_eq!(wav.len(), 44 + data_len);
        assert_eq!(wav.len() % 2, 0);
        wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c))
            .collect()
    }

    fn zero_crossings_hz(samples: &[i16]) -> f32 {
        let crossings = samples
            .windows(2)
            .filter(|w| (w[0] <= 0 && w[1] > 0) || (w[0] >= 0 && w[1] < 0))
            .count();
        (crossings as f32 * SAMPLE_RATE as f32) / (2.0 * samples.len() as f32)
    }

    #[test]
    fn synthesized_wavs_are_valid_comfortable_and_distinct_per_kind() {
        let cd = synthesize_wav(ScheduleKind::Countdown);
        let iv = synthesize_wav(ScheduleKind::Interval);
        let al = synthesize_wav(ScheduleKind::Alarm);
        assert_ne!(cd, iv);
        assert_ne!(cd, al);
        assert_ne!(iv, al);

        let mut freqs = Vec::new();
        for (kind, wav) in [
            (ScheduleKind::Countdown, &cd),
            (ScheduleKind::Interval, &iv),
            (ScheduleKind::Alarm, &al),
        ] {
            let s = parse_samples(wav);
            let ms = (s.len() * 1000) / SAMPLE_RATE as usize;
            assert!(
                (150..=700).contains(&ms),
                "{kind:?} duration {ms}ms out of range"
            );
            let peak = s.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
            assert!(
                peak > 1500 && peak < 16_000,
                "{kind:?} peak {peak} not comfortable"
            );
            // 첫 음 안정 구간(15ms..55ms)의 추정 주파수
            let a = (SAMPLE_RATE as usize * 15) / 1000;
            let b = (SAMPLE_RATE as usize * 55) / 1000;
            freqs.push(zero_crossings_hz(&s[a..b]));
        }
        // Countdown(523Hz) < Alarm(659Hz) < Interval(880Hz)
        assert!(
            freqs[0] + 60.0 < freqs[2] && freqs[2] + 100.0 < freqs[1],
            "distinct first-note frequencies expected: {freqs:?}"
        );
    }

    #[test]
    fn sound_off_never_plays_and_logs_played_false() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("sound.log");
        let calls = AtomicUsize::new(0);

        handle_fired_with(ScheduleKind::Countdown, false, Some(&log), |_| {
            calls.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(calls.load(Ordering::SeqCst), 0, "sound=false must not play");

        handle_fired_with(ScheduleKind::Interval, true, Some(&log), |_| {
            calls.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1, "sound=true must play once");

        handle_fired_with(ScheduleKind::Alarm, true, Some(&log), |_| {
            calls.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let text = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(
            lines[0].contains("kind=countdown profile=countdown_rise sound=false played=false")
        );
        assert!(lines[1].contains("kind=interval profile=interval_pulse sound=true played=true"));
        assert!(lines[2].contains("kind=alarm profile=alarm_chime sound=true played=true"));
    }
}
