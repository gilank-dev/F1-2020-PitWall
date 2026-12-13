//! Bilingual Speech-to-Text (Indonesian + English) with F1 domain normalization.
//! Supports Whisper-compatible `/v1/audio/transcriptions` APIs (Groq, OpenAI, local)
//! AND zero-key parallel Google Speech v2 (`id-ID` + `en-GB`) fallback.

use serde::{Deserialize, Serialize};
use std::time::Duration;

use crate::config::AudioSettings;

use super::dsp::{
    apply_highpass_85hz, apply_preamp_and_normalize, pcm_f32_to_i16_le_bytes, pcm_f32_to_wav_bytes,
    peak_dbfs, trim_speech_silence,
};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SttResult {
    pub ok: bool,
    pub text: String,
    pub raw_text: String,
    pub engine: String,
    pub lang: String,
    pub confidence: f32,
    pub peak_db: f32,
    pub error: String,
}

const ID_HINT_WORDS: &[&str] = &[
    "ban", "bensin", "depan", "belakang", "posisi", "jarak", "apa", "siapa", "gimana", "gmn",
    "berapa", "bisa", "kejar", "salip", "nyalip", "panas", "aus", "rusak", "cuaca", "hujan",
    "sektor", "rem", "mobil", "kuat", "finis", "kapan", "aman", "cek", "mending", "kenapa",
    "mengapa", "sekarang", "gas", "tahan", "gw", "gua", "kita", "udah", "belum", "tidak", "gak",
    "sayap", "rekomendasi", "jelasin", "tikungan", "tekanan", "mesin", "baterai",
];

const EN_HINT_WORDS: &[&str] = &[
    "the", "is", "are", "my", "what", "how", "where", "when", "who", "why", "tyre", "tyres",
    "tire", "tires", "fuel", "brake", "brakes", "ahead", "behind", "sector", "weather", "rain",
    "damage", "gap", "catch", "overtake", "box", "pit", "position", "battery", "push", "save",
    "fast", "wear", "wing", "radio", "check", "can", "should", "will", "last", "flag", "corner",
    "apex", "setup", "pressure", "delta",
];

const F1_GLOSSARY_PROMPT: &str = "F1 2020 Pit-Wall Radio. Understands Bahasa Indonesia and English: cek ban, bensin, tikungan, sektor, sayap, tekanan ban, undercut, overcut, DRS, ERS, VSC, safety car, box, pit, Verstappen, Hamilton, Leclerc, Bottas, Norris, Sainz, Ricciardo, Perez, Russell, Gasly, Albon, Vettel, Stroll.";

/// Normalize common bilingual STT mishearings into clean F1 terminology.
pub fn post_correct_f1_transcript(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return s;
    }
    let replacements = [
        ("ferstapen", "Verstappen"),
        ("verstapen", "Verstappen"),
        ("ferstappen", "Verstappen"),
        ("lekler", "Leclerc"),
        ("leklerg", "Leclerc"),
        ("botas", "Bottas"),
        ("rikardo", "Ricciardo"),
        ("rasel", "Russell"),
        ("russel", "Russell"),
        ("de er es", "DRS"),
        ("di er es", "DRS"),
        ("e er es", "ERS"),
        ("vi es si", "VSC"),
        ("ef one", "F1"),
        ("f one", "F1"),
        ("boks boks", "box box"),
        ("check ban", "cek ban"),
        ("cek bensin", "cek bensin"),
        ("brake bias", "brake bias"),
        ("safety car", "safety car"),
        ("under cut", "undercut"),
        ("over cut", "overcut"),
        ("tire", "tyre"),
        ("tires", "tyres"),
    ];
    let mut lower = s.to_ascii_lowercase();
    for (pat, rep) in replacements {
        if lower.contains(pat) {
            s = replace_ascii_case_insensitive(&s, pat, rep);
            lower = s.to_ascii_lowercase();
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn replace_ascii_case_insensitive(haystack: &str, needle_lower: &str, replacement: &str) -> String {
    let low = haystack.to_ascii_lowercase();
    if low.len() != haystack.len() {
        return haystack.to_string();
    }
    let mut out = String::with_capacity(haystack.len());
    let mut pos = 0usize;
    while let Some(rel) = low[pos..].find(needle_lower) {
        let start = pos + rel;
        out.push_str(&haystack[pos..start]);
        out.push_str(replacement);
        pos = start + needle_lower.len();
    }
    out.push_str(&haystack[pos..]);
    out
}

fn score_f1_candidate(txt: &str, conf: f32) -> (i32, i32) {
    let low = txt.to_ascii_lowercase();
    let words: Vec<&str> = low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let mut hits = 0i32;
    for w in &words {
        if ID_HINT_WORDS.contains(w) || EN_HINT_WORDS.contains(w) {
            hits += 1;
        }
        if matches!(
            *w,
            "verstappen" | "hamilton" | "leclerc" | "bottas" | "norris" | "sainz" | "perez" | "russell" | "drs" | "ers" | "vsc"
        ) {
            hits += 2;
        }
    }
    let conf_score = (conf * 1000.0).round() as i32;
    (hits, conf_score)
}

/// Transcribe 16kHz mono PCM audio using Whisper API (if configured) or parallel Google `id-ID` + `en-GB`.
pub async fn transcribe_pcm_16khz(
    client: &reqwest::Client,
    samples_16k: &[f32],
    audio_cfg: &AudioSettings,
) -> SttResult {
    if samples_16k.len() < 2880 {
        return SttResult {
            ok: false,
            error: "Recording too short (<180ms)".into(),
            peak_db: peak_dbfs(samples_16k),
            ..Default::default()
        };
    }

    let mut clean = trim_speech_silence(samples_16k);
    apply_highpass_85hz(&mut clean, 16_000.0);
    apply_preamp_and_normalize(&mut clean, audio_cfg.preamp_gain_db);
    let peak_db = peak_dbfs(&clean);
    if peak_db <= -58.0 {
        return SttResult {
            ok: false,
            peak_db,
            error: format!("No mic signal detected (peak {peak_db:.1} dBFS). Check mic selection or gain."),
            ..Default::default()
        };
    }

    let mode = audio_cfg.stt_engine.trim().to_ascii_lowercase();
    let has_whisper = !audio_cfg.whisper_base_url.trim().is_empty();

    if mode == "whisper_api" || (mode == "auto" && has_whisper) {
        match transcribe_whisper(client, &clean, audio_cfg).await {
            Ok((raw, lang)) if !raw.trim().is_empty() => {
                let text = post_correct_f1_transcript(&raw);
                return SttResult {
                    ok: true,
                    text,
                    raw_text: raw,
                    engine: "Whisper API".into(),
                    lang,
                    confidence: 0.96,
                    peak_db,
                    error: String::new(),
                };
            }
            Ok(_) => {}
            Err(e) if mode == "whisper_api" => {
                return SttResult {
                    ok: false,
                    peak_db,
                    engine: "Whisper API".into(),
                    error: e.to_string(),
                    ..Default::default()
                };
            }
            Err(_) => {}
        }
    }

    // Google Free Dual-Language Speech Recognition (parallel id-ID + en-GB)
    let pcm_bytes = pcm_f32_to_i16_le_bytes(&clean);
    let primary = audio_cfg.stt_primary_lang.trim();
    let candidates = if primary == "id-ID" {
        vec![query_google_stt(client, &pcm_bytes, "id-ID").await]
    } else if primary == "en-GB" || primary == "en-US" {
        vec![query_google_stt(client, &pcm_bytes, primary).await]
    } else {
        let (r_id, r_en) = tokio::join!(
            query_google_stt(client, &pcm_bytes, "id-ID"),
            query_google_stt(client, &pcm_bytes, "en-GB")
        );
        vec![r_id, r_en]
    };

    let mut best: Option<(i32, i32, String, String, f32)> = None;
    let mut last_err = String::new();
    for res in candidates {
        match res {
            Ok(Some((txt, lang, conf))) => {
                let corrected = post_correct_f1_transcript(&txt);
                let (hits, cs) = score_f1_candidate(&corrected, conf);
                if best
                    .as_ref()
                    .is_none_or(|(bh, bcs, _, _, _)| (hits, cs) > (*bh, *bcs))
                {
                    best = Some((hits, cs, txt, lang, conf));
                }
            }
            Ok(None) => {}
            Err(e) => last_err = e.to_string(),
        }
    }

    if let Some((_, _, raw, lang, conf)) = best {
        let text = post_correct_f1_transcript(&raw);
        SttResult {
            ok: true,
            text,
            raw_text: raw,
            engine: "Google Bilingual STT".into(),
            lang,
            confidence: conf,
            peak_db,
            error: String::new(),
        }
    } else {
        SttResult {
            ok: false,
            peak_db,
            engine: "Google Bilingual STT".into(),
            error: if last_err.is_empty() {
                "Speech was unclear or empty".into()
            } else {
                last_err
            },
            ..Default::default()
        }
    }
}

async fn transcribe_whisper(
    client: &reqwest::Client,
    samples_16k: &[f32],
    cfg: &AudioSettings,
) -> anyhow::Result<(String, String)> {
    let wav = pcm_f32_to_wav_bytes(samples_16k, 16_000)?;
    let url = format!("{}/audio/transcriptions", cfg.whisper_base_url.trim_end_matches('/'));
    let model = if cfg.whisper_model.trim().is_empty() {
        "whisper-large-v3-turbo"
    } else {
        cfg.whisper_model.trim()
    };
    let file_part = reqwest::multipart::Part::bytes(wav)
        .file_name("radio.wav")
        .mime_str("audio/wav")?;
    let mut form = reqwest::multipart::Form::new()
        .part("file", file_part)
        .text("model", model.to_string())
        .text("prompt", F1_GLOSSARY_PROMPT.to_string())
        .text("temperature", "0");
    if matches!(cfg.stt_primary_lang.as_str(), "id-ID" | "en-GB" | "en-US") {
        let short = &cfg.stt_primary_lang[..2];
        form = form.text("language", short.to_string());
    }

    let mut req = client.post(url).timeout(Duration::from_secs(6)).multipart(form);
    if !cfg.whisper_api_key.trim().is_empty() {
        req = req.bearer_auth(cfg.whisper_api_key.trim());
    }
    let resp = req.send().await?.error_for_status()?;
    let val: serde_json::Value = resp.json().await?;
    let text = val["text"].as_str().unwrap_or("").trim().to_string();
    let lang = val["language"].as_str().unwrap_or("auto").to_string();
    Ok((text, lang))
}

async fn query_google_stt(
    client: &reqwest::Client,
    pcm_l16_bytes: &[u8],
    lang: &str,
) -> anyhow::Result<Option<(String, String, f32)>> {
    // Public Chromium Speech v2 test key matching Python speech_recognition fallback
    let key = "AIzaSyBOti4mM-6x9WDnZIjIeyEU21OpBXqWBgw";
    let url = format!(
        "https://www.google.com/speech-api/v2/recognize?output=json&lang={}&key={}&client=chromium",
        urlencoding::encode(lang),
        key
    );
    let resp = client
        .post(url)
        .timeout(Duration::from_millis(4200))
        .header("Content-Type", "audio/l16; rate=16000")
        .body(pcm_l16_bytes.to_vec())
        .send()
        .await?
        .error_for_status()?;
    let body = resp.text().await?;
    let mut parts: Vec<String> = Vec::new();
    let mut conf_sum = 0.0_f32;
    let mut conf_cnt = 0u32;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else { continue };
        let Some(results) = v["result"].as_array() else { continue };
        for seg in results {
            if let Some(alts) = seg["alternative"].as_array() {
                if let Some(alt) = alts.first() {
                    let transcript = alt["transcript"].as_str().unwrap_or("").trim();
                    if !transcript.is_empty() {
                        parts.push(transcript.to_string());
                        conf_sum += alt["confidence"].as_f64().unwrap_or(0.6) as f32;
                        conf_cnt += 1;
                    }
                }
            }
        }
    }
    if !parts.is_empty() {
        return Ok(Some((
            parts.join(" "),
            lang.to_string(),
            conf_sum / (conf_cnt.max(1) as f32),
        )));
    }
    Ok(None)
}
