use crate::config::STT_RATE;

pub fn pcm_from_wav(wav: &[u8]) -> Result<Vec<i16>, String> {
    const BAD: &str = "Нужен WAV 16 бит";
    if wav.len() < 44 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err(BAD.into());
    }
    let (mut channels, mut rate, mut bits, mut format) = (0u16, 0u32, 0u16, 0u16);
    let mut pos = 12;
    while pos < wav.len() && wav.len() - pos >= 8 {
        let id = &wav[pos..pos + 4];
        let size = u32::from_le_bytes(wav[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = pos + 8;
        if id == b"fmt " && body + 16 <= wav.len() {
            format = u16::from_le_bytes([wav[body], wav[body + 1]]);
            channels = u16::from_le_bytes([wav[body + 2], wav[body + 3]]);
            rate = u32::from_le_bytes(wav[body + 4..body + 8].try_into().unwrap());
            bits = u16::from_le_bytes([wav[body + 14], wav[body + 15]]);
        } else if id == b"data" {
            if format != 1 || bits != 16 || !(1..=2).contains(&channels) || rate == 0 {
                return Err(BAD.into());
            }
            let end = if size == 0 {
                wav.len()
            } else {
                body.saturating_add(size).min(wav.len())
            };
            let samples: Vec<i16> = wav[body..end]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect();

            let mono: Vec<i16> = if channels == 2 {
                samples
                    .chunks_exact(2)
                    .map(|c| ((c[0] as i32 + c[1] as i32) / 2) as i16)
                    .collect()
            } else {
                samples
            };
            return Ok(resample(&mono, rate as usize));
        }
        pos = body.saturating_add(size).saturating_add(size & 1);
    }
    Err(BAD.into())
}

fn resample(pcm: &[i16], from: usize) -> Vec<i16> {
    const RATE: usize = STT_RATE as usize;
    if from == RATE || pcm.is_empty() {
        return pcm.to_vec();
    }
    let out_len = (pcm.len() as u64 * RATE as u64 / from as u64) as usize;
    let last = pcm.len() - 1;
    (0..out_len)
        .map(|i| {
            let pos = i as f64 * from as f64 / RATE as f64;
            let idx = (pos as usize).min(last);
            let next = (idx + 1).min(last);
            let frac = pos - idx as f64;
            (pcm[idx] as f64 * (1.0 - frac) + pcm[next] as f64 * frac).round() as i16
        })
        .collect()
}
