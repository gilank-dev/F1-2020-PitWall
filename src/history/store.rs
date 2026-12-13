//! Lightweight append-only persistent history archive (Radio Q&A, Lap Telemetry, Diagnostics).

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};

use crate::config::data_dir;
use crate::telemetry::LapRecord;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RadioEntry {
    pub id: u64,
    pub timestamp: String,
    pub role: String, // "driver" | "engineer"
    pub text: String,
    pub meta: String,
    pub raw_stt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticEntry {
    pub timestamp: String,
    pub level: String,    // "INFO" | "WARN" | "ERROR"
    pub category: String, // "STT" | "TTS" | "API" | "AUDIO" | "UDP"
    pub message: String,
}

pub struct HistoryStore {
    dir: PathBuf,
    next_id: AtomicU64,
    radio_rev: AtomicU64,
    radio: Mutex<VecDeque<RadioEntry>>,
    laps: Mutex<VecDeque<LapRecord>>,
    diagnostics: Mutex<VecDeque<DiagnosticEntry>>,
    io_tx: mpsc::Sender<(PathBuf, String)>,
}

impl HistoryStore {
    pub fn load() -> Self {
        let dir = data_dir().join("history");
        let _ = fs::create_dir_all(&dir);
        let radio = Self::read_jsonl::<RadioEntry>(&dir.join("radio.jsonl"), 300);
        let max_id = radio.iter().map(|r| r.id).max().unwrap_or(0);
        let laps = Self::read_jsonl::<LapRecord>(&dir.join("laps.jsonl"), 500);
        let diagnostics = Self::read_jsonl::<DiagnosticEntry>(&dir.join("diagnostics.jsonl"), 300);

        let (io_tx, io_rx) = mpsc::channel::<(PathBuf, String)>();
        std::thread::Builder::new()
            .name("f1-history-io".into())
            .spawn(move || {
                while let Ok((path, line)) = io_rx.recv() {
                    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
                        let _ = writeln!(f, "{line}");
                    }
                }
            })
            .ok();

        Self {
            dir,
            next_id: AtomicU64::new(max_id + 1),
            radio_rev: AtomicU64::new(1),
            radio: Mutex::new(radio),
            laps: Mutex::new(laps),
            diagnostics: Mutex::new(diagnostics),
            io_tx,
        }
    }

    pub fn radio_rev(&self) -> u64 {
        self.radio_rev.load(Ordering::Acquire)
    }

    fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &PathBuf, cap: usize) -> VecDeque<T> {
        let mut q = VecDeque::with_capacity(cap);
        let Ok(raw) = fs::read_to_string(path) else { return q };
        for line in raw.lines() {
            if let Ok(item) = serde_json::from_str::<T>(line) {
                if q.len() >= cap {
                    q.pop_front();
                }
                q.push_back(item);
            }
        }
        q
    }

    fn append_jsonl_async<T: Serialize>(&self, path: PathBuf, item: &T) {
        if let Ok(line) = serde_json::to_string(item) {
            let _ = self.io_tx.send((path, line));
        }
    }

    pub fn push_radio(&self, role: &str, text: &str, meta: &str, raw_stt: Option<String>) -> RadioEntry {
        let entry = RadioEntry {
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
            role: role.to_string(),
            text: text.to_string(),
            meta: meta.to_string(),
            raw_stt,
        };
        if let Ok(mut g) = self.radio.lock() {
            if g.len() >= 300 {
                g.pop_front();
            }
            g.push_back(entry.clone());
        }
        self.radio_rev.fetch_add(1, Ordering::Release);
        self.append_jsonl_async(self.dir.join("radio.jsonl"), &entry);
        entry
    }

    pub fn push_lap(&self, rec: LapRecord) {
        if let Ok(mut g) = self.laps.lock() {
            if g.len() >= 500 {
                g.pop_front();
            }
            g.push_back(rec.clone());
        }
        self.append_jsonl_async(self.dir.join("laps.jsonl"), &rec);
    }

    pub fn log_diag(&self, level: &str, category: &str, message: &str) {
        let entry = DiagnosticEntry {
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
            level: level.to_string(),
            category: category.to_string(),
            message: message.to_string(),
        };
        if let Ok(mut g) = self.diagnostics.lock() {
            if g.len() >= 300 {
                g.pop_front();
            }
            g.push_back(entry.clone());
        }
        self.append_jsonl_async(self.dir.join("diagnostics.jsonl"), &entry);
    }

    pub fn recent_radio(&self, limit: usize) -> Vec<RadioEntry> {
        let Ok(g) = self.radio.lock() else { return Vec::new() };
        let skip = g.len().saturating_sub(limit);
        g.iter().skip(skip).cloned().collect()
    }

    pub fn all_history_snapshot(&self) -> serde_json::Value {
        let radio: Vec<RadioEntry> = self.radio.lock().map(|g| g.iter().rev().take(120).cloned().collect()).unwrap_or_default();
        let laps: Vec<LapRecord> = self.laps.lock().map(|g| g.iter().rev().take(150).cloned().collect()).unwrap_or_default();
        let diagnostics: Vec<DiagnosticEntry> = self.diagnostics.lock().map(|g| g.iter().rev().take(120).cloned().collect()).unwrap_or_default();
        serde_json::json!({
            "radio": radio,
            "laps": laps,
            "diagnostics": diagnostics,
        })
    }

    pub fn clear_all(&self) {
        if let Ok(mut g) = self.radio.lock() { g.clear(); }
        if let Ok(mut g) = self.laps.lock() { g.clear(); }
        if let Ok(mut g) = self.diagnostics.lock() { g.clear(); }
        self.radio_rev.fetch_add(1, Ordering::Release);
        let _ = fs::remove_file(self.dir.join("radio.jsonl"));
        let _ = fs::remove_file(self.dir.join("laps.jsonl"));
        let _ = fs::remove_file(self.dir.join("diagnostics.jsonl"));
    }
}
