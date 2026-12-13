//! Bilingual F1 Pit-Wall Brain (<1ms instant factual engine + configurable SSE LLM streaming).

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::config::RouterEndpoint;
use crate::telemetry::engine::fmt_sector_ms;
use crate::telemetry::{DriverStanding, RaceSnapshot};

const SYSTEM_PROMPT_EN: &str = r#"You are an elite British Formula 1 Race Engineer (sharp, calm, authoritative like Bono and GP) talking over pit-wall team radio.
Absolute Rules:
1. Language Rule: The driver may ask questions in Indonesian OR English (or mixed racing slang). Understand both fluently, but you MUST ALWAYS answer 100% in natural spoken British Formula 1 English!
2. Start directly with the core tactical call in natural spoken prose (2-4 concise sentences, NO markdown, NO bullets, NO emojis) because the opener already states headline stats.
3. Use authentic British F1 terminology ("Box, box.", "Stay out.", "Tyres", "Lift and coast", "SC/VSC delta", "Clean air", "Undercut").
4. STRICT ZERO HALLUCINATION: Use ONLY real numbers from LIVE TELEMETRY DATA below. Never invent or guess unavailable values; state honestly if telemetry has not received them yet."#;

#[derive(Debug, Clone, Serialize)]
pub struct EngineerReply {
    pub text: String,
    pub source: String,
    pub latency_s: f32,
    pub first_chunk_s: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EndpointTestResult {
    pub id: String,
    pub ok: bool,
    pub status: u16,
    pub ttft_ms: u64,
    pub total_ms: u64,
    pub sample: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatMsg {
    role: String,
    content: String,
}

pub struct AIEngineer {
    client: reqwest::Client,
    history: Mutex<VecDeque<ChatMsg>>,
    last_active: Mutex<String>,
    failed_until: Mutex<HashMap<String, Instant>>,
}

impl Default for AIEngineer {
    fn default() -> Self {
        Self::new()
    }
}

impl AIEngineer {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(900))
            .tcp_nodelay(true)
            .pool_idle_timeout(Duration::from_secs(120))
            .tcp_keepalive(Duration::from_secs(30))
            .pool_max_idle_per_host(6)
            .build()
            .unwrap_or_default();
        Self {
            client,
            history: Mutex::new(VecDeque::with_capacity(8)),
            last_active: Mutex::new("Instant Pit-Wall".into()),
            failed_until: Mutex::new(HashMap::new()),
        }
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.client
    }

    pub fn active_label(&self) -> String {
        self.last_active.lock().map(|g| g.clone()).unwrap_or_else(|_| "Instant Pit-Wall".into())
    }

    pub async fn ask<F>(
        &self,
        question: &str,
        snapshot: &RaceSnapshot,
        routers: &[RouterEndpoint],
        mut on_clause: F,
    ) -> EngineerReply
    where
        F: FnMut(&str),
    {
        let t0 = Instant::now();
        let q = question.trim();
        if q.is_empty() {
            let msg = "Say again, radio was blank.";
            on_clause(msg);
            return EngineerReply {
                text: msg.into(),
                source: "Instant Pit-Wall".into(),
                latency_s: 0.0,
                first_chunk_s: 0.0,
            };
        }

        // Tier 1: Sub-millisecond zero-hallucination engine (handles both offline guard & direct telemetry)
        if let Some(instant) = instant_tactical_answer(q, snapshot) {
            let dt = t0.elapsed().as_secs_f32();
            for c in split_clauses(&instant) {
                on_clause(&c);
            }
            self.push_hist(q, &instant);
            return EngineerReply {
                text: instant,
                source: "Instant Pit-Wall".into(),
                latency_s: (dt * 1000.0).round() / 1000.0,
                first_chunk_s: (dt * 1000.0).round() / 1000.0,
            };
        }

        // Tier 2: Live opener + streaming OpenAI-compatible router endpoints
        let opener = build_live_opener(q, snapshot);
        let mut first_s = None;
        if !opener.is_empty() {
            first_s = Some(t0.elapsed().as_secs_f32());
            on_clause(&opener);
        }

        let ctx = snapshot.to_engineer_context();
        let hist: Vec<ChatMsg> = self.history.lock().map(|h| h.iter().cloned().collect()).unwrap_or_default();
        let mut messages = vec![ChatMsg {
            role: "system".into(),
            content: format!("{SYSTEM_PROMPT_EN}\n\nLIVE TELEMETRY DATA:\n{ctx}"),
        }];
        messages.extend(hist);
        messages.push(ChatMsg {
            role: "user".into(),
            content: q.to_string(),
        });

        let enabled_eps: Vec<&RouterEndpoint> = routers
            .iter()
            .filter(|r| r.enabled && !r.base_url.trim().is_empty())
            .collect();
        let now_inst = Instant::now();
        let healthy_eps: Vec<&RouterEndpoint> = enabled_eps
            .iter()
            .copied()
            .filter(|ep| {
                self.failed_until
                    .lock()
                    .ok()
                    .and_then(|g| g.get(&ep.id).copied())
                    .is_none_or(|until| now_inst >= until)
            })
            .collect();
        let candidates = if healthy_eps.is_empty() {
            enabled_eps
        } else {
            healthy_eps
        };

        for ep in candidates {
            match self.stream_endpoint(ep, &messages, t0, &mut on_clause).await {
                Ok((ai_text, ai_first)) => {
                    if let Ok(mut g) = self.failed_until.lock() {
                        g.remove(&ep.id);
                    }
                    let full = if opener.is_empty() { ai_text } else { format!("{opener} {ai_text}") };
                    let total_s = (t0.elapsed().as_secs_f32() * 100.0).round() / 100.0;
                    if let Ok(mut l) = self.last_active.lock() {
                        *l = format!("Instant + {}", ep.name);
                    }
                    self.push_hist(q, &full);
                    return EngineerReply {
                        text: full,
                        source: format!("{}/{}", ep.name, ep.model),
                        latency_s: total_s,
                        first_chunk_s: first_s.unwrap_or(ai_first),
                    };
                }
                Err(_) => {
                    if let Ok(mut g) = self.failed_until.lock() {
                        g.insert(ep.id.clone(), Instant::now() + Duration::from_secs(60));
                    }
                }
            }
        }

        // Offline deterministic fallback
        let fb = offline_fallback(q, snapshot);
        for c in split_clauses(&fb) {
            on_clause(&c);
        }
        let full = if opener.is_empty() { fb } else { format!("{opener} {fb}") };
        let dt = (t0.elapsed().as_secs_f32() * 1000.0).round() / 1000.0;
        EngineerReply {
            text: full,
            source: "Offline Pit-Wall".into(),
            latency_s: dt,
            first_chunk_s: first_s.unwrap_or(dt),
        }
    }

    async fn stream_endpoint<F>(
        &self,
        ep: &RouterEndpoint,
        messages: &[ChatMsg],
        t0: Instant,
        on_clause: &mut F,
    ) -> anyhow::Result<(String, f32)>
    where
        F: FnMut(&str),
    {
        let url = format!("{}/chat/completions", ep.base_url.trim_end_matches('/'));
        let body = serde_json::json!({
            "model": ep.model,
            "messages": messages,
            "max_tokens": 170,
            "temperature": 0.25,
            "stream": true,
        });
        let mut req = self.client.post(&url).timeout(Duration::from_millis(ep.timeout_ms.max(1500))).json(&body);
        if !ep.api_key.trim().is_empty() {
            req = req.bearer_auth(ep.api_key.trim());
        }
        let resp = req.send().await?.error_for_status()?;
        let mut stream = resp.bytes_stream();
        let mut sse_buf = String::new();
        let mut full = String::new();
        let mut pending = String::new();
        let mut first_s = 0.0_f32;
        let mut first_sent = false;

        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            sse_buf.push_str(&String::from_utf8_lossy(&bytes));
            while let Some(nl) = sse_buf.find('\n') {
                let line = sse_buf[..nl].trim().to_string();
                sse_buf.drain(..=nl);
                let Some(data) = line.strip_prefix("data:") else { continue };
                let data = data.trim();
                if data == "[DONE]" {
                    break;
                }
                let Ok(v) = serde_json::from_str::<serde_json::Value>(data) else { continue };
                let delta = v["choices"][0]["delta"]["content"]
                    .as_str()
                    .or_else(|| v["choices"][0]["message"]["content"].as_str())
                    .unwrap_or("");
                if delta.is_empty() {
                    continue;
                }
                full.push_str(delta);
                pending.push_str(delta);

                while let Some(cut) = find_clause_break(&pending, !first_sent) {
                    let clause = sanitize_spoken(&pending[..cut]);
                    pending.drain(..cut);
                    if !clause.is_empty() {
                        if !first_sent {
                            first_s = t0.elapsed().as_secs_f32();
                            first_sent = true;
                        }
                        on_clause(&clause);
                    }
                }
            }
        }

        let rem = sanitize_spoken(&pending);
        if !rem.is_empty() {
            if !first_sent {
                first_s = t0.elapsed().as_secs_f32();
            }
            on_clause(&rem);
        }
        let cleaned = sanitize_spoken(&full);
        if cleaned.is_empty() {
            anyhow::bail!("empty AI response");
        }
        Ok((cleaned, first_s))
    }

    fn push_hist(&self, user: &str, assistant: &str) {
        if let Ok(mut g) = self.history.lock() {
            while g.len() >= 8 {
                g.pop_front();
            }
            g.push_back(ChatMsg { role: "user".into(), content: user.into() });
            g.push_back(ChatMsg { role: "assistant".into(), content: assistant.into() });
        }
    }
}

pub async fn endpoint_test(ep: &RouterEndpoint) -> EndpointTestResult {
    let t0 = Instant::now();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(ep.timeout_ms.max(2500)))
        .build()
        .unwrap_or_default();
    let url = format!("{}/chat/completions", ep.base_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "model": ep.model,
        "messages": [
            {"role": "system", "content": "Reply with exactly: Radio check, loud and clear."},
            {"role": "user", "content": "Radio check"}
        ],
        "max_tokens": 16,
        "temperature": 0.0,
        "stream": false
    });
    let mut req = client.post(&url).json(&body);
    if !ep.api_key.trim().is_empty() {
        req = req.bearer_auth(ep.api_key.trim());
    }
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let elapsed = t0.elapsed().as_millis() as u64;
            if !(200..300).contains(&status) {
                return EndpointTestResult {
                    id: ep.id.clone(),
                    ok: false,
                    status,
                    ttft_ms: elapsed,
                    total_ms: elapsed,
                    sample: String::new(),
                    error: text.chars().take(180).collect(),
                };
            }
            let sample = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v["choices"][0]["message"]["content"].as_str().map(str::to_string))
                .unwrap_or_else(|| text.chars().take(120).collect());
            EndpointTestResult {
                id: ep.id.clone(),
                ok: true,
                status,
                ttft_ms: elapsed,
                total_ms: elapsed,
                sample: sanitize_spoken(&sample),
                error: String::new(),
            }
        }
        Err(e) => {
            let elapsed = t0.elapsed().as_millis() as u64;
            EndpointTestResult {
                id: ep.id.clone(),
                ok: false,
                status: 0,
                ttft_ms: elapsed,
                total_ms: elapsed,
                sample: String::new(),
                error: e.to_string(),
            }
        }
    }
}

fn find_clause_break(buf: &str, first: bool) -> Option<usize> {
    if buf.len() < 18 {
        return None;
    }
    let comma_min = if first { 12 } else { 28 };
    let bytes = buf.as_bytes();
    for i in 16..bytes.len().saturating_sub(1) {
        if !buf.is_char_boundary(i) || !buf.is_char_boundary(i + 1) {
            continue;
        }
        let c = bytes[i];
        let nxt = bytes[i + 1];
        if (c == b'.' || c == b'!' || c == b'?') && nxt.is_ascii_whitespace() {
            if c == b'.' && i > 0 && bytes[i - 1].is_ascii_digit() {
                continue;
            }
            return Some(i + 1);
        }
        if (c == b',' || c == b';' || c == b':') && i >= comma_min && nxt.is_ascii_whitespace() {
            if c == b',' && i > 0 && bytes[i - 1].is_ascii_digit() {
                continue;
            }
            return Some(i + 1);
        }
    }
    None
}

fn split_clauses(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if matches!(ch, '.' | '!' | '?') && cur.len() > 14 {
            let clean = cur.trim().to_string();
            if !clean.is_empty() {
                out.push(clean);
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

fn sanitize_spoken(text: &str) -> String {
    let s = text
        .replace('\u{202f}', " ")
        .replace('\u{00a0}', " ")
        .replace(['*', '`', '#'], "")
        .replace(['\u{2013}', '\u{2014}'], ", ")
        .replace('\n', " ");
    let mut collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if !collapsed.is_empty() && !collapsed.ends_with(['.', '!', '?']) {
        collapsed.push('.');
    }
    collapsed
}

fn contains_any(ql: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| ql.contains(k))
}

fn driver_aliases(tok: &str) -> &str {
    match tok {
        "max" => "verstappen",
        "lewis" => "hamilton",
        "charles" => "leclerc",
        "seb" | "sebastian" => "vettel",
        "valtteri" => "bottas",
        "lando" => "norris",
        "carlos" => "sainz",
        "danny" | "daniel" => "ricciardo",
        "checo" | "sergio" => "perez",
        "alex" | "alexander" => "albon",
        "pierre" => "gasly",
        "daniil" => "kvyat",
        "lance" => "stroll",
        "esteban" => "ocon",
        "kimi" => "raikkonen",
        "antonio" => "giovinazzi",
        "kevin" | "kmag" => "magnussen",
        "romain" => "grosjean",
        "george" => "russell",
        "nicholas" | "nick" => "latifi",
        "nico" => "hulkenberg",
        _ => tok,
    }
}

fn find_mentioned_driver<'a>(ql: &str, board: &'a [DriverStanding]) -> Option<&'a DriverStanding> {
    if board.is_empty() {
        return None;
    }
    if contains_any(ql, &["rekan setim", "teman setim", "teammate"]) {
        if let Some(t) = board.iter().find(|r| r.is_teammate) {
            return Some(t);
        }
    }
    // Check car number tokens like "nomor 63", "#44", "car 16"
    let toks: Vec<&str> = ql
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    for w in toks.windows(2) {
        if matches!(w[0], "nomor" | "car" | "no") {
            if let Ok(num) = w[1].parse::<u8>() {
                if let Some(d) = board.iter().find(|r| r.race_number == num) {
                    return Some(d);
                }
            }
        }
    }

    let expanded: Vec<String> = toks.iter().map(|t| driver_aliases(t).to_string()).collect();
    for row in board {
        let low = row.name.to_ascii_lowercase();
        if low.is_empty() || low == "-" {
            continue;
        }
        if ql.contains(&low) {
            return Some(row);
        }
        for part in low.split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| p.len() >= 3) {
            if expanded.iter().any(|t| t == part) {
                return Some(row);
            }
        }
        let clow = row.code.to_ascii_lowercase();
        if clow.len() == 3 && !matches!(clow.as_str(), "ban" | "gas" | "rem" | "lap" | "pit" | "ers" | "drs" | "top" | "cek" | "ada" | "apa" | "you") && toks.contains(&clow.as_str()) {
            return Some(row);
        }
    }
    None
}

fn describe_driver(row: &DriverStanding, s: &RaceSnapshot) -> String {
    let grid_delta = if row.grid_position > 0 {
        let diff = row.grid_position as i16 - row.position as i16;
        if diff > 0 {
            format!(" (up {} from P{})", diff, row.grid_position)
        } else if diff < 0 {
            format!(" (down {} from P{})", diff.abs(), row.grid_position)
        } else {
            format!(" (held grid P{})", row.grid_position)
        }
    } else {
        String::new()
    };
    let sectors = if row.s1_fmt != "-" || row.s2_fmt != "-" || row.s3_fmt != "-" {
        format!(", sectors S1 {}, S2 {}, S3 {}", row.s1_fmt, row.s2_fmt, row.s3_fmt)
    } else {
        String::new()
    };
    let wear_txt = if row.tyre_wear_max > 0.5 {
        format!(" at {:.0} percent max wear", row.tyre_wear_max)
    } else {
        String::new()
    };
    let speed_drs = if row.speed_kmh > 0 {
        format!(", running {} km/h{}", row.speed_kmh, if row.drs_active { " with DRS open" } else { "" })
    } else {
        String::new()
    };
    let dmg_txt = if row.wing_dmg_max > 0 {
        format!(", wing damage {}%", row.wing_dmg_max)
    } else {
        String::new()
    };

    let num_tag = if row.race_number > 0 {
        format!("#{}, ", row.race_number)
    } else {
        String::new()
    };
    let stop_lbl = if row.pit_stops == 1 { "1 stop" } else { &format!("{} stops", row.pit_stops) };

    if row.is_player {
        return format!(
            "You ({}) are P{}{grid_delta} on {}-lap {} tyres{wear_txt}, last lap {}, personal best {}{sectors}{speed_drs}{dmg_txt}.",
            row.team, row.position, row.tyre_age, row.tyre_compound, row.last_lap_fmt, row.best_lap_fmt
        );
    }
    if row.result_status == "DNF" {
        return format!("{} for {} has retired from the session on lap {}.", row.name, row.team, row.current_lap);
    }
    if row.result_status == "DSQ" {
        return format!("{} ({}) has been disqualified by race control.", row.name, row.team);
    }
    if !s.is_race_session {
        let gap_txt = match row.gap_to_player_sec {
            None => ", no timed lap set yet".into(),
            Some(g) if g < 0.0 => format!(", best lap {} which is {:.3} seconds quicker than us", row.best_lap_fmt, g.abs()),
            Some(g) => format!(", best lap {} which is {g:.3} seconds behind us", row.best_lap_fmt),
        };
        let loc = if row.pit_status > 0 || row.driver_status == "In Garage" {
            "currently in the pits".into()
        } else {
            format!("on track ({})", row.driver_status)
        };
        return format!(
            "{} ({num_tag}{}) is P{}{grid_delta}{gap_txt}, {loc}, on {}-lap {} tyres{wear_txt}{sectors}{speed_drs}.",
            row.name, row.team, row.position, row.tyre_age, row.tyre_compound
        );
    }

    let mut gap_txt = match row.gap_to_player_sec {
        None => String::new(),
        Some(g) if g < 0.0 => {
            let tr = if row.closing_rate_sps >= 0.2 { ", we are closing in" } else if row.closing_rate_sps <= -0.2 { ", pulling away" } else { "" };
            format!(", {:.1} seconds ahead of us{tr}", g.abs())
        }
        Some(g) => {
            let tr = if row.closing_rate_sps <= -0.2 { ", closing fast" } else if row.closing_rate_sps >= 0.2 { ", gap opening" } else { "" };
            format!(", {g:.1} seconds behind us{tr}")
        }
    };
    if let Some(gl) = row.gap_to_leader_sec {
        if row.position > 1 && gl > 0.01 {
            gap_txt.push_str(&format!(" (+{gl:.1}s to P1)"));
        }
    }
    if row.laps_behind_leader > 0 {
        gap_txt.push_str(&format!(" ({} laps down)", row.laps_behind_leader));
    }
    let st_txt = if row.pit_status > 0 {
        format!("currently in the pit lane on {}-lap {} tyres, {stop_lbl}", row.tyre_age, row.tyre_compound)
    } else {
        format!("on {}-lap {} tyres{wear_txt}, {stop_lbl}", row.tyre_age, row.tyre_compound)
    };
    let pen = if row.penalties_sec > 0 { format!(". Carries a {} second penalty", row.penalties_sec) } else { String::new() };
    let hz = if row.is_slow_hazard { ". Running slowly on track" } else { "" };
    format!(
        "{} ({num_tag}{}) is P{}{grid_delta}{gap_txt}, {st_txt}, last lap {}, best {}{sectors}{speed_drs}{dmg_txt}{pen}{hz}.",
        row.name, row.team, row.position, row.last_lap_fmt, row.best_lap_fmt
    )
}

fn build_live_opener(q: &str, s: &RaceSnapshot) -> String {
    if !s.connected && !s.has_session_data() {
        return String::new();
    }
    let ql = q.to_ascii_lowercase();
    if let Some(d) = find_mentioned_driver(&ql, &s.leaderboard) {
        if !d.is_player {
            let g = d.gap_to_player_sec.map(|x| format!(" ({:.1} seconds)", x.abs())).unwrap_or_default();
            return format!("Copy, checking {} in P{}{g}.", d.name, d.position);
        }
    }
    if contains_any(&ql, &["ban", "tyre", "tire", "pit", "box", "aus", "undercut", "wear"]) {
        let max_t = *s.tyres_inner_temp.iter().max().unwrap_or(&0);
        return format!("Copy, tyres at {:.0} percent wear and {max_t} degrees.", s.max_tyre_wear);
    }
    if contains_any(&ql, &["bensin", "fuel", "ers", "baterai", "battery"]) {
        return format!("Copy, fuel {:+.1} laps and battery {:.0} percent.", s.fuel_remaining_laps, s.ers_percent);
    }
    format!("Copy, P{} on lap {}.", s.position, s.current_lap)
}

pub fn instant_tactical_answer(question: &str, s: &RaceSnapshot) -> Option<String> {
    let ql = question.to_ascii_lowercase();
    let trim = ql.trim();

    let active = s.connected || s.has_session_data();
    let drv = {
        let nm = s.player_name.trim();
        if !nm.is_empty() && nm != "-" && !nm.starts_with("Car #") {
            nm
        } else {
            "mate"
        }
    };
    static PTT_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = PTT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    if matches!(trim, "tes" | "test" | "cek" | "cek radio" | "radio check" | "halo" | "halo engineer" | "hello" | "kedengeran" | "dengar") {
        if !active {
            return Some("Radio check, five by five, loud and clear, mate! No live F1 2020 UDP stream yet, head out on track when ready.".into());
        }
        return Some(match seq % 3 {
            0 => format!("Loud and clear, {drv}, five by five. Pit wall's all ears at {}, P{} on lap {}.", s.track_name, s.position, s.current_lap),
            1 => format!("Reading you loud and clear, mate. Telemetry is live and solid at {:.0} packets per second.", s.packets_per_sec),
            _ => format!("Copy you clear as a bell, {drv}. P{} on lap {}, what do you need?", s.position, s.current_lap),
        });
    }

    if matches!(trim, "siap" | "oke" | "ok" | "paham" | "mengerti" | "sip" | "gas" | "makasih" | "thanks" | "copy" | "copy that" | "roger") {
        if !active {
            return Some("Copy that! Telemetry links automatically as soon as you drive onto the circuit.".into());
        }
        return Some(match seq % 4 {
            0 => format!("Copy that, {drv}. Keep it pinned and look after those {} tyres.", s.tyre_compound),
            1 => format!("Understood, {drv}. Head down, keep that rhythm."),
            2 => "Roger, keep hitting those marks.".into(),
            _ => "Copy, good lad. Stay focused.".into(),
        });
    }

    if matches!(trim, "mantap" | "gila" | "yes" | "nice" | "lets go" | "let's go" | "keren" | "gaspol" | "bagus" | "mantul") {
        return Some(match seq % 3 {
            0 => format!("Love that energy, {drv}! Keep it rolling!"),
            1 => "Mega stuff, mate! Stay sharp, job's not done yet.".into(),
            _ => format!("Haha, copy that! Keep flying, {drv}."),
        });
    }

    // Driver venting / frustrated ("Saat driver kesal") -> zero-token calm Mercedes-style reassurance
    let frustration_hits = [
        "anjing", "bangsat", "brengsek", "goblok", "tolol", "bodoh", "sial", "tai", "kesal", "kesel",
        "marah", "emosi", "curang", "gak adil", "tidak adil", "bullshit", "fuck", "fucking", "shit",
        "damn", "stupid", "idiot", "rubbish", "useless", "unbelievable", "penalti gak jelas",
        "kenapa sih", "parah banget", "ditabrak", "disenggol", "nyeruduk", "gila nih",
    ];
    let has_tech_query = contains_any(&ql, &["strategi", "strategy", "pit", "box", "bensin", "fuel", "ers", "setup", "sektor", "sector", "compare", "jelaskan", "analisis"]);
    if contains_any(&ql, &frustration_hits) && !has_tech_query {
        return Some(match seq % 4 {
            0 => "Copy, we hear you. Don't let it rattle you, stay in the zone.".into(),
            1 => "Understood, mate. Park it for now, we'll deal with it after the flag.".into(),
            2 => format!("Keep your head cool, {drv}. Channel it into lap time."),
            _ => "Copy that. Deep breath, reset for the next sector.".into(),
        });
    }

    // Strict zero-fake-data guard (only triggers before ANY real session telemetry has been received)
    if !active {
        return Some("No live F1 2020 UDP telemetry received on port 20777 yet. Drive onto the track so I report real data, never guessed numbers.".into());
    }

    // Specific driver (handle explicit "driver report on ..." or casual "info lengkap hamilton", "gimana max", etc.)
    if let Some(rest) = ql.strip_prefix("driver report on ") {
        if let Some(d) = find_mentioned_driver(rest.trim(), &s.leaderboard) {
            return Some(describe_driver(d, s));
        }
    }
    let asks_driver_specifically = find_mentioned_driver(&ql, &s.leaderboard).is_some()
        && !contains_any(&ql, &["bandingkan", "compare", "kenapa", "mengapa", "sebaiknya", "should i"]);
    if asks_driver_specifically {
        if let Some(d) = find_mentioned_driver(&ql, &s.leaderboard) {
            return Some(describe_driver(d, s));
        }
    }

    if contains_any(&ql, &["kenapa", "mengapa", "jelaskan", "jelasin", "analisis", "bandingkan", "mending", "sebaiknya", "rencana", "semua rekomendasi", "why", "explain", "compare", "should i", "strategy", "full briefing", "bagaimana cara"]) {
        return None;
    }

    // Casual Indonesian / quick health & status checks ("aman ga", "kondisi mobil", "status dong", "kok lambat")
    if contains_any(&ql, &["aman ga", "aman gak", "gimana mobil", "kondisi mobil", "status mobil", "all good", "car status", "car health"]) {
        let wing_max = s.front_left_wing_dmg.max(s.front_right_wing_dmg).max(s.rear_wing_dmg);
        let max_t = *s.tyres_inner_temp.iter().max().unwrap_or(&0);
        let issue = if s.puncture_detected {
            "Critical puncture detected, box this lap"
        } else if wing_max >= 15 {
            "Wing damage affecting balance"
        } else if s.max_tyre_wear >= 60.0 {
            "Tyres getting worn, watch pit window"
        } else if s.fuel_remaining_laps < -0.3 {
            "Fuel negative, lift and coast"
        } else {
            "All systems green and healthy"
        };
        return Some(format!(
            "{issue}. P{} lap {}/{}, {} tyres {:.0}% wear ({max_t}C), fuel {:+.1} laps, ERS {:.0}%, wing L{}%/R{}%/RW{}%, engine {}% ({}C), gearbox {}%.",
            s.position, s.current_lap, s.total_laps, s.tyre_compound, s.max_tyre_wear, s.fuel_remaining_laps, s.ers_percent,
            s.front_left_wing_dmg, s.front_right_wing_dmg, s.rear_wing_dmg, s.engine_dmg, s.engine_temp_c, s.gearbox_dmg
        ));
    }
    if contains_any(&ql, &["kok lambat", "kenapa lambat", "losing pace", "slow", "siapa bahaya", "ancaman", "threat"]) {
        let behind_threat = if s.gap_behind_sec.is_some_and(|g| g <= 1.5) {
            format!("Watch {} behind at {:.1}s ({})", s.rival_behind_name, s.gap_behind_sec.unwrap(), s.rival_behind_tyre)
        } else {
            "No immediate threat behind".into()
        };
        return Some(format!("{}. {}. {}.", s.weakest_sector_advice, s.overtake_advice, behind_threat));
    }
    if contains_any(&ql, &["g force", "g-force", "gforce"]) {
        return Some(format!("Peak current G-forces: lateral {:.2}G, longitudinal {:.2}G, vertical {:.2}G.", s.g_lat, s.g_lon, s.g_vert));
    }

    // Corner-by-corner guidance query
    if contains_any(&ql, &["tikungan", "corner", "rem di mana", "braking point", "apex"]) {
        if let Some(nc) = &s.next_corner {
            let brk = nc.brake_in_m.map(|b| format!("brake in {:.0} metres, ", b.max(0.0))).unwrap_or_default();
            let gr = nc.target_gear.map(|g| format!("gear {g}, ")).unwrap_or_default();
            let spd = nc.ref_apex_kmh.map(|k| format!("apex around {k} km/h")).unwrap_or_else(|| "mapping clean lap speed".into());
            return Some(format!("Next corner is {} {}, {:.0} metres ahead: {brk}{gr}{spd}.", nc.label, nc.direction, nc.distance_m));
        }
        return Some("Still mapping corners cleanly on this lap; drive a clean flying lap to calibrate every turn.".into());
    }

    // Practice Aero & Wing Balance Advice
    if contains_any(&ql, &["aero", "sayap depan", "sayap belakang", "front wing", "rear wing", "wing advice", "understeer", "kurang belok", "berat belok"]) {
        let a = &s.programme.aero;
        let setup_txt = if s.car_setup.has_setup {
            format!("Current wings FW {} / RW {}. ", s.car_setup.front_wing, s.car_setup.rear_wing)
        } else {
            String::new()
        };
        let speed_txt = if a.drs_max_kmh > 0 || a.straight_max_kmh > 0 {
            format!(" Peak straight {} km/h (DRS {} km/h).", a.straight_max_kmh, a.drs_max_kmh)
        } else {
            String::new()
        };
        return Some(format!(
            "{setup_txt}Aero verdict: {} (high-speed {:.1}, low-speed {:.1}). {}.{}",
            a.verdict, a.high_speed_balance, a.low_speed_balance, a.wing_advice, speed_txt
        ));
    }

    // Practice Fuel Per Lap & Tyre Endurance / Stint
    if contains_any(&ql, &["fuel per lap", "konsumsi bensin", "boros bensin", "bakar berapa", "bensin per lap"]) {
        let f = &s.programme.fuel_analysis;
        let avg = f.avg_burn_per_lap_kg.map(|v| format!("{v:.2} kg/lap")).unwrap_or_else(|| "awaiting 1 full lap".into());
        let last = f.last_lap_burn_kg.map(|v| format!("{v:.2} kg")).unwrap_or_else(|| "-".into());
        return Some(format!("Fuel burn average {avg}, last lap {last}. {}.", f.fuel_test_advice));
    }
    if contains_any(&ql, &["ketahanan ban", "tyre endurance", "wear per lap", "aus per lap", "degradasi", "stint"]) {
        let te = &s.programme.tyre_endurance;
        let st = &s.programme.stint;
        return Some(format!(
            "Tyre endurance: front {:.2}% per lap vs rear {:.2}% per lap ({} window). {}. {}",
            te.front_wear_per_lap, te.rear_wear_per_lap, te.temp_window_status, te.endurance_advice, st.stint_advice
        ));
    }

    // Car Setup
    if contains_any(&ql, &["setup", "sayap berapa", "differential", "diff", "suspensi", "suspension", "psi", "tekanan ban", "tyre pressure"]) {
        if contains_any(&ql, &["psi", "tekanan ban", "tyre pressure"]) {
            let p = s.tyres_pressure;
            return Some(format!("Live tyre pressures: front left {} PSI, front right {} PSI, rear left {} PSI, rear right {} PSI.", p[2], p[3], p[0], p[1]));
        }
        if !s.car_setup.has_setup {
            return Some(format!("Car setup packet not received yet, active brake bias is {} percent.", s.brake_bias_pct));
        }
        let cs = &s.car_setup;
        return Some(format!(
            "Live setup: front wing {}, rear wing {}, diff {} on / {} off throttle, brake pressure {} percent with {} percent bias, ballast {}.",
            cs.front_wing, cs.rear_wing, cs.on_throttle_diff_pct, cs.off_throttle_diff_pct, cs.brake_pressure_pct, s.brake_bias_pct, cs.ballast
        ));
    }

    // Sectors
    if contains_any(&ql, &["sektor", "sector", "s1", "s2", "s3", "mana lambat", "losing time"]) {
        let s1 = fmt_sector_ms(if s.pb_s1_ms > 0 { s.pb_s1_ms } else { s.cur_s1_ms });
        let s2 = fmt_sector_ms(if s.pb_s2_ms > 0 { s.pb_s2_ms } else { s.cur_s2_ms });
        let s3 = fmt_sector_ms(s.pb_s3_ms);
        return Some(format!("Best sectors: Sector 1 {s1}, Sector 2 {s2}, Sector 3 {s3}. {}.", s.weakest_sector_advice));
    }

    // Speed, RPM, Gear
    if contains_any(&ql, &["kecepatan", "speed", "top speed", "speed trap", "rpm", "gigi"]) {
        let g = if s.gear == -1 { "R".into() } else if s.gear == 0 { "N".into() } else { s.gear.to_string() };
        let trap = if s.speed_trap_kmh > 0.0 { format!(" Fastest trap is {} at {:.1} km/h.", s.speed_trap_driver, s.speed_trap_kmh) } else { String::new() };
        return Some(format!("Current speed is {} km/h in gear {g} at {} RPM.{trap}", s.speed_kmh, s.rpm));
    }

    // VSC Delta
    if contains_any(&ql, &["delta vsc", "vsc delta", "delta safety car"]) {
        return Some(format!("Track status is {}, current delta {:+.2} seconds.", s.safety_car, s.safety_car_delta_sec));
    }

    // Handling feel
    if contains_any(&ql, &["licin", "ngepot", "oversteer", "spin", "loose"]) {
        if s.puncture_detected {
            return Some("Puncture detected! Slow safely and box this lap!".into());
        }
        let max_t = *s.tyres_inner_temp.iter().max().unwrap_or(&0);
        if max_t >= 104 {
            return Some(format!("Core tyre temps overheating at {max_t} degrees. Feed throttle smoothly on exits."));
        }
        let bias = if s.brake_bias_pct > 0 { s.brake_bias_pct } else { 54 };
        return Some(format!("Shift brake bias forward to {} percent and be progressive on throttle.", (bias + 1).min(62)));
    }

    // Catch ahead / defend behind / overtake decision
    if contains_any(&ql, &["bisa kejar", "bisa salip", "bisa nyalip", "boleh salip", "boleh overtake", "can i catch", "can i pass", "overtake"]) {
        if let Some(gap) = s.gap_ahead_sec {
            return Some(format!(
                "Gap to {} ahead is {:.1} seconds on {}. {}.",
                s.rival_ahead_name, gap, s.rival_ahead_tyre, s.overtake_advice
            ));
        }
        return Some(format!("{}.", s.overtake_advice));
    }

    // Tyre survival
    if contains_any(&ql, &["kuat sampe finis", "kuat sampai finis", "make the finish", "go to the end", "tyres last"]) {
        let laps_left = s.total_laps.saturating_sub(s.current_lap);
        if laps_left > 0 && s.wear_per_lap_pct > 0.1 {
            let proj = s.max_tyre_wear + s.wear_per_lap_pct * laps_left as f32;
            if proj <= 68.0 {
                return Some(format!("Yes, they will make the flag! Projected finish wear ~{:.0} percent with {laps_left} laps left.", proj));
            }
            return Some(format!("Negative, projected wear hits {:.0} percent before finish. {}.", proj.min(100.0), s.pit_window_advice));
        }
        return Some(format!("Current max wear is {:.0} percent; waiting for full lap wear delta.", s.max_tyre_wear));
    }

    // Specific driver
    if let Some(d) = find_mentioned_driver(&ql, &s.leaderboard) {
        return Some(describe_driver(d, s));
    }

    // Final Classification
    if contains_any(&ql, &["hasil akhir", "classification", "finish", "poin berapa", "points"]) && !s.final_classification.is_empty() {
        let mine = s.final_classification.iter().find(|r| r["position"].as_u64() == Some(s.position as u64));
        let top3: Vec<String> = s
            .final_classification
            .iter()
            .take(3)
            .filter_map(|r| {
                Some(format!("P{} {}", r["position"].as_u64()?, r["name"].as_str()?))
            })
            .collect();
        let pts = mine.and_then(|m| m["points"].as_u64()).unwrap_or(0);
        return Some(format!("Classified P{} with {} points. Podium: {}.", s.position, pts, top3.join(", ")));
    }

    // Lobby Info
    if contains_any(&ql, &["lobby", "siapa di lobby", "pemain"]) && !s.lobby_players.is_empty() {
        let names: Vec<String> = s
            .lobby_players
            .iter()
            .filter_map(|p| Some(format!("{} ({})", p["name"].as_str()?, p["ready_status"].as_str()?)))
            .take(6)
            .collect();
        return Some(format!("{} drivers in the lobby: {}.", s.lobby_players.len(), names.join(", ")));
    }

    // Who is in the pit lane or who is around me right now ("siapa aja di pit / sekitar")
    if contains_any(&ql, &["siapa aja", "siapa saja", "ada siapa", "who is in the pit", "whos in the pit", "who's in the pit", "who is pitting", "siapa di pit", "siapa yang pit", "siapa lagi pit", "yang ada di pit", "yang di pit", "siapa di sekitar", "siapa di depan", "siapa di belakang", "who is around", "who is ahead", "who is behind"]) {
        if contains_any(&ql, &["pit", "box"]) {
            let mut in_pit: Vec<String> = s
                .leaderboard
                .iter()
                .filter(|r| !r.is_player && r.pit_status > 0)
                .map(|r| format!("P{} {}", r.position, r.name))
                .collect();
            in_pit.truncate(5);
            if in_pit.is_empty() {
                return Some("Pit lane is clear right now, no drivers in the pits.".into());
            }
            return Some(format!("In the pit lane right now: {}.", in_pit.join(", ")));
        }
        let ahead_txt = if let Some(gap) = s.gap_ahead_sec {
            format!("{} ahead at {:.1} seconds on {}", s.rival_ahead_name, gap, s.rival_ahead_tyre)
        } else {
            "clean air ahead, you are leading".into()
        };
        let behind_txt = if let Some(gap) = s.gap_behind_sec {
            format!("{} behind at {:.1} seconds on {}", s.rival_behind_name, gap, s.rival_behind_tyre)
        } else {
            "clear behind".into()
        };
        let mut in_pit: Vec<String> = s
            .leaderboard
            .iter()
            .filter(|r| !r.is_player && r.pit_status > 0)
            .map(|r| format!("P{} {}", r.position, r.name))
            .collect();
        in_pit.truncate(4);
        let pit_note = if in_pit.is_empty() {
            String::new()
        } else {
            format!(" In pit lane: {}.", in_pit.join(", "))
        };
        return Some(format!("You are P{}. Ahead is {ahead_txt}; behind is {behind_txt}.{pit_note}", s.position));
    }

    // Top N standings
    if contains_any(&ql, &["klasemen", "top 3", "top 5", "top 10", "standings", "leader"]) {
        let limit = if ql.contains("10") { 10 } else { 5 };
        let summary: Vec<String> = s.leaderboard.iter().filter(|r| (1..=limit).contains(&r.position)).map(|r| format!("P{} {} ({})", r.position, r.name, r.tyre_compound)).collect();
        if !summary.is_empty() {
            return Some(format!("Current top {limit}: {}. You are P{}.", summary.join(", "), s.position));
        }
    }

    // Short tactical checks
    if ql.split_whitespace().count() <= 9 {
        if contains_any(&ql, &["cek ban", "kondisi ban", "ban gimana", "aus ban", "tyre", "tire", "tyres", "tires"]) {
            let w = s.tyres_wear;
            let d = s.tyres_damage;
            return Some(format!(
                "{} tyres ({} laps). Wear FL {:.0}%, FR {:.0}%, RL {:.0}%, RR {:.0}%. Damage FL {}%, FR {}%, RL {}%, RR {}%. Peak temp {} degrees.",
                s.tyre_compound, s.tyre_age_laps, w[2], w[3], w[0], w[1], d[2], d[3], d[0], d[1], s.tyres_inner_temp.iter().max().unwrap_or(&0)
            ));
        }
        if contains_any(&ql, &["bensin", "fuel", "bbm"]) {
            let b = s.fuel_burn_per_lap_kg.map(|x| format!(", burning {x:.2} kilos per lap")).unwrap_or_default();
            return Some(format!("Fuel {:.2} kilos{b}, {:+.2} laps margin. {}.", s.fuel_in_tank_kg, s.fuel_remaining_laps, s.fuel_advice));
        }
        if contains_any(&ql, &["ers", "baterai", "battery"]) {
            return Some(format!("ERS battery {:.0} percent ({}), deployed {:.2} of 4.00 megajoules this lap. {}.", s.ers_percent, s.ers_mode, s.ers_deployed_this_lap_mj, s.ers_advice));
        }
        if contains_any(&ql, &["damage", "rusak", "kerusakan", "sayap", "wing", "mesin", "engine", "gearbox", "drs"]) {
            let drs_st = if s.drs_fault { "DRS FAULT" } else if s.drs_active { "DRS open" } else if s.drs_allowed { "DRS ready" } else { "DRS closed" };
            return Some(format!(
                "Front wing L {}%, R {}%, rear wing {}%, engine {}% ({}C), gearbox {}%, {drs_st}. Tyre damage FL {}%, FR {}%, RL {}%, RR {}%.",
                s.front_left_wing_dmg, s.front_right_wing_dmg, s.rear_wing_dmg, s.engine_dmg, s.engine_temp_c, s.gearbox_dmg,
                s.tyres_damage[2], s.tyres_damage[3], s.tyres_damage[0], s.tyres_damage[1]
            ));
        }
        if contains_any(&ql, &["rem", "brake", "brakes"]) {
            let b = s.brakes_temp;
            return Some(format!("Brake temperatures: FL {}C, FR {}C, RL {}C, RR {}C. Brake bias {} percent.", b[2], b[3], b[0], b[1], s.brake_bias_pct));
        }
        if contains_any(&ql, &["pit", "box", "kapan"]) {
            return Some(format!("{}. {}.", s.pit_window_advice, s.pit_rejoin_advice));
        }
        if contains_any(&ql, &["cuaca", "hujan", "weather", "rain", "suhu", "temp"]) {
            let fc = if s.weather_forecast.is_empty() {
                s.rain_forecast.clone()
            } else {
                let items: Vec<String> = s.weather_forecast.iter().take(4).map(|w| format!("+{}m {} ({}C)", w.time_offset_min, w.weather, w.track_temp_c)).collect();
                format!("{} [{}]", s.rain_forecast, items.join(", "))
            };
            return Some(format!("Weather {}, track {}C, air {}C. Forecast: {fc}.", s.weather, s.track_temp_c, s.air_temp_c));
        }
        if contains_any(&ql, &["posisi", "position", "gap", "jarak"]) {
            let a = s.gap_ahead_sec.map(|g| format!("{g:.1}s to {}", s.rival_ahead_name)).unwrap_or_else(|| "leading".into());
            let b = s.gap_behind_sec.map(|g| format!("{g:.1}s to {}", s.rival_behind_name)).unwrap_or_else(|| "clear behind".into());
            return Some(format!("P{} on lap {}. Ahead {a}, behind {b}.", s.position, s.current_lap));
        }
        if contains_any(&ql, &["fastest lap", "lap tercepat", "siapa tercepat"]) {
            if s.fastest_lap_time > 0.0 {
                return Some(format!("Fastest lap is {} by {}. Your best is {}.", s.fastest_lap_fmt, s.fastest_lap_driver, s.best_lap_fmt));
            }
            return Some("No fastest lap recorded yet.".into());
        }
        if contains_any(&ql, &["berapa lap", "sisa lap", "laps left", "how many laps"]) {
            let left = s.total_laps.saturating_sub(s.current_lap);
            return Some(format!("Lap {} of {}, {} laps remaining.", s.current_lap, s.total_laps, left));
        }
    }

    None
}

fn offline_fallback(q: &str, s: &RaceSnapshot) -> String {
    if let Some(inst) = instant_tactical_answer(q, s) {
        return inst;
    }
    if !s.connected && !s.has_session_data() {
        return "No live F1 2020 UDP telemetry received yet.".into();
    }
    let ql = q.to_ascii_lowercase();
    if contains_any(&ql, &["semua", "rekomendasi", "strategi", "strategy", "briefing"]) && !s.recommendations.is_empty() {
        return s.recommendations.join(". ");
    }
    format!(
        "Lap {} of {}, P{}, tyres at {:.0} percent wear, fuel {:+.1} laps. {}.",
        s.current_lap, s.total_laps, s.position, s.max_tyre_wear, s.fuel_remaining_laps, s.pit_window_advice
    )
}
