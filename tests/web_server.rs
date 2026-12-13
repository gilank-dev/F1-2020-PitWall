use f1_2020_pitwall::runtime::PitWallRuntime;
use f1_2020_pitwall::web::server::{build_router, discover_connect_urls};
use futures_util::StreamExt;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

#[tokio::test]
async fn web_server_serves_hud_keepalive_qr_sse_and_api() {
    let rt = PitWallRuntime::start(tokio::runtime::Handle::current());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().unwrap();
    let port = addr.port();
    let router = build_router(rt.clone(), port, true);

    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();

    // 1. HTML, CSS, JS embedded cleanly
    let html = client.get(format!("{base}/")).send().await.unwrap().text().await.unwrap();
    assert!(html.contains("id=\"home-screen\""));
    assert!(html.contains("data-layout=\"home\""));
    assert!(html.contains("id=\"hp-prac-aero\""));
    assert!(html.contains("id=\"cs-aero-banner\""));
    assert!(html.contains("id=\"rpm-arc\""));
    assert!(html.contains("id=\"f1-car-svg\""));
    assert!(html.contains("id=\"radar\""));
    assert!(html.contains("id=\"tower-body\""));
    assert!(html.contains("id=\"cmd-drawer\""));
    assert!(!html.contains('\u{2014}') && !html.contains('\u{2013}'), "Em/En dash forbidden in UI HTML");

    let css = client.get(format!("{base}/styles.css")).send().await.unwrap();
    assert_eq!(css.status(), 200);
    let css_txt = css.text().await.unwrap();
    assert!(!css_txt.contains('\u{2014}') && !css_txt.contains('\u{2013}'), "Em/En dash forbidden in UI CSS");
    let js = client.get(format!("{base}/app.js")).send().await.unwrap();
    assert_eq!(js.status(), 200);
    let js_txt = js.text().await.unwrap();
    assert!(!js_txt.contains('\u{2014}') && !js_txt.contains('\u{2013}'), "Em/En dash forbidden in UI JS");

    let fav = client.get(format!("{base}/favicon.ico")).send().await.unwrap();
    assert_eq!(fav.status(), 200);
    assert!(fav.bytes().await.unwrap().len() > 1000);

    // 2. Keepalive MP4 200 + 206 Range
    let mp4_full = client.get(format!("{base}/keepalive.mp4")).send().await.unwrap();
    assert_eq!(mp4_full.status(), 200);
    assert_eq!(mp4_full.headers().get("content-type").unwrap(), "video/mp4");
    let bytes_full = mp4_full.bytes().await.unwrap();
    assert!(bytes_full.len() > 1000);

    let mp4_rng = client
        .get(format!("{base}/keepalive.mp4"))
        .header("Range", "bytes=0-511")
        .send()
        .await
        .unwrap();
    assert_eq!(mp4_rng.status(), 206);
    assert_eq!(mp4_rng.bytes().await.unwrap().len(), 512);

    // 3. Connect-Info & QR SVG
    let info = discover_connect_urls(port, 20777);
    assert!(!info.primary_url.is_empty());
    let qr = client
        .get(format!("{base}/qr.svg?url={}", urlencoding::encode(&info.primary_url)))
        .send()
        .await
        .unwrap();
    assert_eq!(qr.status(), 200);
    assert!(qr.text().await.unwrap().contains("<svg"));

    // 4. Audio devices & instant Ask endpoint
    let devs: serde_json::Value = client
        .get(format!("{base}/audio/devices"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(devs["inputs"].is_array() && devs["outputs"].is_array());

    let ask_res: serde_json::Value = client
        .post(format!("{base}/ask"))
        .json(&serde_json::json!({"question": "radio check", "speak": false}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ask_res["ok"], true);
    assert!(ask_res["reply"]["text"].as_str().unwrap().contains("Radio check, five by five"));

    // 5. Event-driven SSE stream emits >= 4 frames immediately on state bumps
    let sse_resp = client.get(format!("{base}/events")).send().await.unwrap();
    assert_eq!(sse_resp.status(), 200);
    let mut stream = sse_resp.bytes_stream();
    let rt_bump = rt.clone();
    tokio::spawn(async move {
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            rt_bump.bump_notify();
        }
    });
    let mut buf = String::new();
    let mut frames = 0usize;
    let mut saw_partial = false;
    let t0 = Instant::now();
    while frames < 4 && t0.elapsed() < Duration::from_secs(2) {
        if let Some(Ok(chunk)) = stream.next().await {
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(pos) = buf.find("\n\n") {
                let block = buf[..pos].to_string();
                buf.drain(..pos + 2);
                if let Some(data_line) = block.lines().find(|l| l.starts_with("data:")) {
                    let json_str = data_line.trim_start_matches("data:").trim();
                    let v: serde_json::Value = serde_json::from_str(json_str).unwrap();
                    assert!(v["telemetry"].is_object());
                    if v["partial"] == true {
                        saw_partial = true;
                    }
                    frames += 1;
                }
            }
        }
    }
    assert!(frames >= 4, "Expected >=4 SSE frames in 2s, got {frames}");
    assert!(saw_partial, "Expected subsequent SSE delta frames to set partial=true");

    // 6. Zero-delay WebSocket /ws endpoint upgrades cleanly and pushes instant JSON frames
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut ws_stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        ws_stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp_buf = vec![0u8; 4096];
        let mut total_read = 0usize;
        let header_end = loop {
            let n = ws_stream.read(&mut resp_buf[total_read..]).await.unwrap();
            assert!(n > 0, "WebSocket handshake closed unexpectedly");
            total_read += n;
            if let Some(idx) = resp_buf[..total_read].windows(4).position(|w| w == b"\r\n\r\n") {
                break idx + 4;
            }
        };
        let hdr = String::from_utf8_lossy(&resp_buf[..header_end]);
        assert!(hdr.starts_with("HTTP/1.1 101"), "Expected 101 Switching Protocols, got: {hdr}");

        // Parse first text frame pushed immediately upon upgrade
        let mut ws_data = resp_buf[header_end..total_read].to_vec();
        while ws_data.len() < 4 {
            let mut more = [0u8; 4096];
            let n = ws_stream.read(&mut more).await.unwrap();
            assert!(n > 0);
            ws_data.extend_from_slice(&more[..n]);
        }
        assert_eq!(ws_data[0] & 0x0f, 0x01, "Expected WebSocket text frame");
        let len7 = (ws_data[1] & 0x7f) as usize;
        let (hdr_len, payload_len) = if len7 == 126 {
            (4usize, u16::from_be_bytes([ws_data[2], ws_data[3]]) as usize)
        } else if len7 == 127 {
            while ws_data.len() < 10 {
                let mut more = [0u8; 4096];
                let n = ws_stream.read(&mut more).await.unwrap();
                ws_data.extend_from_slice(&more[..n]);
            }
            (10usize, u64::from_be_bytes(ws_data[2..10].try_into().unwrap()) as usize)
        } else {
            (2usize, len7)
        };
        while ws_data.len() < hdr_len + payload_len {
            let mut more = [0u8; 4096];
            let n = ws_stream.read(&mut more).await.unwrap();
            assert!(n > 0);
            ws_data.extend_from_slice(&more[..n]);
        }
        let first_json: serde_json::Value = serde_json::from_slice(&ws_data[hdr_len..hdr_len + payload_len]).unwrap();
        assert_eq!(first_json["partial"], false);
        assert!(first_json["telemetry"].is_object());
    }

    // 7. POST /audio/ask-pcm rejects too-short audio gracefully without stalling
    let pcm_res: serde_json::Value = client
        .post(format!("{base}/audio/ask-pcm"))
        .body(vec![0u8; 100])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pcm_res["ok"], false);

    // 8. Always-on HUD elements + POST /app/fullscreen
    assert!(html.contains("id=\"env-strip\""));
    assert!(html.contains("id=\"drv-modal\""));
    assert!(html.contains("id=\"car-parts-grid\""));
    assert!(html.contains("id=\"tw-tabs\""));

    let fs_res: serde_json::Value = client
        .post(format!("{base}/app/fullscreen"))
        .json(&serde_json::json!({"fullscreen": true}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(fs_res.get("ok").is_some());
}
