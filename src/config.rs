//! Persistent user configuration for F1 2020 Pit-Wall (Audio I/O, APIs, Features, Corners, Server).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RouterEndpoint {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub role: String, // "fast" | "strategy"
    pub enabled: bool,
    pub timeout_ms: u64,
}

impl Default for RouterEndpoint {
    fn default() -> Self {
        Self {
            id: "local-9router".into(),
            name: "Local OpenAI-Compatible Endpoint".into(),
            base_url: "http://127.0.0.1:20128/v1".into(),
            api_key: String::new(),
            model: "meta-llama/llama-3.3-70b-instruct".into(),
            role: "fast".into(),
            enabled: true,
            timeout_ms: 4500,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    pub input_device: String,  // "" = system default
    pub output_device: String, // "" = system default
    pub capture_mode: String,  // "ptt" | "vad"
    pub ptt_key_codes: Vec<i32>, // Default [0x56 ('V'), 0x78 ('F9')]
    pub preamp_gain_db: f32,   // 0.0 .. +24.0
    pub vad_threshold_db: f32, // -48.0 .. -12.0
    pub hang_ms: u64,          // 450 .. 1200 (default 700ms so speech never clips)
    pub pre_roll_ms: u64,      // default 300ms
    pub stt_engine: String,    // "auto" | "whisper_api" | "google_free"
    pub whisper_base_url: String,
    pub whisper_api_key: String,
    pub whisper_model: String,
    pub stt_primary_lang: String, // "id-ID" | "en-GB" | "auto"
    pub tts_volume: f32,          // 0.0 .. 1.5
    pub alert_volume: f32,        // 0.0 .. 1.5
    pub radio_fx: bool,           // FIA Pit-Wall EQ + chirp
    pub tts_rate_pct: i32,        // e.g. +6
    pub tts_pitch_hz: i32,        // e.g. -2
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            input_device: String::new(),
            output_device: String::new(),
            capture_mode: "ptt".into(),
            ptt_key_codes: vec![0x56, 0x78], // V + F9
            preamp_gain_db: 9.0,
            vad_threshold_db: -34.0,
            hang_ms: 700,
            pre_roll_ms: 300,
            stt_engine: "auto".into(),
            whisper_base_url: String::new(),
            whisper_api_key: String::new(),
            whisper_model: "whisper-large-v3-turbo".into(),
            stt_primary_lang: "auto".into(),
            tts_volume: 1.0,
            alert_volume: 0.85,
            radio_fx: true,
            tts_rate_pct: 6,
            tts_pitch_hz: -2,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FeatureToggles {
    pub radio_master: bool,
    pub spotter: bool,
    pub corner_callouts: bool,
    pub corner_lead_m: f32,
    pub pit_strategy: bool,
    pub tyre_temp_wear: bool,
    pub fuel_ers_alerts: bool,
    pub damage_alerts: bool,
    pub sc_vsc_delta: bool,
    pub rival_pit_penalties: bool,
    pub lap_ai_briefing: bool,
    #[serde(default = "default_true")]
    pub position_race_updates: bool,
    pub track_hazards: bool,
    pub allow_remote_mic_chat: bool, // if false, LAN browsers are View-Only Spectators
    pub map_rotate_with_car: bool,
    pub low_ram_tray_on_close: bool,
}

impl Default for FeatureToggles {
    fn default() -> Self {
        Self {
            radio_master: true,
            spotter: true,
            corner_callouts: false,
            corner_lead_m: 130.0,
            pit_strategy: true,
            tyre_temp_wear: true,
            fuel_ers_alerts: true,
            damage_alerts: true,
            sc_vsc_delta: true,
            rival_pit_penalties: true,
            lap_ai_briefing: true,
            position_race_updates: true,
            track_hazards: true,
            allow_remote_mic_chat: true,
            map_rotate_with_car: false,
            low_ram_tray_on_close: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub udp_host: String,
    pub udp_port: u16,
    pub web_host: String,
    pub web_port: u16,
    pub audio: AudioSettings,
    pub features: FeatureToggles,
    pub routers: Vec<RouterEndpoint>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            udp_host: "0.0.0.0".into(),
            udp_port: 20777,
            web_host: "0.0.0.0".into(),
            web_port: 8765,
            audio: AudioSettings::default(),
            features: FeatureToggles::default(),
            routers: vec![
                RouterEndpoint {
                    id: "local-openai".into(),
                    name: "Local AI / 9Router (Llama 3.3 70B)".into(),
                    base_url: "http://127.0.0.1:20128/v1".into(),
                    api_key: String::new(),
                    model: "or/meta-llama/llama-3.3-70b-instruct".into(),
                    role: "fast".into(),
                    enabled: true,
                    timeout_ms: 3500,
                },
                RouterEndpoint {
                    id: "openai-cloud".into(),
                    name: "Custom Cloud API (OpenAI / Groq / OpenRouter)".into(),
                    base_url: "https://api.openai.com/v1".into(),
                    api_key: String::new(),
                    model: "gpt-4o-mini".into(),
                    role: "strategy".into(),
                    enabled: false,
                    timeout_ms: 4500,
                },
            ],
        }
    }
}

/// Resolve portable `./data` if writable next to executable or fallback `%APPDATA%\F1PitWall`.
pub fn data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let portable = parent.join("data");
            if portable.exists() || fs::create_dir_all(&portable).is_ok() {
                return portable;
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let dir = PathBuf::from(appdata).join("F1PitWall");
        let _ = fs::create_dir_all(&dir);
        return dir;
    }
    let fallback = PathBuf::from("data");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn load_config() -> AppConfig {
    let p = config_path();
    let cfg = read_config_from(&p);
    if !p.exists() {
        let _ = save_config(&cfg);
    }
    cfg
}

pub fn read_config_from(path: &Path) -> AppConfig {
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw) {
            return cfg;
        }
    }
    AppConfig::default()
}

pub fn save_config(cfg: &AppConfig) -> std::io::Result<()> {
    let p = config_path();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    fs::write(p, json)
}
