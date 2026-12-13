//! Application runtime coordinator: UDP telemetry ingestion, audio I/O, AI Pit-Wall Brain, and History store.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};

use crate::ai::engineer::{AIEngineer, EngineerReply};
use crate::audio::capture::{AudioCaptureService, CaptureEvent};
use crate::audio::stt::transcribe_pcm_16khz;
use crate::audio::tts::AudioOutputManager;
use crate::config::{load_config, save_config, AppConfig};
use crate::history::store::{HistoryStore, RadioEntry};
use crate::telemetry::engine::RaceSnapshot;
use crate::telemetry::TelemetryEngine;
use crate::udp::decode_packet;

pub struct PitWallRuntime {
    pub config: Arc<RwLock<AppConfig>>,
    pub telemetry: Arc<Mutex<TelemetryEngine>>,
    pub history: Arc<HistoryStore>,
    pub ai: Arc<AIEngineer>,
    pub audio_in: Arc<AudioCaptureService>,
    pub audio_out: Arc<AudioOutputManager>,
    pub http_client: reqwest::Client,
    pub telemetry_tx: watch::Sender<u64>,
    pub telemetry_seq: AtomicU64,
    pub cfg_rev: AtomicU64,
    pub fullscreen: AtomicBool,
    hide_tray_cb: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    fullscreen_cb: Mutex<Option<Arc<dyn Fn(Option<bool>) + Send + Sync>>>,
}

impl PitWallRuntime {
    pub fn start(rt_handle: tokio::runtime::Handle) -> Arc<Self> {
        let cfg = load_config();
        let (cap_tx, mut cap_rx) = mpsc::unbounded_channel::<CaptureEvent>();
        let audio_in = Arc::new(AudioCaptureService::start(cfg.audio.clone(), cap_tx));
        let audio_out = AudioOutputManager::start(cfg.audio.clone(), rt_handle.clone());
        let http_client = reqwest::Client::builder()
            .tcp_nodelay(true)
            .pool_idle_timeout(Duration::from_secs(120))
            .tcp_keepalive(Duration::from_secs(30))
            .pool_max_idle_per_host(6)
            .build()
            .unwrap_or_default();
        let (telemetry_tx, _telemetry_rx) = watch::channel(1u64);

        let runtime = Arc::new(Self {
            config: Arc::new(RwLock::new(cfg)),
            telemetry: Arc::new(Mutex::new(TelemetryEngine::new())),
            history: Arc::new(HistoryStore::load()),
            ai: Arc::new(AIEngineer::new()),
            audio_in,
            audio_out,
            http_client,
            telemetry_tx,
            telemetry_seq: AtomicU64::new(1),
            cfg_rev: AtomicU64::new(1),
            fullscreen: AtomicBool::new(false),
            hide_tray_cb: Mutex::new(None),
            fullscreen_cb: Mutex::new(None),
        });

        let rt_mic_notify = Arc::clone(&runtime);
        runtime.audio_in.set_notify_callback(Arc::new(move || {
            rt_mic_notify.bump_notify();
        }));

        // 1. UDP F1 2020 Listener Task
        let rt_udp = Arc::clone(&runtime);
        rt_handle.spawn(async move {
            udp_listener_loop(rt_udp).await;
        });

        // 2. Telemetry Health Refresh Task (250ms, notifies only on change)
        let rt_health = Arc::clone(&runtime);
        rt_handle.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let changed = rt_health
                    .telemetry
                    .lock()
                    .map(|mut eng| eng.refresh_connection_health())
                    .unwrap_or(false);
                if changed {
                    rt_health.bump_notify();
                }
            }
        });

        // 2b. Keep STT / LLM HTTPS connections warm (tiny HEAD every 40 s) so TLS setup is not on the reply path
        let rt_warm = Arc::clone(&runtime);
        rt_handle.spawn(async move {
            loop {
                let mut urls: Vec<(bool, String)> = vec![(false, "https://www.google.com/speech-api/v2/recognize".into())];
                if let Ok(c) = rt_warm.config.read() {
                    urls.extend(
                        c.routers
                            .iter()
                            .filter(|r| r.enabled && !r.base_url.trim().is_empty())
                            .map(|r| (true, r.base_url.trim().to_string())),
                    );
                    let w = c.audio.whisper_base_url.trim();
                    if !w.is_empty() {
                        urls.push((false, w.to_string()));
                    }
                }
                for (llm, u) in urls {
                    let client = if llm { rt_warm.ai.http() } else { &rt_warm.http_client };
                    let _ = client
                        .head(u)
                        .timeout(Duration::from_millis(1500))
                        .send()
                        .await;
                }
                tokio::time::sleep(Duration::from_secs(40)).await;
            }
        });

        // 3. Voice Capture & STT -> AI -> Ryan UK TTS Pipeline Task
        let rt_cap = Arc::clone(&runtime);
        rt_handle.spawn(async move {
            while let Some(ev) = cap_rx.recv().await {
                match ev {
                    CaptureEvent::PttOpened => {
                        rt_cap.audio_out.interrupt(true);
                        rt_cap.audio_out.play_chirp(true);
                        rt_cap.bump_notify();
                    }
                    CaptureEvent::AutoSwitchedMic { from, to } => {
                        rt_cap.history.log_diag(
                            "INFO",
                            "AUDIO",
                            &format!("Default mic '{from}' had no signal (-96 dBFS); auto-switched to '{to}'"),
                        );
                        rt_cap.history.push_radio(
                            "engineer",
                            &format!("Mic auto-switch: '{from}' had no signal, now listening on '{to}'."),
                            "Audio Auto-Switch",
                            None,
                        );
                        rt_cap.bump_notify();
                    }
                    CaptureEvent::UtteranceReady(pcm_16k) => {
                        rt_cap.audio_out.play_chirp(false);
                        let audio_cfg = rt_cap
                            .config
                            .read()
                            .map(|g| g.audio.clone())
                            .unwrap_or_default();
                        let stt = transcribe_pcm_16khz(&rt_cap.http_client, &pcm_16k, &audio_cfg).await;
                        if !stt.ok || stt.text.trim().is_empty() {
                            let mic_dev = rt_cap.audio_in.status().device_name;
                            let dead_mic = stt.peak_db <= -58.0;
                            rt_cap.audio_in.set_ui_state(if dead_mic {
                                "No mic signal"
                            } else {
                                "Say again, unclear"
                            });
                            rt_cap.history.log_diag(
                                "WARN",
                                "STT",
                                &format!("{} (peak {:.1} dBFS, dev: {})", stt.error, stt.peak_db, mic_dev),
                            );
                            if dead_mic {
                                rt_cap.history.push_radio(
                                    "engineer",
                                    &format!(
                                        "No mic signal detected on '{}' (peak {:.0} dBFS). Check mic mute switch or pick another microphone in Control Center -> Mic & Audio.",
                                        mic_dev, stt.peak_db
                                    ),
                                    "Mic Signal Warning",
                                    None,
                                );
                            } else if pcm_16k.len() >= 6400 {
                                rt_cap.history.push_radio(
                                    "engineer",
                                    &format!("Say again, radio transmission was unclear ({}).", stt.error),
                                    "STT Unclear",
                                    None,
                                );
                            }
                            rt_cap.bump_notify();
                            tokio::time::sleep(Duration::from_millis(900)).await;
                            rt_cap.audio_in.set_ui_state("Ready");
                            continue;
                        }
                        rt_cap.audio_in.set_ui_state("Engineer replying...");
                        rt_cap
                            .ask_engineer_text(&stt.text, Some(stt.raw_text), true)
                            .await;
                        rt_cap.audio_in.set_ui_state("Ready");
                    }
                }
            }
        });

        runtime
    }

    pub fn subscribe_telemetry(&self) -> watch::Receiver<u64> {
        self.telemetry_tx.subscribe()
    }

    pub fn set_hide_tray_callback(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut g) = self.hide_tray_cb.lock() {
            *g = Some(cb);
        }
    }

    pub fn set_fullscreen_callback(&self, cb: Arc<dyn Fn(Option<bool>) + Send + Sync>) {
        if let Ok(mut g) = self.fullscreen_cb.lock() {
            *g = Some(cb);
        }
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen.load(Ordering::Acquire)
    }

    pub fn set_fullscreen_state(&self, active: bool) {
        self.fullscreen.store(active, Ordering::Release);
        self.bump_notify();
    }

    pub fn trigger_fullscreen(&self, target: Option<bool>) -> bool {
        if let Ok(g) = self.fullscreen_cb.lock() {
            if let Some(cb) = g.as_ref() {
                cb(target);
                return true;
            }
        }
        false
    }

    pub fn bump_notify(&self) {
        let next = self.telemetry_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.telemetry_tx.send(next);
    }

    pub fn trigger_hide_to_tray(&self) -> bool {
        if let Ok(g) = self.hide_tray_cb.lock() {
            if let Some(cb) = g.as_ref() {
                cb();
                return true;
            }
        }
        false
    }

    pub fn snapshot(&self) -> RaceSnapshot {
        self.telemetry
            .lock()
            .map(|g| g.state.clone())
            .unwrap_or_default()
    }

    pub fn recent_radio(&self, limit: usize) -> Vec<RadioEntry> {
        self.history.recent_radio(limit)
    }

    pub fn update_config(&self, next: AppConfig) -> anyhow::Result<()> {
        save_config(&next)?;
        self.audio_in.update_settings(next.audio.clone());
        self.audio_out.update_settings(next.audio.clone());
        if let Ok(mut g) = self.config.write() {
            *g = next;
        }
        self.cfg_rev.fetch_add(1, Ordering::Release);
        self.bump_notify();
        Ok(())
    }

    pub async fn ask_engineer_text(
        &self,
        question: &str,
        raw_stt: Option<String>,
        speak: bool,
    ) -> EngineerReply {
        let q = question.trim();
        if !q.is_empty() {
            self.history.push_radio("driver", q, "", raw_stt);
        }
        let snap = self.snapshot();
        let (routers, radio_master) = self
            .config
            .read()
            .map(|c| (c.routers.clone(), c.features.radio_master))
            .unwrap_or_default();

        let stream_handle = if speak && radio_master {
            Some(self.audio_out.begin_stream(1))
        } else {
            None
        };

        let reply = self
            .ai
            .ask(q, &snap, &routers, |clause| {
                if let Some(h) = &stream_handle {
                    h.push_clause(clause);
                }
            })
            .await;

        if let Some(h) = &stream_handle {
            h.finish();
        }

        let meta = format!("{} · {:.2}s", reply.source, reply.latency_s);
        self.history.push_radio("engineer", &reply.text, &meta, None);
        self.bump_notify();
        reply
    }
}

async fn udp_listener_loop(rt: Arc<PitWallRuntime>) {
    let (host, port) = rt
        .config
        .read()
        .map(|c| (c.udp_host.clone(), c.udp_port))
        .unwrap_or_else(|_| ("0.0.0.0".into(), 20777));
    let bind_addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 20777)));

    let sock = match UdpSocket::bind(bind_addr).await {
        Ok(s) => s,
        Err(e) => {
            rt.history
                .log_diag("ERROR", "UDP", &format!("Failed to bind UDP {bind_addr}: {e}"));
            return;
        }
    };
    rt.history
        .log_diag("INFO", "UDP", &format!("Listening for F1 2020 UDP on {bind_addr}"));

    let mut buf = vec![0u8; 4096];
    loop {
        let Ok((n, _src)) = sock.recv_from(&mut buf).await else {
            continue;
        };
        let mut burst = Vec::with_capacity(8);
        if let Some(pkt) = decode_packet(&buf[..n]) {
            burst.push(pkt);
        }
        for _ in 0..24 {
            match sock.try_recv_from(&mut buf) {
                Ok((m, _)) => {
                    if let Some(pkt) = decode_packet(&buf[..m]) {
                        burst.push(pkt);
                    }
                }
                Err(_) => break,
            }
        }
        if burst.is_empty() {
            continue;
        }
        let features = rt
            .config
            .read()
            .map(|c| c.features.clone())
            .unwrap_or_default();

        let mut all_events = Vec::new();
        let mut laps = Vec::new();
        if let Ok(mut eng) = rt.telemetry.lock() {
            for pkt in burst {
                let (events, lap_rec) = eng.ingest_packet(pkt, &features);
                all_events.extend(events);
                if let Some(rec) = lap_rec {
                    laps.push(rec);
                }
            }
        } else {
            continue;
        }

        for rec in laps {
            rt.history.push_lap(rec);
        }

        for ev in all_events {
            if features.radio_master {
                rt.audio_out.speak(&ev.message, ev.priority);
            }
            rt.history.push_radio(
                "engineer",
                &ev.message,
                &format!("Pit-Wall Auto · L{}", ev.lap),
                None,
            );
        }
        rt.bump_notify();
    }
}
