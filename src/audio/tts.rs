//! Pure-Rust Edge Neural TTS (Ryan UK `en-GB-RyanNeural`, Sec-MS-GEC v2 DRM),
//! FIA Radio EQ mastering, and ultra-low-latency cpal WASAPI playback with <=25ms barge-in.

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, SampleFormat};
use futures_util::{SinkExt, StreamExt};
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{self, ClientRequestBuilder, Message};

use crate::config::AudioSettings;

use super::devices::{device_display_name, resolve_output_device};
use super::dsp::{
    apply_fia_radio_dsp, decode_mp3_to_mono_f32, linear_resample_mono, normalize_f1_en_phonetics,
    synthesize_fia_chirp,
};

const EDGE_WSS_BASE: &str =
    "wss://speech.platform.bing.com/consumer/speech/synthesize/readaloud/edge/v1?TrustedClientToken=6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const EDGE_GEC_VERSION: &str = "2-143.0.3650.75";
const TRUSTED_CLIENT_TOKEN: &str = "6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const EDGE_ORIGIN: &str = "chrome-extension://jdiccldimpdaibmpdkjnbmckianbfold";
const EDGE_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0";
const RYAN_VOICE: &str = "en-GB-RyanNeural";

const WIN_EPOCH_SEC: f64 = 11_644_473_600.0;
const SHA256_INIT: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
];
const SHA256_STATE: [u32; 8] = [
    0xFD9FBEA2, 0x91243CE7, 0xBE499094, 0xCD2E1E0A, 0x6C006F49, 0x04BD35AB, 0xFEB0A7E4, 0x03EFFBD2,
];
const SHA256_SCHED: [u32; 14] = [
    0xEB24BF9E, 0x1558691F, 0xA0C09EE2, 0x0CFA32BA, 0xA622EE8C, 0xD1DD9491, 0xC0DD25A0,
    0xF9E70AB6, 0xF0C31573, 0x7058CE4E, 0x7188E606, 0x00E5AB33, 0xD258B060, 0x72766564,
];
const SHA256_K: [u32; 64] = [
    0x428A2F98, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5, 0x3956C25B, 0x59F111F1, 0x923F82A4, 0xAB1C5ED5,
    0xD807AA98, 0x12835B01, 0x243185BE, 0x550C7DC3, 0x72BE5D74, 0x80DEB1FE, 0x9BDC06A7, 0xC19BF174,
    0xE49B69C1, 0xEFBE4786, 0x0FC19DC6, 0x240CA1CC, 0x2DE92C6F, 0x4A7484AA, 0x5CB0A9DC, 0x76F988DA,
    0x983E5152, 0xA831C66D, 0xB00327C8, 0xBF597FC7, 0xC6E00BF3, 0xD5A79147, 0x06CA6351, 0x14292967,
    0x27B70A85, 0x2E1B2138, 0x4D2C6DFC, 0x53380D13, 0x650A7354, 0x766A0ABB, 0x81C2C92E, 0x92722C85,
    0xA2BFE8A1, 0xA81A664B, 0xC24B8B70, 0xC76C51A3, 0xD192E819, 0xD6990624, 0xF40E3585, 0x106AA070,
    0x19A4C116, 0x1E376C08, 0x2748774C, 0x34B0BCB5, 0x391C0CB3, 0x4ED8AA4A, 0x5B9CCA4F, 0x682E6FF3,
    0x748F82EE, 0x78A5636F, 0x84C87814, 0x8CC70208, 0x90BEFFFA, 0xA4506CEB, 0xBEF9A3F7, 0xC67178F2,
];
const SHA256_ADJ: u32 = 0xC9DC06A7;
const SHA256_SIGMA0_ADJ: u32 = 0x059C0B80;
const SHA256_SIGMA1_ADJ: u32 = 0x000B92C0;
const CS64_COEFFS: [(u32, u32); 14] = [
    (0xE82E91B1, 0xB32700D0), (0x44DE24C6, 0x88DFF51D), (0x3BEB65BC, 0x29514038),
    (0xC89C5933, 0xB328CBDF), (0x8D1EC211, 0xD405B4D5), (0x314EF5D5, 0x26E55F3C),
    (0xE92491B1, 0x607801C6), (0xF0A5B9D5, 0x82B2C1FB), (0x06064CF3, 0xFA51A3DA),
    (0xDA79FA60, 0x207CC464), (0xBED20560, 0x3C3C74F3), (0x89F9C9F8, 0xD2D14B61),
    (0x35FA38C6, 0xBB04A2C1), (0xCB49E3C6, 0xC5626167),
];

#[inline]
fn sigma0(v: u32) -> u32 {
    v.rotate_right(7) ^ v.rotate_right(18) ^ (v >> 3)
}

#[inline]
fn sigma1(v: u32) -> u32 {
    v.rotate_right(17) ^ v.rotate_right(19) ^ (v >> 10)
}

fn sha256_rounds(state: [u32; 8], words: &[u32; 64], first_round: usize) -> [u32; 8] {
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
    for idx in first_round..64 {
        let k = if first_round == 14 && idx == 14 { SHA256_ADJ } else { SHA256_K[idx] };
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(k).wrapping_add(words[idx]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    [a, b, c, d, e, f, g, h]
}

fn expand_sha256_schedule(words: &mut Vec<u32>, first_word: usize) {
    for idx in first_word..64 {
        let w = sigma1(words[idx - 2])
            .wrapping_add(words[idx - 7])
            .wrapping_add(sigma0(words[idx - 15]))
            .wrapping_add(words[idx - 16]);
        words.push(w);
    }
}

fn edge_sha256_digest(data: &[u8]) -> [u8; 32] {
    let mut words = vec![0u32; 14];
    words.push(u32::from_be_bytes([0, data[0], data[1], data[2]]));
    words.push(u32::from_be_bytes([data[3], data[4], data[5], data[6]]));
    for idx in 16..30 {
        let mut val = SHA256_SCHED[idx - 16];
        if idx >= 16 {
            let s1 = sigma1(words[idx - 2]);
            val = val.wrapping_add(if idx == 16 { s1 ^ SHA256_SIGMA1_ADJ } else { s1 });
        }
        if idx >= 21 {
            val = val.wrapping_add(words[idx - 7]);
        }
        if idx >= 29 {
            let s0 = sigma0(words[idx - 15]);
            val = val.wrapping_add(if idx == 29 { s0 ^ SHA256_SIGMA0_ADJ } else { s0 });
        }
        words.push(val);
    }
    words.push(
        sigma1(words[28])
            .wrapping_add(words[23])
            .wrapping_add(sigma0(words[15]))
            .wrapping_add(words[14])
            .wrapping_add(SHA256_ADJ)
            .wrapping_sub(SHA256_K[14]),
    );
    expand_sha256_schedule(&mut words, 31);
    let w64: [u32; 64] = words.try_into().unwrap();
    let working = sha256_rounds(SHA256_STATE, &w64, 14);
    let mut state = [0u32; 8];
    for i in 0..8 {
        state[i] = SHA256_INIT[i].wrapping_add(working[i]);
    }

    let length = 57 + data.len();
    let mut padded = data[7..].to_vec();
    padded.push(0x80);
    let pad_zeros = (55isize - (length as isize)).rem_euclid(64) as usize;
    padded.extend(std::iter::repeat_n(0u8, pad_zeros));
    padded.extend_from_slice(&((length as u64) * 8).to_be_bytes());

    for blk in padded.chunks_exact(64) {
        let mut bw = Vec::with_capacity(64);
        for c in blk.chunks_exact(4) {
            bw.push(u32::from_be_bytes([c[0], c[1], c[2], c[3]]));
        }
        expand_sha256_schedule(&mut bw, 16);
        let arr: [u32; 64] = bw.try_into().unwrap();
        let w = sha256_rounds(state, &arr, 0);
        for i in 0..8 {
            state[i] = state[i].wrapping_add(w[i]);
        }
    }
    let mut out = [0u8; 32];
    for (i, &w) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
    }
    out
}

fn edge_cs64_digest(data: &[u8], digest: &[u8; 32]) -> (u32, u32) {
    let key_a = u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]) | 1;
    let key_b = u32::from_le_bytes([digest[4], digest[5], digest[6], digest[7]]) | 1;
    let fa = key_a.wrapping_mul(0x82893933);
    let fb = key_b.wrapping_mul(0x82893933);

    let mut terms = Vec::with_capacity(32);
    let mut offsets = Vec::with_capacity(32);
    for (idx, &(c, o)) in CS64_COEFFS.iter().enumerate() {
        terms.push(c.wrapping_mul(if idx % 2 == 0 { fa } else { fb }));
        offsets.push(o);
    }

    let mut prefixed = Vec::with_capacity(1 + data.len() + 7);
    prefixed.push(0);
    prefixed.extend_from_slice(data);
    while prefixed.len() % 4 != 0 {
        prefixed.push(0);
    }
    let mut words = Vec::with_capacity(prefixed.len() / 4 + 1);
    for c in prefixed.chunks_exact(4) {
        words.push(u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
    }
    if words.len() % 2 != 0 {
        words.push(0);
    }
    for (idx, word) in words.into_iter().enumerate() {
        let mut term = word.wrapping_mul(if idx % 2 == 0 { key_a } else { key_b });
        let mut offset = word.rotate_left(16).wrapping_mul(if idx % 2 == 0 { 0xEF0569FB } else { 0xC31713DB });
        if idx == 0 {
            term = term.wrapping_add(0xF2F90B1A_u32.wrapping_mul(fa));
            offset = offset.wrapping_add(0x0B1A0000);
        }
        terms.push(term);
        offsets.push(offset);
    }

    let mut swap_acc = 0u32;
    let mut swap_last = 0u32;
    let mut state = 0u32;
    let mut acc = 0u32;
    for idx in (0..terms.len()).step_by(2) {
        let x = terms[idx];
        let y = terms[idx + 1];
        let t = offsets[idx].wrapping_add(x).rotate_left(16);
        let q = t.wrapping_mul(0x76F50F34);
        swap_acc = swap_acc.wrapping_add(q.rotate_left(16).wrapping_mul(0xC3EFEA97).wrapping_add(q));
        let t = offsets[idx + 1].wrapping_add(y).rotate_left(16);
        let q = t.wrapping_mul(0x1881CE3C);
        swap_last = q.rotate_left(16).wrapping_mul(0x35BD1EC9).wrapping_add(q);
        swap_acc = swap_acc.wrapping_add(swap_last);

        state = state.wrapping_mul(key_a).wrapping_add(x);
        state = state.rotate_left(16).wrapping_mul(0xCF98B111);
        state = state.rotate_left(16).wrapping_mul(0x87085B9F);
        state = state.rotate_left(16).wrapping_mul(0x12CEB96D);
        state = state.rotate_left(16).wrapping_mul(0x257E1D83);
        acc = acc.wrapping_add(state);
        let mut t2 = state.wrapping_mul(key_b).wrapping_add(y);
        t2 = t2.rotate_left(16).wrapping_mul(0xA27416F5);
        t2 = t2.rotate_left(16).wrapping_mul(0xD38396FF);
        state = t2.rotate_left(16).wrapping_mul(0x7C932B89).rotate_left(16).wrapping_mul(0xBFA49F69);
        acc = acc.wrapping_add(state);
    }
    (swap_last ^ state, swap_acc ^ acc)
}

/// Exact Edge Neural TTS v2 `Sec-MS-GEC` DRM token generator.
pub fn generate_sec_ms_gec_v2(unix_timestamp: Option<f64>) -> String {
    let mut ticks = unix_timestamp.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    });
    ticks += WIN_EPOCH_SEC;
    ticks -= ticks % 300.0;
    ticks *= 1e9 / 100.0;
    let payload = format!("{ticks:.0}{TRUSTED_CLIENT_TOKEN}");
    let digest = edge_sha256_digest(payload.as_bytes());
    let (w0, w1) = edge_cs64_digest(payload.as_bytes(), &digest);
    let mut cs_bytes = [0u8; 8];
    cs_bytes[..4].copy_from_slice(&w0.to_le_bytes());
    cs_bytes[4..].copy_from_slice(&w1.to_le_bytes());
    let cs_hex: String = cs_bytes.iter().map(|b| format!("{b:02X}")).collect();
    let sha_hex: String = digest.iter().map(|b| format!("{b:02X}")).collect();
    format!("{cs_hex}-{sha_hex}")
}

fn hex_uuid() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

type EdgeWs = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Single pre-handshaken Edge socket (TLS + WS upgrade + speech.config done), so the
/// first clause of a reply skips the connection setup. Only one is held: minimal RAM.
static WARM_EDGE_WS: std::sync::OnceLock<Mutex<Option<(Instant, EdgeWs)>>> = std::sync::OnceLock::new();
const WARM_WS_MAX_AGE: Duration = Duration::from_secs(20);

fn warm_slot() -> &'static Mutex<Option<(Instant, EdgeWs)>> {
    WARM_EDGE_WS.get_or_init(|| Mutex::new(None))
}

/// Open a fresh Edge socket and send `speech.config`; ready for an SSML request.
async fn open_edge_ws() -> anyhow::Result<EdgeWs> {
    let conn_id = hex_uuid();
    let gec = generate_sec_ms_gec_v2(None);
    let url = format!("{EDGE_WSS_BASE}&ConnectionId={conn_id}&Sec-MS-GEC={gec}&Sec-MS-GEC-Version={EDGE_GEC_VERSION}");
    let uri: tungstenite::http::Uri = url.parse()?;
    let muid = hex_uuid().to_ascii_uppercase();
    let req = ClientRequestBuilder::new(uri)
        .with_header("Pragma", "no-cache")
        .with_header("Cache-Control", "no-cache")
        .with_header("Origin", EDGE_ORIGIN)
        .with_header("User-Agent", EDGE_UA)
        .with_header("Accept-Language", "en-US,en;q=0.9")
        .with_header("Cookie", format!("muid={muid};"));

    let (mut ws, _) = tokio::time::timeout(
        Duration::from_millis(2200),
        tokio_tungstenite::connect_async(req),
    )
    .await??;

    let ts = chrono::Utc::now().format("%a %b %d %Y %H:%M:%S GMT+0000 (Coordinated Universal Time)");
    let cfg_msg = format!(
        "X-Timestamp:{ts}\r\nContent-Type:application/json; charset=utf-8\r\nPath:speech.config\r\n\r\n\
         {{\"context\":{{\"synthesis\":{{\"audio\":{{\"metadataoptions\":{{\"sentenceBoundaryEnabled\":\"true\",\"wordBoundaryEnabled\":\"false\"}},\"outputFormat\":\"audio-24khz-48kbitrate-mono-mp3\"}}}}}}}}\r\n"
    );
    ws.send(Message::Text(cfg_msg.into())).await?;
    Ok(ws)
}

/// Refill the warm-socket slot in the background (no-op if still fresh).
pub fn refill_warm_edge_ws() {
    if let Ok(g) = warm_slot().lock() {
        if g.as_ref().is_some_and(|(t, _)| t.elapsed() < WARM_WS_MAX_AGE / 2) {
            return;
        }
    }
    tokio::spawn(async {
        if let Ok(ws) = open_edge_ws().await {
            if let Ok(mut g) = warm_slot().lock() {
                *g = Some((Instant::now(), ws));
            }
        }
    });
}

/// Synthesize British F1 Ryan (`en-GB-RyanNeural`) MP3 via Edge WebSocket.
pub async fn synthesize_edge_ryan_mp3(text: &str, rate_pct: i32, pitch_hz: i32) -> anyhow::Result<Vec<u8>> {
    let warm = warm_slot()
        .lock()
        .ok()
        .and_then(|mut g| g.take())
        .filter(|(t, _)| t.elapsed() < WARM_WS_MAX_AGE)
        .map(|(_, ws)| ws);
    refill_warm_edge_ws();
    let mut ws = match warm {
        Some(ws) => ws,
        None => open_edge_ws().await?,
    };
    let ts = chrono::Utc::now().format("%a %b %d %Y %H:%M:%S GMT+0000 (Coordinated Universal Time)");

    let req_id = hex_uuid();
    let rate_str = format!("{rate_pct:+}%");
    let pitch_str = format!("{pitch_hz:+}Hz");
    let escaped = xml_escape(text);
    let ssml = format!(
        "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='en-US'>\
         <voice name='{RYAN_VOICE}'><prosody pitch='{pitch_str}' rate='{rate_str}' volume='+0%'>{escaped}</prosody></voice></speak>"
    );
    let ssml_msg = format!(
        "X-RequestId:{req_id}\r\nContent-Type:application/ssml+xml\r\nX-Timestamp:{ts}Z\r\nPath:ssml\r\n\r\n{ssml}"
    );
    ws.send(Message::Text(ssml_msg.into())).await?;

    let mut mp3 = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(3200);
    while let Ok(Some(msg)) = tokio::time::timeout_at(deadline, ws.next()).await {
        match msg? {
            Message::Text(txt) => {
                if txt.contains("Path:turn.end") {
                    break;
                }
            }
            Message::Binary(bin) => {
                if bin.len() >= 2 {
                    let hlen = u16::from_be_bytes([bin[0], bin[1]]) as usize;
                    if 2 + hlen <= bin.len() {
                        let hdr = String::from_utf8_lossy(&bin[2..2 + hlen]);
                        if hdr.contains("Path:audio") {
                            mp3.extend_from_slice(&bin[2 + hlen..]);
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    if mp3.len() < 128 {
        anyhow::bail!("Edge TTS returned insufficient MP3 audio ({} bytes)", mp3.len());
    }
    Ok(mp3)
}

async fn synthesize_google_gb_mp3(client: &reqwest::Client, text: &str) -> anyhow::Result<Vec<u8>> {
    let url = format!(
        "https://translate.google.com/translate_tts?ie=UTF-8&tl=en-GB&client=tw-ob&q={}",
        urlencoding::encode(text)
    );
    let resp = client
        .get(url)
        .timeout(Duration::from_millis(2500))
        .header("User-Agent", "Mozilla/5.0")
        .send()
        .await?
        .error_for_status()?;
    let bytes = resp.bytes().await?;
    if bytes.len() < 128 {
        anyhow::bail!("Google TTS audio too short");
    }
    Ok(bytes.to_vec())
}

#[derive(Clone)]
struct SpeechJob {
    priority: u8,
    seq: u64,
    text: String,
    is_chirp: bool,
    gen_at_submit: u64,
    queued_at: Instant,
}

impl PartialEq for SpeechJob {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority && self.seq == other.seq
    }
}
impl Eq for SpeechJob {}
impl PartialOrd for SpeechJob {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for SpeechJob {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.priority.cmp(&self.priority).then_with(|| other.seq.cmp(&self.seq))
    }
}

struct PlaybackRing {
    samples: VecDeque<f32>,
    active_gen: u64,
}

struct AudioOutShared {
    settings: Mutex<AudioSettings>,
    resolved_output_name: Mutex<String>,
    interrupt_gen: AtomicU64,
    seq: AtomicU64,
    out_rate: AtomicU64,
    ring: Mutex<PlaybackRing>,
    queue: Mutex<BinaryHeap<SpeechJob>>,
    cv: Condvar,
    cache: Mutex<HashMap<String, (Vec<f32>, u32)>>,
}

pub struct RadioStreamHandle {
    _manager: Arc<AudioOutShared>,
    tx: mpsc::UnboundedSender<Option<String>>,
    priority: u8,
}

impl RadioStreamHandle {
    pub fn push_clause(&self, clause: &str) {
        let clean = clause.trim();
        if !clean.is_empty() {
            let _ = self.tx.send(Some(clean.to_string()));
        }
    }

    pub fn finish(&self) {
        let _ = self.tx.send(None);
    }

    pub fn priority(&self) -> u8 {
        self.priority
    }
}

pub struct AudioOutputManager {
    shared: Arc<AudioOutShared>,
    rt_handle: tokio::runtime::Handle,
    http: reqwest::Client,
}

impl AudioOutputManager {
    pub fn start(initial_cfg: AudioSettings, rt_handle: tokio::runtime::Handle) -> Arc<Self> {
        let shared = Arc::new(AudioOutShared {
            settings: Mutex::new(initial_cfg),
            resolved_output_name: Mutex::new("System Default".into()),
            interrupt_gen: AtomicU64::new(1),
            seq: AtomicU64::new(1),
            out_rate: AtomicU64::new(48_000),
            ring: Mutex::new(PlaybackRing {
                samples: VecDeque::with_capacity(48_000 * 8),
                active_gen: 1,
            }),
            queue: Mutex::new(BinaryHeap::new()),
            cv: Condvar::new(),
            cache: Mutex::new(HashMap::new()),
        });
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(4)
            .build()
            .unwrap_or_default();

        let mgr = Arc::new(Self {
            shared: Arc::clone(&shared),
            rt_handle,
            http,
        });

        let play_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("f1-audio-out".into())
            .spawn(move || output_device_loop(play_shared))
            .ok();

        let synth_mgr = Arc::clone(&mgr);
        std::thread::Builder::new()
            .name("f1-tts-worker".into())
            .spawn(move || tts_worker_loop(synth_mgr))
            .ok();

        // Prewarm core spotter and critical alert phrases cleanly in background
        let warm_mgr = Arc::clone(&mgr);
        mgr.rt_handle.spawn(async move {
            // Keep one Edge socket warm (refreshed every 10 s) so replies start without handshake.
            let keep = tokio::spawn(async {
                loop {
                    refill_warm_edge_ws();
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
            });
            let _ = keep;
            for phrase in [
                "Car on the left, hold your line.",
                "Car on the right, hold your line.",
                "Three wide! Watch left and right.",
                "All clear.",
                "DRS is now enabled.",
                "Box, box this lap.",
                "Yellow flag ahead, no overtaking.",
                "Green flag, track is clear.",
                "Blue flag, let the faster car through.",
                "Copy that.",
            ] {
                let _ = warm_mgr.synthesize_cached(phrase, 1).await;
            }
        });

        mgr
    }

    pub fn update_settings(&self, cfg: AudioSettings) {
        if let Ok(mut g) = self.shared.settings.lock() {
            *g = cfg;
        }
    }

    pub fn current_output_device_name(&self) -> String {
        self.shared
            .resolved_output_name
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "System Default".into())
    }

    /// Instantly interrupt any speaking audio within <=25ms (PTT barge-in).
    pub fn interrupt(&self, clear_queue: bool) {
        let new_gen = self.shared.interrupt_gen.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut ring) = self.shared.ring.lock() {
            ring.samples.clear();
            ring.active_gen = new_gen;
        }
        if clear_queue {
            if let Ok(mut q) = self.shared.queue.lock() {
                q.clear();
            }
        }
        self.shared.cv.notify_all();
    }

    pub fn play_chirp(&self, open: bool) {
        let cfg = self.shared.settings.lock().map(|g| g.clone()).unwrap_or_default();
        let sr = self.shared.out_rate.load(Ordering::Relaxed).max(22_050) as u32;
        let mut pcm = synthesize_fia_chirp(open, sr);
        let vol = cfg.alert_volume.clamp(0.0, 1.5);
        for s in &mut pcm {
            *s = (*s * vol).clamp(-0.98, 0.98);
        }
        let epoch = self.shared.interrupt_gen.load(Ordering::Relaxed);
        self.push_playback_samples(&pcm, epoch);
    }

    pub fn play_test_beep(&self) {
        self.interrupt(true);
        self.play_chirp(true);
        std::thread::sleep(Duration::from_millis(80));
        self.play_chirp(false);
    }

    pub fn speak_test_voice(&self) {
        self.interrupt(true);
        self.speak("Radio check, loud and clear. Pit wall telemetry is online.", 1);
    }

    pub fn speak(&self, text: &str, priority: u8) {
        let clean = text.trim();
        if clean.is_empty() {
            return;
        }
        if priority == 0 {
            self.interrupt(false);
        }
        let epoch = self.shared.interrupt_gen.load(Ordering::Relaxed);
        let clauses = if clean.len() <= 240 {
            vec![clean.to_string()]
        } else {
            split_sentences(clean)
        };
        if let Ok(mut q) = self.shared.queue.lock() {
            if (priority == 2 && q.len() >= 4) || (priority >= 3 && q.len() >= 2) {
                return;
            }
            for clause in clauses {
                if q.iter().any(|existing| existing.text == clause) {
                    continue;
                }
                let seq = self.shared.seq.fetch_add(1, Ordering::Relaxed);
                q.push(SpeechJob {
                    priority,
                    seq,
                    text: clause,
                    is_chirp: false,
                    gen_at_submit: epoch,
                    queued_at: Instant::now(),
                });
            }
        }
        self.shared.cv.notify_one();
    }

    pub fn begin_stream(self: &Arc<Self>, priority: u8) -> RadioStreamHandle {
        if priority <= 1 {
            self.interrupt(false);
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<Option<String>>();
        let mgr = Arc::clone(self);
        let epoch = self.shared.interrupt_gen.load(Ordering::Relaxed);
        self.rt_handle.spawn(async move {
            // Pipeline: synthesize every clause as soon as it arrives (in parallel),
            // play them strictly in order, so clause N+1 is ready when N finishes.
            let (jtx, mut jrx) = mpsc::unbounded_channel::<tokio::task::JoinHandle<anyhow::Result<(Vec<f32>, u32)>>>();
            let synth_mgr = Arc::clone(&mgr);
            let feeder = tokio::spawn(async move {
                while let Some(opt_clause) = rx.recv().await {
                    let Some(clause) = opt_clause else { break };
                    if synth_mgr.shared.interrupt_gen.load(Ordering::Relaxed) != epoch {
                        break;
                    }
                    let m = Arc::clone(&synth_mgr);
                    let _ = jtx.send(tokio::spawn(async move { m.synthesize_cached(&clause, priority).await }));
                }
            });
            let mut opened = false;
            while let Some(job) = jrx.recv().await {
                if mgr.shared.interrupt_gen.load(Ordering::Relaxed) != epoch {
                    break;
                }
                if !opened {
                    mgr.play_chirp(true);
                    opened = true;
                }
                if let Ok(Ok((pcm, sr))) = job.await {
                    if mgr.shared.interrupt_gen.load(Ordering::Relaxed) != epoch {
                        break;
                    }
                    mgr.play_mono_pcm_blocking(&pcm, sr, epoch).await;
                }
            }
            feeder.abort();
            if opened && mgr.shared.interrupt_gen.load(Ordering::Relaxed) == epoch {
                mgr.play_chirp(false);
            }
        });
        RadioStreamHandle {
            _manager: Arc::clone(&self.shared),
            tx,
            priority,
        }
    }

    async fn synthesize_cached(&self, clause: &str, priority: u8) -> anyhow::Result<(Vec<f32>, u32)> {
        let cfg = self.shared.settings.lock().map(|g| g.clone()).unwrap_or_default();
        let norm = normalize_f1_en_phonetics(clause);
        let cache_key = format!("{}|{}|{}", priority, cfg.radio_fx, norm);
        if let Ok(c) = self.shared.cache.lock() {
            if let Some(hit) = c.get(&cache_key) {
                return Ok(hit.clone());
            }
        }

        let rate = match priority {
            0 | 1 => cfg.tts_rate_pct + 6,
            3 => cfg.tts_rate_pct - 2,
            _ => cfg.tts_rate_pct,
        };
        let pitch = match priority {
            0 | 1 => cfg.tts_pitch_hz + 2,
            3 => cfg.tts_pitch_hz - 1,
            _ => cfg.tts_pitch_hz,
        };

        let mp3 = match synthesize_edge_ryan_mp3(&norm, rate, pitch).await {
            Ok(bytes) => bytes,
            Err(_) => synthesize_google_gb_mp3(&self.http, &norm).await?,
        };
        let (mono, sr) = decode_mp3_to_mono_f32(&mp3)?;
        let mastered = apply_fia_radio_dsp(&mono, sr as f32, cfg.radio_fx);

        if let Ok(mut c) = self.shared.cache.lock() {
            if c.len() >= 64 {
                if let Some(first_k) = c.keys().next().cloned() {
                    c.remove(&first_k);
                }
            }
            c.insert(cache_key, (mastered.clone(), sr));
        }
        Ok((mastered, sr))
    }

    fn push_playback_samples(&self, mono_at_dev_rate: &[f32], epoch: u64) {
        if self.shared.interrupt_gen.load(Ordering::Relaxed) != epoch {
            return;
        }
        if let Ok(mut ring) = self.shared.ring.lock() {
            if ring.active_gen != epoch {
                ring.samples.clear();
                ring.active_gen = epoch;
            }
            ring.samples.extend(mono_at_dev_rate.iter().copied());
        }
    }

    async fn play_mono_pcm_blocking(&self, mono: &[f32], src_sr: u32, epoch: u64) {
        let cfg = self.shared.settings.lock().map(|g| g.clone()).unwrap_or_default();
        let dev_sr = self.shared.out_rate.load(Ordering::Relaxed).max(16_000) as u32;
        let mut resampled = linear_resample_mono(mono, src_sr, dev_sr);
        let vol = cfg.tts_volume.clamp(0.0, 1.5);
        for s in &mut resampled {
            *s = (*s * vol).clamp(-0.98, 0.98);
        }
        self.push_playback_samples(&resampled, epoch);
        // Wait while playback drains OR interrupt occurs
        loop {
            if self.shared.interrupt_gen.load(Ordering::Relaxed) != epoch {
                break;
            }
            let remaining = self.shared.ring.lock().map(|r| r.samples.len()).unwrap_or(0);
            if remaining == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

fn tts_worker_loop(mgr: Arc<AudioOutputManager>) {
    loop {
        let job = {
            let mut q = mgr.shared.queue.lock().unwrap();
            while q.is_empty() {
                q = mgr.shared.cv.wait(q).unwrap();
            }
            q.pop().unwrap()
        };
        if job.gen_at_submit != mgr.shared.interrupt_gen.load(Ordering::Relaxed) {
            continue;
        }
        if job.priority >= 2 && job.queued_at.elapsed() > Duration::from_secs(8) {
            continue;
        }
        if job.is_chirp {
            mgr.play_chirp(true);
            continue;
        }
        mgr.play_chirp(true);
        let res = mgr.rt_handle.block_on(async {
            if let Ok((pcm, sr)) = mgr.synthesize_cached(&job.text, job.priority).await {
                mgr.play_mono_pcm_blocking(&pcm, sr, job.gen_at_submit).await;
                true
            } else {
                false
            }
        });
        if res && job.gen_at_submit == mgr.shared.interrupt_gen.load(Ordering::Relaxed) {
            mgr.play_chirp(false);
            if job.priority >= 2 {
                std::thread::sleep(Duration::from_millis(450));
            }
        }
    }
}

fn output_device_loop(shared: Arc<AudioOutShared>) {
    let mut active_dev = String::from("__uninit__");
    let mut active_stream: Option<cpal::Stream> = None;

    loop {
        let desired = shared
            .settings
            .lock()
            .map(|g| g.output_device.clone())
            .unwrap_or_default();

        if desired != active_dev || active_stream.is_none() {
            active_stream = None;
            active_dev = desired.clone();
            if let Ok((stream, sr)) = open_output_stream(&desired, Arc::clone(&shared)) {
                shared.out_rate.store(sr as u64, Ordering::Relaxed);
                active_stream = Some(stream);
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn open_output_stream(
    id_or_name: &str,
    shared: Arc<AudioOutShared>,
) -> anyhow::Result<(cpal::Stream, u32)> {
    let host = cpal::default_host();
    let dev = resolve_output_device(&host, id_or_name)
        .ok_or_else(|| anyhow::anyhow!("No audio output device found"))?;
    if let Ok(mut nm) = shared.resolved_output_name.lock() {
        *nm = device_display_name(&dev);
    }
    let supported = dev.default_output_config()?;
    let sr = supported.sample_rate();
    let ch = supported.channels() as usize;
    let fmt = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let stream = match fmt {
        SampleFormat::F32 => build_out_typed::<f32>(&dev, config, ch, shared)?,
        SampleFormat::I16 => build_out_typed::<i16>(&dev, config, ch, shared)?,
        SampleFormat::I32 => build_out_typed::<i32>(&dev, config, ch, shared)?,
        SampleFormat::U16 => build_out_typed::<u16>(&dev, config, ch, shared)?,
        other => anyhow::bail!("Unsupported output sample format: {other:?}"),
    };
    stream.play()?;
    Ok((stream, sr))
}

fn build_out_typed<T>(
    dev: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    shared: Arc<AudioOutShared>,
) -> anyhow::Result<cpal::Stream>
where
    T: cpal::SizedSample + FromSample<f32>,
{
    let ch = channels.max(1);
    let stream = dev.build_output_stream(
        config,
        move |output: &mut [T], _: &_| {
            let cur_gen = shared.interrupt_gen.load(Ordering::Relaxed);
            if let Ok(mut ring) = shared.ring.try_lock() {
                if ring.active_gen != cur_gen {
                    ring.samples.clear();
                    ring.active_gen = cur_gen;
                }
                for frame in output.chunks_mut(ch) {
                    let s = ring.samples.pop_front().unwrap_or(0.0);
                    let val = T::from_sample(s);
                    for slot in frame.iter_mut() {
                        *slot = val;
                    }
                }
            } else {
                let zero = T::from_sample(0.0);
                output.fill(zero);
            }
        },
        |_err| {},
        None,
    )?;
    Ok(stream)
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if matches!(ch, '.' | '!' | '?') && cur.len() > 14 {
            let t = cur.trim().to_string();
            if !t.is_empty() {
                out.push(t);
            }
            cur.clear();
        }
    }
    let rem = cur.trim().to_string();
    if !rem.is_empty() {
        out.push(rem);
    }
    out
}
