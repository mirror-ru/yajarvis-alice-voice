mod common;

use common::{settings, wav};
use serde_json::json;
use station_voice_rs::{audio::pcm_from_wav, config::setting, text::split_text};
use std::sync::Arc;
use tokio::sync::Mutex;

// --- split_text ---

#[test]
fn short_text_stays_whole() {
    assert_eq!(split_text("  Раз. Два. Три.  ", 700), ["Раз. Два. Три."]);
}

#[test]
fn sentences_are_grouped_up_to_limit() {
    assert_eq!(split_text("Раз. Два. Три.", 9), ["Раз. Два.", "Три."]);
}

#[test]
fn falls_back_to_space_then_hard_cut() {
    assert_eq!(split_text("один два три", 8), ["один", "два три"]);
    assert_eq!(split_text("абвгдежз", 3), ["абв", "где", "жз"]);
}

#[test]
fn parts_respect_limit_and_keep_all_text() {
    let text = "Первое предложение… Второе! Третье? Четвёртое без точки ".repeat(20);
    let parts = split_text(&text, 50);

    assert!(parts.iter().all(|p| !p.is_empty() && p.chars().count() <= 50));
    let squash = |s: &str| s.split_whitespace().collect::<String>();
    assert_eq!(squash(&parts.concat()), squash(&text));
}

#[test]
fn edge_inputs() {
    assert!(split_text("", 10).is_empty());
    assert!(split_text("  \n ", 10).is_empty());
    assert_eq!(split_text("...", 10), ["..."]);
}

// --- настройки ---

#[test]
fn setting_uses_value_or_default() {
    let s = settings("ws://example");
    assert_eq!(setting(&s, "ws_url", "def"), "ws://example");
    assert_eq!(setting(&s, "unknown", "def"), "def");

    let s = Arc::new(Mutex::new(json!({"voice": "", "ws_url": 5})));
    assert_eq!(setting(&s, "voice", "def"), "def");
    assert_eq!(setting(&s, "ws_url", "def"), "def");
}

// --- WAV ---

#[test]
fn stereo_is_mixed_to_mono() {
    let data = wav(2, 16_000, 16, &[100, 200, -100, -300]);
    assert_eq!(pcm_from_wav(&data).unwrap(), [150, -200]);
}

#[test]
fn resamples_48k_to_16k() {
    let data = wav(1, 48_000, 16, &[0, 1, 2, 3, 4, 5]);
    assert_eq!(pcm_from_wav(&data).unwrap(), [0, 3]);
}

/// Ловит переполнение usize только на 32-битной цели (armv7, i686).
#[test]
fn long_recording_is_not_truncated() {
    let data = wav(1, 48_000, 16, &vec![7; 48_000 * 6]);
    assert_eq!(pcm_from_wav(&data).unwrap().len(), 16_000 * 6);
}

#[test]
fn wrong_data_size_is_tolerated() {
    for size in [0, u32::MAX] {
        let mut data = wav(1, 16_000, 16, &[1, 2, 3]);
        data[40..44].copy_from_slice(&size.to_le_bytes());
        assert_eq!(pcm_from_wav(&data).unwrap(), [1, 2, 3]);
    }
}

#[test]
fn unsupported_wav_is_rejected() {
    assert!(pcm_from_wav(&wav(1, 16_000, 8, &[0; 4])).is_err());
    assert!(pcm_from_wav(&wav(3, 16_000, 16, &[0; 6])).is_err());
    assert!(pcm_from_wav(&wav(1, 0, 16, &[0; 4])).is_err());
    assert!(pcm_from_wav(b"RIFF").is_err());
}
