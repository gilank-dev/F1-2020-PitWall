//! Embedded Axum Pit-Wall HTTP/SSE Server (20 Hz telemetry, Audio I/O, Corner Guide, Config, History, QR).

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::serve::ListenerExt;
use axum::{Json, Router};
use futures_util::stream;
use qrcode::render::svg;
use qrcode::QrCode;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use crate::ai::engineer::endpoint_test;
use crate::audio::devices::enumerate_devices;
use crate::audio::stt::transcribe_pcm_16khz;
use crate::config::{AppConfig, RouterEndpoint};
use crate::runtime::PitWallRuntime;

use super::keepalive_mp4::KEEPALIVE_MP4;

const INDEX_HTML: &str = include_str!("../../ui/index.html");
const STYLES_CSS: &str = include_str!("../../ui/styles.css");
const APP_JS: &str = include_str!("../../ui/app.js");
const APP_ICO: &[u8] = include_bytes!("../../assets/app.ico");

#[derive(Clone)]
struct WebState {
    rt: Arc<PitWallRuntime>,
    web_port: u16,
    has_desktop: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConnectInfoPayload {
    pub primary_ip: String,
    pub primary_url: String,
    pub urls: Vec<String>,
    pub udp_port: u16,
    pub web_port: u16,
}

pub fn discover_connect_urls(web_port: u16, udp_port: u16) -> ConnectInfoPayload {
    let mut lan_ips: Vec<Ipv4Addr> = Vec::new();
    let mut tailscale_ips: Vec<Ipv4Addr> = Vec::new();

    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (_name, ip) in ifaces {
            if let IpAddr::V4(v4) = ip {
                if v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() {
                    continue;
                }
                let oct = v4.octets();
                // Tailscale CGNAT range 100.64.0.0/10
                if oct[0] == 100 && (64..=127).contains(&oct[1]) {
                    if !tailscale_ips.contains(&v4) {
                        tailscale_ips.push(v4);
                    }
                } else if !lan_ips.contains(&v4) {
                    lan_ips.push(v4);
                }
            }
        }
    }

    if let Ok(IpAddr::V4(primary)) = local_ip_address::local_ip() {
        if !primary.is_loopback() && !lan_ips.contains(&primary) && !tailscale_ips.contains(&primary) {
            lan_ips.insert(0, primary);
        }
    }

    // Prefer private Wi-Fi/Ethernet 192.168.x.x / 10.x.x.x first
    lan_ips.sort_by_key(|ip| {
        let o = ip.octets();
        if o[0] == 192 && o[1] == 168 {
            0
        } else if o[0] == 10 {
            1
        } else {
            2
        }
    });

    let primary_ip = lan_ips
        .first()
        .or_else(|| tailscale_ips.first())
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "127.0.0.1".into());
    let primary_url = format!("http://{primary_ip}:{web_port}/");

    let mut urls = Vec::new();
    for ip in lan_ips.into_iter().chain(tailscale_ips.into_iter()) {
        urls.push(format!("http://{ip}:{web_port}/"));
    }
    urls.push(format!("http://127.0.0.1:{web_port}/"));

    ConnectInfoPayload {
        primary_ip,
        primary_url,
        urls,
        udp_port,
        web_port,
    }
}

pub fn build_router(rt: Arc<PitWallRuntime>, web_port: u16, has_desktop: bool) -> Router {
    let st = WebState {
        rt,
        web_port,
        has_desktop,
    };
    Router::new()
        .route("/", get(serve_index))
        .route("/favicon.ico", get(serve_favicon))
        .route("/styles.css", get(serve_css))
        .route("/app.js", get(serve_js))
        .route("/events", get(sse_events))
        .route("/ws", get(ws_events))
        .route("/state", get(get_state))
        .route("/connect-info", get(get_connect_info))
        .route("/qr.svg", get(get_qr_svg))
        .route("/keepalive.mp4", get(get_keepalive_mp4))
        .route("/ask", post(post_ask))
        .route("/ptt", post(post_ptt))
        .route("/audio/ask-pcm", post(post_audio_ask_pcm))
        .route("/audio/devices", get(get_audio_devices))
        .route("/audio/vu", get(get_audio_vu))
        .route("/audio/test-mic", post(post_test_mic))
        .route("/audio/test-beep", post(post_test_beep))
        .route("/audio/test-voice", post(post_test_voice))
        .route("/config", get(get_config).post(post_config))
        .route("/api/test", post(post_api_test))
        .route("/corners", get(get_corners))
        .route("/corners/toggle", post(post_corner_toggle))
        .route("/corners/reset", post(post_corners_reset))
        .route("/history", get(get_history))
        .route("/history/export", get(get_history_export))
        .route("/history/clear", post(post_history_clear))
        .route("/update-check", get(get_update_check))
        .route("/app/hide-tray", post(post_hide_tray))
        .route("/app/fullscreen", post(post_fullscreen))
        .with_state(st)
}

pub async fn start_http_server(
    rt: Arc<PitWallRuntime>,
    host: String,
    port: u16,
    has_desktop: bool,
) -> anyhow::Result<SocketAddr> {
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], port)));
    let raw_listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = raw_listener.local_addr()?;
    let listener = raw_listener.tap_io(|tcp_stream| {
        let _ = tcp_stream.set_nodelay(true);
    });
    let router = build_router(rt, bound.port(), has_desktop);
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    Ok(bound)
}

fn build_live_payload(st: &WebState, is_loopback: bool) -> serde_json::Value {
    let snap = st.rt.snapshot();
    let radio_log = st.rt.recent_radio(36);
    let mic = st.rt.audio_in.status();
    let cfg = st.rt.config.read().map(|g| g.clone()).unwrap_or_default();
    let engineer = st.rt.ai.active_label();
    let output_device_name = st.rt.audio_out.current_output_device_name();

    serde_json::json!({
        "telemetry": snap,
        "radio_log": radio_log,
        "mic": mic,
        "engineer": engineer,
        "output_device_name": output_device_name,
        "features": cfg.features,
        "audio_summary": {
            "capture_mode": cfg.audio.capture_mode,
            "vad_threshold_db": cfg.audio.vad_threshold_db,
            "preamp_gain_db": cfg.audio.preamp_gain_db,
            "tts_volume": cfg.audio.tts_volume,
            "alert_volume": cfg.audio.alert_volume,
            "radio_fx": cfg.audio.radio_fx,
        },
        "is_loopback": is_loopback,
        "has_desktop": st.has_desktop,
        "is_fullscreen": st.rt.is_fullscreen(),
        "web_port": st.web_port,
    })
}

async fn serve_index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn serve_favicon() -> Response {
    (
        [(header::CONTENT_TYPE, "image/x-icon")],
        APP_ICO,
    )
        .into_response()
}

async fn serve_css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        STYLES_CSS,
    )
        .into_response()
}

async fn serve_js() -> Response {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        APP_JS,
    )
        .into_response()
}

async fn get_state(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Json<serde_json::Value> {
    Json(build_live_payload(&st, addr.ip().is_loopback()))
}

#[derive(Default, Clone, Copy)]
struct StreamRevs {
    initialized: bool,
    outline_ver: u64,
    corners_ver: u64,
    leaderboard_ver: u64,
    class_ver: u64,
    prog_ver: u64,
    radio_ver: u64,
    cfg_ver: u64,
}

fn build_stream_payload(st: &WebState, is_loopback: bool, revs: &mut StreamRevs) -> String {
    let (snap, omitted, outline_v, corners_v, lb_v, class_v, prog_v) = {
        let Ok(eng) = st.rt.telemetry.lock() else {
            return build_live_payload(st, is_loopback).to_string();
        };
        let need_outline = !revs.initialized || eng.outline_ver != revs.outline_ver;
        let need_corners = !revs.initialized || eng.corners_ver != revs.corners_ver;
        let need_lb = !revs.initialized || eng.leaderboard_ver != revs.leaderboard_ver;
        let need_class = !revs.initialized || eng.class_ver != revs.class_ver;
        let need_prog = !revs.initialized || eng.programme_ver != revs.prog_ver;
        let mut omitted: Vec<&'static str> = Vec::with_capacity(6);
        if !need_lb {
            omitted.push("leaderboard");
        }
        if !need_outline {
            omitted.push("track_outline");
        }
        if !need_corners {
            omitted.push("corners");
        }
        if !need_class {
            omitted.push("final_classification");
            omitted.push("lobby_players");
        }
        if !need_prog {
            omitted.push("programme_laps");
        }
        let s = eng
            .state
            .clone_for_stream(need_lb, need_outline, need_corners, need_class, need_prog);
        (
            s,
            omitted,
            eng.outline_ver,
            eng.corners_ver,
            eng.leaderboard_ver,
            eng.class_ver,
            eng.programme_ver,
        )
    };

    let radio_v = st.rt.history.radio_rev();
    let need_radio = !revs.initialized || radio_v != revs.radio_ver;
    let cfg_v = st.rt.cfg_rev.load(Ordering::Acquire);
    let need_cfg = !revs.initialized || cfg_v != revs.cfg_ver;

    let mic = st.rt.audio_in.status();
    let engineer = st.rt.ai.active_label();
    let output_device_name = st.rt.audio_out.current_output_device_name();

    let mut map = serde_json::Map::new();
    map.insert("partial".into(), serde_json::json!(revs.initialized));
    if !omitted.is_empty() {
        map.insert("omitted".into(), serde_json::json!(omitted));
    }
    map.insert("telemetry".into(), serde_json::json!(snap));
    map.insert("mic".into(), serde_json::json!(mic));
    map.insert("engineer".into(), serde_json::json!(engineer));
    map.insert("output_device_name".into(), serde_json::json!(output_device_name));
    map.insert("is_loopback".into(), serde_json::json!(is_loopback));
    map.insert("has_desktop".into(), serde_json::json!(st.has_desktop));
    map.insert("is_fullscreen".into(), serde_json::json!(st.rt.is_fullscreen()));
    map.insert("web_port".into(), serde_json::json!(st.web_port));
    map.insert(
        "revs".into(),
        serde_json::json!({
            "lb": lb_v,
            "outline": outline_v,
            "corners": corners_v,
            "radio": radio_v,
        }),
    );

    if need_radio {
        let radio_log = st.rt.recent_radio(36);
        map.insert("radio_log".into(), serde_json::json!(radio_log));
    }
    if need_cfg {
        let cfg = st.rt.config.read().map(|g| g.clone()).unwrap_or_default();
        map.insert("features".into(), serde_json::json!(cfg.features));
        map.insert("config".into(), serde_json::json!({ "udp_port": cfg.udp_port, "web_port": cfg.web_port }));
        map.insert(
            "audio_summary".into(),
            serde_json::json!({
                "capture_mode": cfg.audio.capture_mode,
                "vad_threshold_db": cfg.audio.vad_threshold_db,
                "preamp_gain_db": cfg.audio.preamp_gain_db,
                "tts_volume": cfg.audio.tts_volume,
                "alert_volume": cfg.audio.alert_volume,
                "radio_fx": cfg.audio.radio_fx,
            }),
        );
    }

    revs.initialized = true;
    revs.outline_ver = outline_v;
    revs.corners_ver = corners_v;
    revs.leaderboard_ver = lb_v;
    revs.class_ver = class_v;
    revs.prog_ver = prog_v;
    revs.radio_ver = radio_v;
    revs.cfg_ver = cfg_v;

    serde_json::Value::Object(map).to_string()
}

async fn ws_events(
    ws: WebSocketUpgrade,
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Response {
    let is_loop = addr.ip().is_loopback();
    ws.on_upgrade(move |socket| handle_ws_socket(socket, st, is_loop))
}

async fn handle_ws_socket(mut socket: WebSocket, st: WebState, is_loop: bool) {
    let mut rx = st.rt.subscribe_telemetry();
    rx.borrow_and_update();
    let mut revs = StreamRevs::default();

    let first = build_stream_payload(&st, is_loop, &mut revs);
    if socket.send(Message::Text(first.into())).await.is_err() {
        return;
    }

    loop {
        tokio::select! {
            changed = rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let payload = build_stream_payload(&st, is_loop, &mut revs);
                if socket.send(Message::Text(payload.into())).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(Message::Ping(p))) => {
                        if socket.send(Message::Pong(p)).await.is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

async fn sse_events(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let is_loop = addr.ip().is_loopback();
    let mut rx = st.rt.subscribe_telemetry();
    rx.borrow_and_update();
    let s = stream::unfold((st, rx, StreamRevs::default()), move |(state, mut rx, mut revs)| async move {
        if revs.initialized && rx.changed().await.is_err() {
            return None;
        }
        let payload = build_stream_payload(&state, is_loop, &mut revs);
        Some((Ok(Event::default().data(payload)), (state, rx, revs)))
    });
    Sse::new(s).keep_alive(KeepAlive::new().interval(Duration::from_secs(10)))
}

async fn get_connect_info(State(st): State<WebState>) -> Json<ConnectInfoPayload> {
    let udp_port = st.rt.config.read().map(|c| c.udp_port).unwrap_or(20777);
    Json(discover_connect_urls(st.web_port, udp_port))
}

#[derive(Deserialize)]
struct QrQuery {
    url: Option<String>,
}

async fn get_qr_svg(
    State(st): State<WebState>,
    Query(q): Query<QrQuery>,
) -> Response {
    let target = q.url.unwrap_or_else(|| discover_connect_urls(st.web_port, 20777).primary_url);
    match QrCode::new(target.as_bytes()) {
        Ok(code) => {
            let img = code
                .render::<svg::Color>()
                .min_dimensions(220, 220)
                .dark_color(svg::Color("#0b0f17"))
                .light_color(svg::Color("#f8fafc"))
                .build();
            ([(header::CONTENT_TYPE, "image/svg+xml")], img).into_response()
        }
        Err(_) => (StatusCode::BAD_REQUEST, "Failed to generate QR").into_response(),
    }
}

async fn get_keepalive_mp4(headers: HeaderMap) -> Response {
    let total = KEEPALIVE_MP4.len();
    if let Some(rng) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some(spec) = rng.strip_prefix("bytes=") {
            let mut parts = spec.split('-');
            let start = parts
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0)
                .min(total.saturating_sub(1));
            let end = parts
                .next()
                .and_then(|s| if s.is_empty() { None } else { s.parse::<usize>().ok() })
                .unwrap_or(total.saturating_sub(1))
                .min(total.saturating_sub(1))
                .max(start);
            let slice = &KEEPALIVE_MP4[start..=end];
            return (
                StatusCode::PARTIAL_CONTENT,
                [
                    (header::CONTENT_TYPE, "video/mp4".to_string()),
                    (header::ACCEPT_RANGES, "bytes".to_string()),
                    (
                        header::CONTENT_RANGE,
                        format!("bytes {start}-{end}/{total}"),
                    ),
                ],
                slice.to_vec(),
            )
                .into_response();
        }
    }
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "video/mp4"),
            (header::ACCEPT_RANGES, "bytes"),
        ],
        KEEPALIVE_MP4.to_vec(),
    )
        .into_response()
}

#[derive(Deserialize)]
struct AskReq {
    question: String,
    #[serde(default = "default_true")]
    speak: bool,
}
fn default_true() -> bool {
    true
}

async fn post_ask(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<AskReq>,
) -> Response {
    let allow_remote = st
        .rt
        .config
        .read()
        .map(|c| c.features.allow_remote_mic_chat)
        .unwrap_or(true);
    if !addr.ip().is_loopback() && !allow_remote {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "Remote browser is in View-Only Spectator mode."})),
        )
            .into_response();
    }
    let reply = st
        .rt
        .ask_engineer_text(&body.question, None, body.speak)
        .await;
    Json(serde_json::json!({"ok": true, "reply": reply})).into_response()
}

#[derive(Deserialize)]
struct PttReq {
    down: bool,
}

async fn post_ptt(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<PttReq>,
) -> Response {
    let allow_remote = st
        .rt
        .config
        .read()
        .map(|c| c.features.allow_remote_mic_chat)
        .unwrap_or(true);
    if !addr.ip().is_loopback() && !allow_remote {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "Remote browser is View-Only."})),
        )
            .into_response();
    }
    st.rt.audio_in.set_remote_ptt(body.down);
    Json(serde_json::json!({"ok": true, "down": body.down})).into_response()
}

async fn post_audio_ask_pcm(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let allow_remote = st
        .rt
        .config
        .read()
        .map(|c| c.features.allow_remote_mic_chat)
        .unwrap_or(true);
    if !addr.ip().is_loopback() && !allow_remote {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "Remote browser is View-Only."})),
        )
            .into_response();
    }
    if body.len() < 4000 {
        return Json(serde_json::json!({"ok": false, "error": "Recording too short."})).into_response();
    }
    let samples: Vec<f32> = body
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect();
    let audio_cfg = st.rt.config.read().map(|g| g.audio.clone()).unwrap_or_default();
    st.rt.audio_out.play_chirp(false);
    let stt = transcribe_pcm_16khz(&st.rt.http_client, &samples, &audio_cfg).await;
    if !stt.ok || stt.text.trim().is_empty() {
        st.rt.history.log_diag(
            "WARN",
            "BROWSER_STT",
            &format!("{} (peak {:.1} dBFS)", stt.error, stt.peak_db),
        );
        return Json(serde_json::json!({
            "ok": false,
            "error": stt.error,
            "peak_db": stt.peak_db,
        }))
        .into_response();
    }
    let reply = st
        .rt
        .ask_engineer_text(&stt.text, Some(stt.raw_text), true)
        .await;
    Json(serde_json::json!({"ok": true, "transcript": stt.text, "reply": reply})).into_response()
}

async fn get_audio_devices() -> Json<serde_json::Value> {
    Json(serde_json::json!(enumerate_devices()))
}

async fn get_audio_vu(State(st): State<WebState>) -> Json<serde_json::Value> {
    Json(serde_json::json!(st.rt.audio_in.status()))
}

async fn post_test_mic(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Response {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "Mic test must be triggered from the host PC."})),
        )
            .into_response();
    }
    let res = st.rt.audio_in.run_3s_mic_test(&st.rt.http_client).await;
    if !res.ok {
        st.rt.history.log_diag("WARN", "MIC_TEST", &res.error);
    } else {
        st.rt.history.log_diag(
            "INFO",
            "MIC_TEST",
            &format!("{} -> \"{}\" ({:.1} dBFS)", res.engine, res.transcript, res.peak_db),
        );
    }
    Json(serde_json::json!(res)).into_response()
}

async fn post_test_beep(State(st): State<WebState>) -> Json<serde_json::Value> {
    st.rt.audio_out.play_test_beep();
    Json(serde_json::json!({"ok": true}))
}

async fn post_test_voice(State(st): State<WebState>) -> Json<serde_json::Value> {
    st.rt.audio_out.speak_test_voice();
    Json(serde_json::json!({"ok": true}))
}

async fn get_config(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Json<AppConfig> {
    let mut cfg = st.rt.config.read().map(|g| g.clone()).unwrap_or_default();
    if !addr.ip().is_loopback() {
        if !cfg.audio.whisper_api_key.is_empty() {
            cfg.audio.whisper_api_key = "********".into();
        }
        for r in &mut cfg.routers {
            if !r.api_key.is_empty() {
                r.api_key = "********".into();
            }
        }
    }
    Json(cfg)
}

async fn post_config(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(mut incoming): Json<AppConfig>,
) -> Response {
    let current = st.rt.config.read().map(|g| g.clone()).unwrap_or_default();
    if !addr.ip().is_loopback() {
        if !current.features.allow_remote_mic_chat {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"ok": false, "error": "Remote settings locked in View-Only mode."})),
            )
                .into_response();
        }
        // Preserve sensitive keys & router URLs when updated from non-loopback LAN devices
        incoming.audio.whisper_api_key = current.audio.whisper_api_key;
        incoming.routers = current.routers;
    } else {
        // Keep masked keys intact if user didn't modify them
        if incoming.audio.whisper_api_key == "********" {
            incoming.audio.whisper_api_key = current.audio.whisper_api_key;
        }
        for r in &mut incoming.routers {
            if r.api_key == "********" {
                if let Some(prev) = current.routers.iter().find(|p| p.id == r.id) {
                    r.api_key = prev.api_key.clone();
                }
            }
        }
    }

    match st.rt.update_config(incoming) {
        Ok(()) => Json(serde_json::json!({"ok": true})).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn post_api_test(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(ep): Json<RouterEndpoint>,
) -> Response {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"ok": false, "error": "API endpoint tests run from host PC only."})),
        )
            .into_response();
    }
    let res = endpoint_test(&ep).await;
    Json(serde_json::json!(res)).into_response()
}

async fn get_corners(State(st): State<WebState>) -> Json<serde_json::Value> {
    let corners = st
        .rt
        .telemetry
        .lock()
        .map(|g| g.corners.corners.clone())
        .unwrap_or_default();
    Json(serde_json::json!({"corners": corners}))
}

#[derive(Deserialize)]
struct CornerToggleReq {
    id: u8,
    enabled: bool,
}

async fn post_corner_toggle(
    State(st): State<WebState>,
    Json(body): Json<CornerToggleReq>,
) -> Json<serde_json::Value> {
    let ok = st
        .rt
        .telemetry
        .lock()
        .map(|mut g| {
            let changed = g.corners.set_corner_voice(body.id, body.enabled);
            g.state.corners = g.corners.corners.clone();
            if changed {
                g.corners_ver = g.corners_ver.wrapping_add(1);
            }
            changed
        })
        .unwrap_or(false);
    if ok {
        st.rt.bump_notify();
    }
    Json(serde_json::json!({"ok": ok}))
}

async fn post_corners_reset(State(st): State<WebState>) -> Json<serde_json::Value> {
    if let Ok(mut g) = st.rt.telemetry.lock() {
        g.corners.clear_cache();
        g.state.corners.clear();
        g.state.next_corner = None;
        g.corners_ver = g.corners_ver.wrapping_add(1);
    }
    st.rt.bump_notify();
    Json(serde_json::json!({"ok": true}))
}

async fn get_history(State(st): State<WebState>) -> Json<serde_json::Value> {
    Json(st.rt.history.all_history_snapshot())
}

#[derive(Deserialize)]
struct HistoryExportQuery {
    kind: Option<String>,
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

async fn get_history_export(
    State(st): State<WebState>,
    axum::extract::Query(q): axum::extract::Query<HistoryExportQuery>,
) -> Response {
    let kind = q.kind.unwrap_or_else(|| "laps".into()).to_ascii_lowercase();
    let snap = st.rt.history.all_history_snapshot();
    let (key, filename) = match kind.as_str() {
        "radio" => ("radio", "f1-pitwall-radio.csv"),
        "diag" => ("diag", "f1-pitwall-diagnostics.csv"),
        _ => ("laps", "f1-pitwall-laps.csv"),
    };
    let arr = snap.get(key).and_then(|v| v.as_array());
    let mut out = String::new();
    if let Some(items) = arr {
        let mut cols: Vec<String> = Vec::new();
        for item in items {
            if let Some(obj) = item.as_object() {
                for k in obj.keys() {
                    if !cols.contains(k) {
                        cols.push(k.clone());
                    }
                }
            }
        }
        if !cols.is_empty() {
            out.push_str(&cols.iter().map(|c| csv_escape(c)).collect::<Vec<_>>().join(","));
            out.push('\n');
            for item in items {
                let row = cols
                    .iter()
                    .map(|k| {
                        let val = item.get(k).map(|v| match v {
                            serde_json::Value::String(s) => s.clone(),
                            serde_json::Value::Null => String::new(),
                            other => other.to_string(),
                        }).unwrap_or_default();
                        csv_escape(&val)
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                out.push_str(&row);
                out.push('\n');
            }
        }
    }
    if out.is_empty() {
        out.push_str("empty\n");
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/csv; charset=utf-8")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .body(axum::body::Body::from(out))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn parse_semver(tag: &str) -> Option<(u32, u32, u32)> {
    let clean = tag.trim().trim_start_matches('v').trim_start_matches('V');
    let mut parts = clean.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch_raw = parts.next().unwrap_or("0").split('-').next().unwrap_or("0");
    let patch = patch_raw.parse().ok()?;
    Some((major, minor, patch))
}

async fn get_update_check() -> Json<serde_json::Value> {
    let current = env!("CARGO_PKG_VERSION");
    let url = "https://api.github.com/repos/gilank-dev/F1-2020-PitWall/releases/latest";
    let fallback_page = "https://github.com/gilank-dev/F1-2020-PitWall/releases";
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .user_agent(format!("F1-2020-PitWall/{current}"))
        .build();
    let Ok(client) = client else {
        return Json(serde_json::json!({
            "ok": false,
            "current": current,
            "latest": current,
            "update_available": false,
            "url": fallback_page
        }));
    };
    match client.get(url).send().await {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(json) = resp.json::<serde_json::Value>().await {
                let tag = json.get("tag_name").and_then(|v| v.as_str()).unwrap_or(current);
                let html_url = json.get("html_url").and_then(|v| v.as_str()).unwrap_or(fallback_page);
                let cur_v = parse_semver(current).unwrap_or((0, 0, 0));
                let lat_v = parse_semver(tag).unwrap_or(cur_v);
                return Json(serde_json::json!({
                    "ok": true,
                    "current": current,
                    "latest": tag.trim_start_matches('v').trim_start_matches('V'),
                    "update_available": lat_v > cur_v,
                    "url": html_url
                }));
            }
        }
        _ => {}
    }
    Json(serde_json::json!({
        "ok": false,
        "current": current,
        "latest": current,
        "update_available": false,
        "url": fallback_page
    }))
}

async fn post_history_clear(State(st): State<WebState>) -> Json<serde_json::Value> {
    st.rt.history.clear_all();
    st.rt.bump_notify();
    Json(serde_json::json!({"ok": true}))
}

async fn post_hide_tray(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Response {
    if !addr.ip().is_loopback() {
        return (StatusCode::FORBIDDEN, "Local only").into_response();
    }
    let hidden = st.rt.trigger_hide_to_tray();
    Json(serde_json::json!({"ok": hidden})).into_response()
}

#[derive(Deserialize, Default)]
struct FullscreenReq {
    fullscreen: Option<bool>,
}

async fn post_fullscreen(
    State(st): State<WebState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    body: Option<Json<FullscreenReq>>,
) -> Response {
    if !addr.ip().is_loopback() {
        return (StatusCode::FORBIDDEN, "Local only").into_response();
    }
    if !st.has_desktop {
        return Json(serde_json::json!({"ok": false, "desktop": false})).into_response();
    }
    let target = body.and_then(|b| b.0.fullscreen);
    let next = target.unwrap_or(!st.rt.is_fullscreen());
    let triggered = st.rt.trigger_fullscreen(Some(next));
    Json(serde_json::json!({"ok": triggered, "fullscreen": next})).into_response()
}
