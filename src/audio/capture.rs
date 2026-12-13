//! Continuous WASAPI audio capture with selectable mic, live dBFS VU meter,
//! 300ms pre-roll ring buffer, 700ms trailing hang-time, PTT hotkey + optional VAD.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

use crate::config::AudioSettings;

use super::devices::{device_display_name, resolve_input_device};
use super::dsp::{
    apply_highpass_85hz, apply_preamp_and_normalize, linear_resample_mono, peak_dbfs, rms_dbfs,
};
use super::stt::{transcribe_pcm_16khz, SttResult};

#[cfg(windows)]
unsafe extern "system" {
    fn GetAsyncKeyState(vKey: i32) -> i16;
}

#[derive(Debug, Clone)]
pub enum CaptureEvent {
    PttOpened,
    UtteranceReady(Vec<f32>),
    AutoSwitchedMic { from: String, to: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MicStatusSnapshot {
    pub active: bool,
    pub device_id: String,
    pub device_name: String,
    pub live_db: f32,
    pub peak_db: f32,
    pub recording: bool,
    pub state: String,
    pub last_error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MicTestResult {
    pub ok: bool,
    pub device_name: String,
    pub duration_ms: u64,
    pub peak_db: f32,
    pub rms_db: f32,
    pub transcript: String,
    pub raw_transcript: String,
    pub engine: String,
    pub error: String,
}

struct CaptureShared {
    settings: Mutex<AudioSettings>,
    remote_ptt: AtomicBool,
    running: AtomicBool,
    stream_broken: Arc<AtomicBool>,
    src_rate: AtomicU32,
    status: Mutex<MicStatusSnapshot>,
    test_buf: Mutex<Option<Vec<f32>>>,
    notify_cb: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

pub struct AudioCaptureService {
    shared: Arc<CaptureShared>,
}

impl AudioCaptureService {
    pub fn start(initial_cfg: AudioSettings, events_tx: mpsc::UnboundedSender<CaptureEvent>) -> Self {
        let shared = Arc::new(CaptureShared {
            settings: Mutex::new(initial_cfg),
            remote_ptt: AtomicBool::new(false),
            running: AtomicBool::new(true),
            stream_broken: Arc::new(AtomicBool::new(false)),
            src_rate: AtomicU32::new(48_000),
            status: Mutex::new(MicStatusSnapshot {
                state: "Initializing mic...".into(),
                live_db: -96.0,
                peak_db: -96.0,
                ..Default::default()
            }),
            test_buf: Mutex::new(None),
            notify_cb: Mutex::new(None),
        });
        let worker_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("f1-audio-capture".into())
            .spawn(move || capture_thread_loop(worker_shared, events_tx))
            .ok();
        Self { shared }
    }

    pub fn set_notify_callback(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut g) = self.shared.notify_cb.lock() {
            *g = Some(cb);
        }
    }

    fn trigger_notify(shared: &CaptureShared) {
        if let Ok(g) = shared.notify_cb.lock() {
            if let Some(cb) = g.as_ref() {
                cb();
            }
        }
    }

    pub fn update_settings(&self, cfg: AudioSettings) {
        if let Ok(mut g) = self.shared.settings.lock() {
            *g = cfg;
        }
    }

    pub fn set_remote_ptt(&self, down: bool) {
        self.shared.remote_ptt.store(down, Ordering::Relaxed);
    }

    pub fn set_ui_state(&self, state: &str) {
        if let Ok(mut st) = self.shared.status.lock() {
            st.state = state.to_string();
        }
        Self::trigger_notify(&self.shared);
    }

    pub fn status(&self) -> MicStatusSnapshot {
        self.shared
            .status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub async fn run_3s_mic_test(&self, client: &reqwest::Client) -> MicTestResult {
        let cfg = self
            .shared
            .settings
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let dev_name = self.status().device_name;
        let cap_rate = self.shared.src_rate.load(Ordering::Acquire).max(8_000);

        if let Ok(mut tb) = self.shared.test_buf.lock() {
            *tb = Some(Vec::with_capacity((cap_rate as usize) * 3));
        }
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let samples_raw = self
            .shared
            .test_buf
            .lock()
            .ok()
            .and_then(|mut tb| tb.take())
            .unwrap_or_default();

        if samples_raw.is_empty() {
            return MicTestResult {
                ok: false,
                device_name: dev_name,
                duration_ms: 3000,
                peak_db: -96.0,
                rms_db: -96.0,
                error: "Microphone stream produced 0 samples. Select another input device.".into(),
                ..Default::default()
            };
        }

        // Resample the entire 3s buffer once so anti-alias filter never resets on chunk boundaries
        let samples = linear_resample_mono(&samples_raw, cap_rate, 16_000);
        let mut norm = samples.clone();
        apply_highpass_85hz(&mut norm, 16_000.0);
        apply_preamp_and_normalize(&mut norm, cfg.preamp_gain_db);
        let rms = rms_dbfs(&norm);
        let peak = peak_dbfs(&norm);

        let stt: SttResult = transcribe_pcm_16khz(client, &samples, &cfg).await;
        MicTestResult {
            ok: stt.ok,
            device_name: dev_name,
            duration_ms: ((samples.len() as f32 / 16_000.0) * 1000.0) as u64,
            peak_db: peak,
            rms_db: rms,
            transcript: stt.text,
            raw_transcript: stt.raw_text,
            engine: stt.engine,
            error: stt.error,
        }
    }
}

impl Drop for AudioCaptureService {
    fn drop(&mut self) {
        self.shared.running.store(false, Ordering::Relaxed);
    }
}

fn is_hotkey_down(codes: &[i32]) -> bool {
    #[cfg(windows)]
    {
        for &vk in codes {
            // SAFETY: GetAsyncKeyState is a stateless Win32 read of key press bit 0x8000.
            let state = unsafe { GetAsyncKeyState(vk) };
            if (state as u16 & 0x8000) != 0 {
                return true;
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = codes;
    }
    false
}

fn is_virtual_mic_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.contains("droidcam")
        || low.contains("amd streaming")
        || low.contains("stereo mix")
        || low.contains("vb-cable")
        || low.contains("virtual")
}

pub fn probe_all_inputs(window_ms: u64) -> Vec<(bool, String, String, usize, f32, f32)> {
    probe_inputs_filtered(window_ms, None, false)
}

fn probe_inputs_filtered(
    window_ms: u64,
    skip_id: Option<&str>,
    stop_before_virtual_if_found: bool,
) -> Vec<(bool, String, String, usize, f32, f32)> {
    let host = cpal::default_host();
    let Ok(devs) = host.input_devices() else { return Vec::new() };
    let mut candidates: Vec<(bool, String, String)> = Vec::new();
    for dev in devs {
        let Ok(id) = dev.id() else { continue };
        let id_str = id.to_string();
        if skip_id == Some(id_str.as_str()) {
            continue;
        }
        let name = device_display_name(&dev);
        candidates.push((is_virtual_mic_name(&name), id_str, name));
    }
    // Check real physical microphones before virtual audio cables/drivers
    candidates.sort_by_key(|(is_virt, _, _)| *is_virt);

    let mut out = Vec::with_capacity(candidates.len());
    let mut found_physical_live = false;
    for (is_virt, id_str, name) in candidates {
        if stop_before_virtual_if_found && is_virt && found_physical_live {
            break;
        }
        let q = Arc::new(Mutex::new(VecDeque::with_capacity(64)));
        let broken = Arc::new(AtomicBool::new(false));
        let Ok((stream, _, _, _)) = open_input_stream(&id_str, Arc::clone(&q), Arc::clone(&broken)) else {
            out.push((is_virt, id_str, name, 0, -96.0, 0.0));
            continue;
        };
        std::thread::sleep(Duration::from_millis(window_ms));
        drop(stream);
        let samples: Vec<f32> = q
            .lock()
            .map(|mut g| g.drain(..).flatten().collect())
            .unwrap_or_default();
        let rms = if samples.is_empty() { -96.0 } else { rms_dbfs(&samples) };
        let peak = samples.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
        if !is_virt && samples.len() >= 128 && (rms > -82.0 || peak >= 0.00025) {
            found_physical_live = true;
        }
        out.push((is_virt, id_str, name, samples.len(), rms, peak));
    }
    out
}

/// Probe non-default physical microphones when Windows default input produces dead digital silence (-96 dBFS).
fn find_live_fallback_input(skip_id: &str) -> Option<(String, String)> {
    let probes = probe_inputs_filtered(240, Some(skip_id), true);
    let mut best: Option<(f32, String, String)> = None;
    for (is_virt, id_str, name, n, rms, peak) in probes {
        if is_virt && best.is_some() {
            break;
        }
        if n >= 128 && (rms > -82.0 || peak >= 0.00025) {
            // Slight bonus for headset microphones when multiple live analog mics exist
            let score = if name.to_ascii_lowercase().contains("headset") {
                rms + 4.0
            } else {
                rms
            };
            if best.as_ref().is_none_or(|(b_score, _, _)| score > *b_score) {
                best = Some((score, id_str, name));
            }
        }
    }
    best.map(|(_, id, nm)| (id, nm))
}

fn capture_thread_loop(
    shared: Arc<CaptureShared>,
    events_tx: mpsc::UnboundedSender<CaptureEvent>,
) {
    let chunk_queue: Arc<Mutex<VecDeque<Vec<f32>>>> = Arc::new(Mutex::new(VecDeque::with_capacity(64)));
    let mut active_dev_key = String::from("__uninit__");
    let mut last_cfg_input = String::from("__uninit__");
    let mut auto_override_id: Option<String> = None;
    let mut auto_probed_at: Option<Instant> = None;
    let mut silent_ticks: u32 = 0;
    let mut broken_reopens_same_dev: u32 = 0;
    let mut active_stream: Option<cpal::Stream> = None;
    let mut src_rate = 48_000u32;

    let mut pre_roll: VecDeque<f32> = VecDeque::with_capacity(48_000);
    let mut rec_buf: Vec<f32> = Vec::with_capacity(48_000 * 15);
    let mut recording = false;
    let mut rec_started = Instant::now();
    let mut last_voice_active = Instant::now();
    let mut peak_hold_db = -96.0_f32;
    let mut last_peak_decay = Instant::now();
    let mut last_notified_db = -96.0_f32;
    let mut last_vu_notify = Instant::now();

    while shared.running.load(Ordering::Relaxed) {
        let cfg = shared
            .settings
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        if cfg.input_device != last_cfg_input {
            last_cfg_input = cfg.input_device.clone();
            auto_override_id = None;
            auto_probed_at = None;
            silent_ticks = 0;
        }

        if shared.stream_broken.swap(false, Ordering::AcqRel) {
            active_stream = None;
        }

        let target_dev = if cfg.input_device.trim().is_empty() {
            auto_override_id.clone().unwrap_or_default()
        } else {
            cfg.input_device.clone()
        };

        if target_dev != active_dev_key || active_stream.is_none() {
            let switched_target = target_dev != active_dev_key;
            if switched_target {
                silent_ticks = 0;
                broken_reopens_same_dev = 0;
            } else if active_stream.is_none() && active_dev_key != "__uninit__" {
                broken_reopens_same_dev = broken_reopens_same_dev.saturating_add(1);
            }
            active_stream = None;
            active_dev_key = target_dev.clone();
            pre_roll.clear();
            match open_input_stream(&target_dev, Arc::clone(&chunk_queue), Arc::clone(&shared.stream_broken)) {
                Ok((stream, dev_id, dev_name, sr)) => {
                    src_rate = sr;
                    shared.src_rate.store(sr, Ordering::Release);
                    active_stream = Some(stream);
                    if let Ok(mut st) = shared.status.lock() {
                        st.active = true;
                        st.device_id = dev_id;
                        st.device_name = dev_name;
                        st.state = "Ready".into();
                        st.last_error.clear();
                    }
                    AudioCaptureService::trigger_notify(&shared);
                }
                Err(err) => {
                    if let Ok(mut st) = shared.status.lock() {
                        st.active = false;
                        st.state = "Mic unavailable".into();
                        st.last_error = err.to_string();
                    }
                    AudioCaptureService::trigger_notify(&shared);
                    std::thread::sleep(Duration::from_millis(600));
                    continue;
                }
            }
        }

        // Drain raw native-rate audio chunks from WASAPI callback (resample once per utterance!)
        let drained: Vec<Vec<f32>> = if let Ok(mut q) = chunk_queue.lock() {
            q.drain(..).collect()
        } else {
            Vec::new()
        };

        let mut fresh_raw = Vec::new();
        for c in drained {
            fresh_raw.extend_from_slice(&c);
        }

        let ptt_down = shared.remote_ptt.load(Ordering::Relaxed) || is_hotkey_down(&cfg.ptt_key_codes);
        let mut live_db_now = -96.0_f32;

        if !fresh_raw.is_empty() {
            let gain_lin = 10.0_f32.powf(cfg.preamp_gain_db.clamp(-12.0, 24.0) / 20.0);
            let gained: Vec<f32> = fresh_raw.iter().map(|&s| (s * gain_lin).clamp(-1.0, 1.0)).collect();
            live_db_now = rms_dbfs(&gained);
            if live_db_now > peak_hold_db || last_peak_decay.elapsed() > Duration::from_millis(1200) {
                peak_hold_db = live_db_now.max(peak_hold_db - 1.8);
                last_peak_decay = Instant::now();
            }

            if live_db_now <= -82.0 {
                silent_ticks = silent_ticks.saturating_add(1);
            } else {
                silent_ticks = 0;
            }

            if let Ok(mut tb) = shared.test_buf.lock() {
                if let Some(buf) = tb.as_mut() {
                    if buf.len() < (src_rate as usize) * 4 {
                        buf.extend_from_slice(&fresh_raw);
                    }
                }
            }

            // Maintain pre-roll ring buffer at native src_rate (e.g. 300ms)
            let pre_cap = (((cfg.pre_roll_ms.clamp(100, 800) as usize) * src_rate as usize) / 1000).max(1600);
            for &s in &fresh_raw {
                if pre_roll.len() >= pre_cap {
                    pre_roll.pop_front();
                }
                pre_roll.push_back(s);
            }

            if let Ok(mut st) = shared.status.lock() {
                st.live_db = (live_db_now * 10.0).round() / 10.0;
                st.peak_db = (peak_hold_db * 10.0).round() / 10.0;
            }
            if (live_db_now - last_notified_db).abs() >= 1.5 && last_vu_notify.elapsed() >= Duration::from_millis(50) {
                last_notified_db = live_db_now;
                last_vu_notify = Instant::now();
                AudioCaptureService::trigger_notify(&shared);
            }
        } else if active_stream.is_some() {
            // Also count empty ticks in case an unplugged/muted WASAPI input stalls delivery
            silent_ticks = silent_ticks.saturating_add(1);
        }

        // If System Default mic is dead digital silence (-82..-96 dBFS or repeated WASAPI errors), auto-switch to an active physical mic
        if !recording
            && cfg.input_device.trim().is_empty()
            && auto_override_id.is_none()
            && (silent_ticks >= 30 || broken_reopens_same_dev >= 4)
            && auto_probed_at.is_none_or(|t| t.elapsed() > Duration::from_secs(30))
        {
            auto_probed_at = Some(Instant::now());
            let cur_id = shared.status.lock().map(|s| s.device_id.clone()).unwrap_or_default();
            let cur_name = shared.status.lock().map(|s| s.device_name.clone()).unwrap_or_default();
            active_stream = None;
            if let Some((fb_id, fb_name)) = find_live_fallback_input(&cur_id) {
                auto_override_id = Some(fb_id);
                let _ = events_tx.send(CaptureEvent::AutoSwitchedMic {
                    from: cur_name,
                    to: fb_name,
                });
                continue;
            }
        }

        let vad_mode = cfg.capture_mode == "vad";
        let vad_open = vad_mode && live_db_now >= cfg.vad_threshold_db;
        let trigger_active = ptt_down || vad_open;

        if trigger_active {
            last_voice_active = Instant::now();
        }

        if !recording && trigger_active {
            recording = true;
            rec_started = Instant::now();
            rec_buf.clear();
            rec_buf.extend(pre_roll.iter().copied());
            let _ = events_tx.send(CaptureEvent::PttOpened);
            if let Ok(mut st) = shared.status.lock() {
                st.recording = true;
                st.state = "SPEAK NOW...".into();
            }
            AudioCaptureService::trigger_notify(&shared);
        } else if recording {
            if !fresh_raw.is_empty() {
                rec_buf.extend_from_slice(&fresh_raw);
            }
            let hang_ms = if vad_mode {
                cfg.hang_ms.clamp(300, 1400)
            } else {
                // Short 160ms release tail on explicit PTT: the driver already released the key
                cfg.hang_ms.clamp(120, 1400).min(160)
            };
            let hang = Duration::from_millis(hang_ms);
            let max_len = rec_started.elapsed() >= Duration::from_secs(14);
            let timed_out = !trigger_active && last_voice_active.elapsed() >= hang;
            if timed_out || max_len {
                recording = false;
                let captured_raw = std::mem::take(&mut rec_buf);
                let captured_16k = linear_resample_mono(&captured_raw, src_rate, 16_000);
                if let Ok(mut st) = shared.status.lock() {
                    st.recording = false;
                    st.state = if captured_16k.len() >= 2880 {
                        "Processing radio..."
                    } else {
                        "Ready"
                    }
                    .into();
                }
                AudioCaptureService::trigger_notify(&shared);
                if captured_16k.len() >= 2880 {
                    let _ = events_tx.send(CaptureEvent::UtteranceReady(captured_16k));
                }
            }
        }

        std::thread::sleep(Duration::from_millis(16));
    }
    drop(active_stream);
}

fn open_input_stream(
    id_or_name: &str,
    queue: Arc<Mutex<VecDeque<Vec<f32>>>>,
    stream_broken: Arc<AtomicBool>,
) -> anyhow::Result<(cpal::Stream, String, String, u32)> {
    let host = cpal::default_host();
    let dev = resolve_input_device(&host, id_or_name)
        .ok_or_else(|| anyhow::anyhow!("No audio input device available"))?;
    let dev_id = dev.id()?.to_string();
    let dev_name = device_display_name(&dev);
    let supported = dev.default_input_config()?;
    let sr = supported.sample_rate();
    let ch = supported.channels() as usize;
    let fmt = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let err_fn = move |_e: cpal::Error| {
        stream_broken.store(true, Ordering::Release);
    };

    let stream = match fmt {
        SampleFormat::F32 => build_in_typed::<f32>(&dev, config, ch, queue, err_fn)?,
        SampleFormat::I16 => build_in_typed::<i16>(&dev, config, ch, queue, err_fn)?,
        SampleFormat::I32 => build_in_typed::<i32>(&dev, config, ch, queue, err_fn)?,
        SampleFormat::U16 => build_in_typed::<u16>(&dev, config, ch, queue, err_fn)?,
        other => anyhow::bail!("Unsupported input sample format: {other:?}"),
    };
    stream.play()?;
    Ok((stream, dev_id, dev_name, sr))
}

fn build_in_typed<T>(
    dev: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    queue: Arc<Mutex<VecDeque<Vec<f32>>>>,
    err_fn: impl FnMut(cpal::Error) + Send + 'static,
) -> anyhow::Result<cpal::Stream>
where
    T: cpal::SizedSample,
    f32: FromSample<T>,
{
    let ch = channels.max(1);
    let stream = dev.build_input_stream(
        config,
        move |data: &[T], _: &_| {
            let mut mono = Vec::with_capacity(data.len() / ch + 1);
            for frame in data.chunks(ch) {
                let mut sum = 0.0_f32;
                for &s in frame {
                    sum += f32::from_sample(s);
                }
                mono.push(sum / frame.len() as f32);
            }
            if let Ok(mut q) = queue.try_lock() {
                if q.len() >= 64 {
                    q.pop_front();
                }
                q.push_back(mono);
            }
        },
        err_fn,
        None,
    )?;
    Ok(stream)
}
