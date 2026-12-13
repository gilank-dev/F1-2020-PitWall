//! Pure-Rust audio DSP: 85 Hz HPF, preamp & RMS normalization, resampler,
//! FIA Tetra Radio EQ + squelch chirps, MP3 decoding (symphonia), and WAV encoding.

use std::f32::consts::PI;
use std::io::Cursor;

use symphonia::core::audio::sample::Sample as SymSample;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Direct Form II Transposed 2nd-order Biquad IIR filter.
#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    pub fn highpass(sample_rate: f32, freq_hz: f32, q: f32) -> Self {
        let w0 = 2.0 * PI * (freq_hz / sample_rate).clamp(0.0005, 0.48);
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + cos_w) * 0.5) / a0,
            b1: (-(1.0 + cos_w)) / a0,
            b2: ((1.0 + cos_w) * 0.5) / a0,
            a1: (-2.0 * cos_w) / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub fn lowpass(sample_rate: f32, freq_hz: f32, q: f32) -> Self {
        let w0 = 2.0 * PI * (freq_hz / sample_rate).clamp(0.0005, 0.48);
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - cos_w) * 0.5) / a0,
            b1: (1.0 - cos_w) / a0,
            b2: ((1.0 - cos_w) * 0.5) / a0,
            a1: (-2.0 * cos_w) / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub fn peaking_eq(sample_rate: f32, freq_hz: f32, q: f32, gain_db: f32) -> Self {
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (freq_hz / sample_rate).clamp(0.0005, 0.48);
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos_w) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos_w) / a0,
            a2: (1.0 - alpha / a) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    pub fn process_slice(&mut self, buf: &mut [f32]) {
        for s in buf.iter_mut() {
            *s = self.process(*s);
        }
    }
}

pub fn apply_highpass_85hz(samples: &mut [f32], sample_rate: f32) {
    let mut hp = Biquad::highpass(sample_rate, 85.0, 0.707);
    hp.process_slice(samples);
}

pub fn rms_dbfs(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -96.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    if rms <= 1e-5 {
        -96.0
    } else {
        (20.0 * rms.log10()).clamp(-96.0, 0.0)
    }
}

pub fn peak_dbfs(samples: &[f32]) -> f32 {
    let peak = samples.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    if peak <= 1e-5 {
        -96.0
    } else {
        (20.0 * peak.log10()).clamp(-96.0, 0.0)
    }
}

/// Trim leading and trailing dead silence from 16kHz speech buffer (keeps ~140ms natural padding).
pub fn trim_speech_silence(samples_16k: &[f32]) -> Vec<f32> {
    if samples_16k.len() < 3200 {
        return samples_16k.to_vec();
    }
    let mut mags: Vec<f32> = samples_16k.iter().map(|s| s.abs()).collect();
    mags.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p95 = mags[(mags.len() * 95) / 100];
    let thresh = (p95 * 0.09).max(0.006);

    let first = samples_16k.iter().position(|s| s.abs() >= thresh);
    let last = samples_16k.iter().rposition(|s| s.abs() >= thresh);
    let (Some(i0), Some(i1)) = (first, last) else {
        return samples_16k.to_vec();
    };
    let pad = (16_000usize * 140) / 1000;
    let start = i0.saturating_sub(pad);
    let end = (i1 + 1 + pad).min(samples_16k.len());
    if end.saturating_sub(start) >= 2400 {
        samples_16k[start..end].to_vec()
    } else {
        samples_16k.to_vec()
    }
}

/// Apply user preamp gain (0..+24 dB), quiet-mic RMS boost, and soft anti-clip limiting.
pub fn apply_preamp_and_normalize(samples: &mut [f32], gain_db: f32) {
    if samples.is_empty() {
        return;
    }
    let gain_lin = 10.0_f32.powf(gain_db.clamp(-12.0, 24.0) / 20.0);
    for s in samples.iter_mut() {
        *s *= gain_lin;
    }
    // Use 98th percentile magnitude so a single keyboard click or chirp spike never starves speech boost
    let mut mags: Vec<f32> = samples.iter().map(|s| s.abs()).collect();
    mags.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p98 = mags[(mags.len() * 98) / 100];
    if p98 > 0.003 && p98 < 0.28 {
        let boost = (0.48 / p98).min(4.0);
        for s in samples.iter_mut() {
            *s *= boost;
        }
    }
    // Soft-knee limiter at 0.85 so speech never clips harshly
    for s in samples.iter_mut() {
        if s.abs() > 0.85 {
            *s = s.signum() * (0.85 + 0.13 * ((s.abs() - 0.85) / 0.5).tanh());
        }
        *s = s.clamp(-0.98, 0.98);
    }
}

pub fn linear_resample_mono(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if samples.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return samples.to_vec();
    }

    let mut working = samples.to_vec();
    // Anti-alias low-pass before significant downsampling
    if dst_rate < src_rate {
        let cutoff = (dst_rate as f32 * 0.44).max(100.0);
        let mut lp = Biquad::lowpass(src_rate as f32, cutoff, 0.707);
        lp.process_slice(&mut working);
    }

    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((working.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = (pos.floor() as usize).min(working.len() - 1);
        let frac = (pos - idx as f64) as f32;
        let s0 = working[idx];
        let s1 = working[(idx + 1).min(working.len() - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

/// Pure-Rust FIA Digital Tetra Pit-Wall Radio EQ, broadcast AGC, subtle RF floor, and anti-click fade.
pub fn apply_fia_radio_dsp(samples: &[f32], sample_rate: f32, radio_fx: bool) -> Vec<f32> {
    if samples.len() < 32 {
        return samples.to_vec();
    }
    let mut y = samples.to_vec();

    if radio_fx {
        // 4th-order bandpass (350 Hz - 3600 Hz) + +4.2 dB 1.65 kHz presence cut-through
        let mut hp1 = Biquad::highpass(sample_rate, 350.0, 0.707);
        let mut hp2 = Biquad::highpass(sample_rate, 350.0, 0.707);
        let mut lp1 = Biquad::lowpass(sample_rate, 3600.0, 0.707);
        let mut lp2 = Biquad::lowpass(sample_rate, 3600.0, 0.707);
        let mut eq = Biquad::peaking_eq(sample_rate, 1650.0, 1.2, 4.2);

        hp1.process_slice(&mut y);
        hp2.process_slice(&mut y);
        lp1.process_slice(&mut y);
        lp2.process_slice(&mut y);
        eq.process_slice(&mut y);

        let sum_sq: f32 = y.iter().map(|&v| v * v).sum();
        let rms = (sum_sq / y.len() as f32 + 1e-8).sqrt();
        let gain = 0.23 / rms.max(0.025);

        // Deterministic lightweight LCG RF noise floor gated by speech envelope
        let mut seed: u32 = (y.len() as u32).wrapping_mul(1664525).wrapping_add(1013904223);
        for s in y.iter_mut() {
            let driven = ((*s * gain) * 1.38).tanh() * 0.89;
            let env = (driven.abs() * 6.0).min(1.0);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = ((seed >> 9) as f32 / (u32::MAX >> 9) as f32) * 2.0 - 1.0;
            *s = (driven + white * 0.0032 * env).clamp(-0.96, 0.96);
        }
    } else {
        let sum_sq: f32 = y.iter().map(|&v| v * v).sum();
        let rms = (sum_sq / y.len() as f32 + 1e-8).sqrt();
        let gain = (0.22 / rms.max(0.025)) * 1.12;
        for s in y.iter_mut() {
            *s = ((*s * gain).tanh() * 0.90).clamp(-0.96, 0.96);
        }
    }

    // Smooth 8ms cosine fade-in & fade-out so streamed clauses never click
    let fade_n = ((sample_rate * 0.008) as usize).min(y.len() / 4);
    if fade_n > 2 {
        for i in 0..fade_n {
            let ramp = 0.5 - 0.5 * (PI * i as f32 / (fade_n - 1) as f32).cos();
            y[i] *= ramp;
            let end_idx = y.len() - 1 - i;
            y[end_idx] *= ramp;
        }
    }
    y
}

/// Synthesize authentic FIA Riedel / Digital Tetra squelch chirp (open or close).
pub fn synthesize_fia_chirp(open: bool, sample_rate: u32) -> Vec<f32> {
    let tones: &[(f32, u32)] = if open {
        &[(1820.0, 20), (2420.0, 28)]
    } else {
        &[(1380.0, 18), (980.0, 18)]
    };
    let sr = sample_rate as f32;
    let mut out = Vec::new();
    for &(freq, ms) in tones {
        let n = ((sample_rate as u64 * ms as u64) / 1000).max(1) as usize;
        for i in 0..n {
            let env = (PI * i as f32 / n as f32).sin();
            let sig = 0.86 * (2.0 * PI * freq * i as f32 / sr).sin()
                + 0.14 * (4.0 * PI * freq * i as f32 / sr).sin();
            out.push((0.21 * env * sig).clamp(-0.95, 0.95));
        }
    }
    if !open {
        let click_n = ((sample_rate as u64 * 10) / 1000).max(1) as usize;
        let mut seed: u32 = 777;
        for i in 0..click_n {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = ((seed >> 9) as f32 / (u32::MAX >> 9) as f32) * 2.0 - 1.0;
            let decay = 1.0 - (i as f32 / click_n as f32) * 0.9;
            out.push((white * 0.065 * decay).clamp(-0.95, 0.95));
        }
    }
    out
}

/// Decode MP3 bytes completely in RAM using symphonia into mono f32 + sample rate.
pub fn decode_mp3_to_mono_f32(mp3_bytes: &[u8]) -> anyhow::Result<(Vec<f32>, u32)> {
    let cursor = Cursor::new(mp3_bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3");

    let mut format = symphonia::default::get_probe().probe(
        &hint,
        mss,
        FormatOptions::default(),
        MetadataOptions::default(),
    )?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| anyhow::anyhow!("no audio track in MP3 stream"))?;
    let track_id = track.id;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| anyhow::anyhow!("missing audio codec parameters"))?
        .clone();
    let sample_rate = audio_params.sample_rate.unwrap_or(24_000);
    let channels = audio_params.channels.as_ref().map(|c| c.count()).unwrap_or(1).max(1);

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())?;

    let mut mono = Vec::new();
    let mut interleaved: Vec<f32> = Vec::new();
    while let Some(pkt) = format.next_packet()? {
        if pkt.track_id != track_id {
            continue;
        }
        match decoder.decode(&pkt) {
            Ok(audio_buf) => {
                let total = audio_buf.samples_interleaved();
                interleaved.resize(total, f32::MID);
                audio_buf.copy_to_slice_interleaved(&mut interleaved);
                if channels == 1 {
                    mono.extend_from_slice(&interleaved);
                } else {
                    for frame in interleaved.chunks(channels) {
                        let sum: f32 = frame.iter().sum();
                        mono.push(sum / frame.len() as f32);
                    }
                }
            }
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    if mono.is_empty() {
        anyhow::bail!("decoded MP3 stream was empty");
    }
    Ok((mono, sample_rate))
}

pub fn pcm_f32_to_i16_le_bytes(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}

pub fn pcm_f32_to_wav_bytes(samples: &[f32], sample_rate: u32) -> anyhow::Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    {
        let mut writer = hound::WavWriter::new(&mut buf, spec)?;
        for &s in samples {
            let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            writer.write_sample(q)?;
        }
        writer.finalize()?;
    }
    Ok(buf.into_inner())
}

/// Normalize units, approximations, and signed deltas for natural British F1 pit-wall speech.
pub fn normalize_f1_en_phonetics(text: &str) -> String {
    let mut s = text.trim().to_string();
    s = s.replace("km/h", "kilometres per hour");
    s = s.replace("SC/VSC", "Safety Car or VSC");
    s = s.replace(" -> ", ", ");
    s = s.replace("->", ",");
    s = s.replace(" MJ", " megajoules");
    s = s.replace("kg", "kilos");
    s = s.replace('%', " percent");
    s = s.replace("°C", " degrees");
    s = s.replace("~P", "around P");
    s = s.replace('~', "about ");

    let mut out = Vec::new();
    for tok in s.split_whitespace() {
        let lead_len = tok.len() - tok.trim_start_matches(['(', '[']).len();
        let lead = &tok[..lead_len];
        let rest = &tok[lead_len..];
        let core = rest.trim_end_matches(['.', ',', '!', '?', ')', ']']);
        let trail = &rest[core.len()..];

        if core == "rem" {
            out.push(format!("{lead}remaining{trail}"));
            continue;
        }
        if (core.starts_with('+') || core.starts_with('-')) && core.len() >= 2 {
            let sign = if core.starts_with('+') { "plus" } else { "minus" };
            let body = &core[1..];
            if body.ends_with('s') || body.ends_with('L') {
                let unit = if body.ends_with('L') { "laps" } else { "seconds" };
                let num = &body[..body.len() - 1];
                if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    out.push(format!("{lead}{sign} {num} {unit}{trail}"));
                    continue;
                }
            } else if body.chars().all(|c| c.is_ascii_digit() || c == '.') {
                out.push(format!("{lead}{sign} {body}{trail}"));
                continue;
            }
        }
        if core.ends_with('L') && core.len() >= 2 {
            let num = &core[..core.len() - 1];
            if num.chars().all(|c| c.is_ascii_digit() || c == '.') {
                out.push(format!("{lead}{num} laps{trail}"));
                continue;
            }
        }
        if core.ends_with('s') && core.len() >= 2 {
            let num = &core[..core.len() - 1];
            if num.chars().all(|c| c.is_ascii_digit() || c == '.') {
                out.push(format!("{lead}{num} seconds{trail}"));
                continue;
            }
        }
        if core.ends_with('C') && core.len() >= 2 && core[..core.len() - 1].chars().all(|c| c.is_ascii_digit()) {
            let num = &core[..core.len() - 1];
            out.push(format!("{lead}{num} degrees{trail}"));
            continue;
        }
        out.push(tok.to_string());
    }
    out.join(" ")
}
