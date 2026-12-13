"use strict";

const TEAM_COLORS = {
  0: "#00D2BE", 1: "#DC0000", 2: "#1E41FF", 3: "#0082FA", 4: "#F596C8",
  5: "#FFF500", 6: "#C8DCE6", 7: "#B6BABD", 8: "#FF8700", 9: "#900000", 255: "#38BDF8",
};
const COMP_COLOR = { S: "#ef4444", M: "#eab308", H: "#f8fafc", I: "#22c55e", W: "#38bdf8" };
const TYRE_H = { fl: 58, fr: 58, rl: 66, rr: 66 };

let latestState = null;
let loadedConfig = null;
let wakeLockRef = null;
let keepAwakeOn = true;
let towerMode = "int"; // "int" | "gap" | "best" | "last" (Race layout)
let timingTab = "all"; // "all" | "fastest" | "sectors" | "pitpen" | "top10" | "rivals"
let activeHistKind = "radio";
let lastTowerKey = "";
let inspectedDriverIdx = null;
let selectedCarPart = "flw";

const $ = (id) => document.getElementById(id);
const setText = (id, v) => { const el = $(id); if (el && el.textContent !== String(v)) el.textContent = String(v); };
const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
const num = (v, d = 0) => (typeof v === "number" && Number.isFinite(v) ? v : d);
const fmtSigned = (v, dp = 3) => `${v >= 0 ? "+" : "-"}${Math.abs(v).toFixed(dp)}`;
const escHtml = (s) => String(s ?? "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/* ---------- layouts ---------- */
const LAYOUTS = ["home", "cockpit", "race", "timing", "car", "auto"];
const HUD_TARGETS = ["cockpit", "race", "timing", "car", "auto"];
let hudTargetPref = (() => {
  const saved = localStorage.getItem("f1_hud_target");
  return HUD_TARGETS.includes(saved) ? saved : "auto";
})();
let autoEnterHud = localStorage.getItem("f1_auto_enter_hud") !== "0";
let manualHomeLock = false;
let wasConnected = false;

let layoutPref = (() => {
  const q = new URLSearchParams(window.location.search);
  const l = q.get("layout") || q.get("mode");
  const legacy = { pcu8d: "cockpit", wheel: "cockpit", portrait: "cockpit", "2x3": "cockpit", wide: "race" };
  const pick = legacy[l] || l;
  if (LAYOUTS.includes(pick)) {
    if (pick !== "home") hudTargetPref = pick;
    return pick;
  }
  return "home";
})();

function resolvedHudTarget() {
  if (hudTargetPref !== "auto") return hudTargetPref;
  return window.innerWidth / Math.max(1, window.innerHeight) < 1.1 ? "cockpit" : "race";
}
function effectiveLayout() {
  if (layoutPref === "home") return "home";
  if (layoutPref !== "auto") return layoutPref;
  return window.innerWidth / Math.max(1, window.innerHeight) < 1.1 ? "cockpit" : "race";
}
function selectLayout(next, isManual = true) {
  if (!LAYOUTS.includes(next)) return;
  layoutPref = next;
  if (next === "home") {
    if (isManual && latestState?.telemetry?.connected) manualHomeLock = true;
    hydrateHomeStatic();
  } else {
    manualHomeLock = false;
    hudTargetPref = next;
    localStorage.setItem("f1_hud_target", next);
  }
  localStorage.setItem("f1_layout", layoutPref);
  applyLayout();
}
function applyLayout() {
  const eff = effectiveLayout();
  document.body.dataset.layout = layoutPref;
  document.body.dataset.eff = eff;
  document.querySelectorAll(".ls-btn").forEach((b) => b.classList.toggle("active", b.dataset.layout === layoutPref));
  document.querySelectorAll(".h-qbtn[data-launch]").forEach((b) => b.classList.toggle("active", b.dataset.launch === hudTargetPref));
  const enterBtn = $("h-enter-hud");
  if (enterBtn) {
    const tgt = resolvedHudTarget();
    const lbl = tgt.charAt(0).toUpperCase() + tgt.slice(1);
    const live = latestState?.telemetry?.connected;
    enterBtn.textContent = live ? `Resume ${lbl} HUD` : `Open ${lbl} HUD`;
  }
  lastTowerKey = "";
  requestAnimationFrame(() => {
    if (latestState) {
      if (eff === "home") {
        renderHome(latestState, latestState.telemetry);
      } else {
        renderTower(latestState, latestState.telemetry);
        if (latestState.telemetry) {
          renderCar(latestState.telemetry);
          renderCarSpecs(latestState.telemetry);
          drawTelemetryTrace(latestState.telemetry);
          drawCircuitMap(latestState.telemetry, latestState.revs);
        }
      }
    }
  });
}
document.querySelectorAll(".ls-btn").forEach((b) => b.addEventListener("click", () => selectLayout(b.dataset.layout, true)));
$("b-brand-home")?.addEventListener("click", () => selectLayout("home", true));
let resizeTimer = 0;
window.addEventListener("resize", () => { clearTimeout(resizeTimer); resizeTimer = setTimeout(applyLayout, 80); });
applyLayout();

/* ---------- color helpers ---------- */
function dmgColor(pct) {
  if (pct >= 35) return "#e10600";
  if (pct >= 12) return "#f59e0b";
  if (pct >= 1) return "#fde047";
  return "#26354d";
}
function brakeColor(temp) {
  if (temp >= 850) return "#ef4444";
  if (temp >= 650) return "#f97316";
  if (temp >= 300) return "#f59e0b";
  if (temp > 20) return "#38bdf8";
  return "#334155";
}
function tyreTempColor(temp) {
  if (temp >= 106) return "#ef4444";
  if (temp >= 84) return "#22c55e";
  if (temp > 10) return "#38bdf8";
  return "#9aa096";
}
function wearColor(wear) {
  return wear >= 65 ? "#e10600" : wear >= 42 ? "#f97316" : wear >= 24 ? "#eab308" : "#a3e635";
}

/* ---------- always-on live clock ---------- */
function updateWallClock() {
  const d = new Date();
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  setText("env-clock", `${hh}:${mm}:${ss}`);
}
updateWallClock();
setInterval(updateWallClock, 1000);

/* ---------- integrated radio feed (zero overlap) ---------- */
const radioMsgs = [];
const radioSeen = new Set();
let radioSig = "";

function syncRadio(msgs, micTx) {
  if (radioSeen.size > 600) radioSeen.clear();
  for (const m of msgs) {
    const k = `${m.timestamp}|${m.role}|${m.text}`;
    if (radioSeen.has(k)) continue;
    radioSeen.add(k);
    radioMsgs.push({ role: m.role, text: m.text, ts: m.timestamp });
  }
  while (radioMsgs.length > 24) radioMsgs.shift();
  renderFeed(micTx);
}
function feedTag(role, text) {
  if (role === "driver") return "drv";
  const l = String(text || "").toLowerCase();
  if (l.includes("purple") || l.includes("fastest lap") || l.includes("three purples")) return "purple";
  if (l.includes("get in there") || l.includes("podium") || l.includes("lovely move") || l.includes("personal best") || l.includes("mega consistency")) return "win";
  if (l.includes("yellow") || l.includes("red flag") || l.includes("safety car") || l.includes("penalty") || l.includes("puncture") || l.includes("damage") || l.includes("retire") || l.includes("slow stop")) return "warn";
  if (l.includes("box") || l.includes("pit") || l.includes("fitting") || l.includes("rejoin") || l.includes("is out")) return "pit";
  return "";
}
function renderFeed(micTx) {
  const el = $("radio-feed");
  if (!el) return;
  const tail = radioMsgs.slice(-10);
  const sig = tail.map((f) => `${f.ts}:${f.role}:${f.text.slice(0, 20)}`).join("|");
  if (sig !== radioSig) {
    radioSig = sig;
    if (!tail.length) {
      el.innerHTML = '<div class="rf-empty">Standing by for pit-wall radio...</div>';
    } else {
      el.innerHTML = tail.map((f) => {
        const drv = f.role === "driver";
        const tag = feedTag(f.role, f.text);
        return `<div class="rf-msg${tag ? " " + tag : ""}"><span class="rf-who">${drv ? "YOU" : "ENG"}</span><span class="rf-txt">${escHtml(f.text)}</span></div>`;
      }).join("");
      el.scrollTop = el.scrollHeight;
    }
  }
  const ind = $("radio-ind");
  if (ind) {
    ind.classList.toggle("on", Boolean(micTx));
    ind.classList.toggle("tx", Boolean(micTx));
  }
}

/* ---------- top bar & timing tabs ---------- */
$("b-tower-mode").addEventListener("click", () => {
  const order = ["int", "gap", "best", "last"];
  towerMode = order[(order.indexOf(towerMode) + 1) % order.length];
  $("b-tower-mode").textContent = towerMode.toUpperCase();
  lastTowerKey = "";
  if (latestState) renderState(latestState);
});
$("b-tower-mode").textContent = towerMode.toUpperCase();

$("tw-tabs")?.addEventListener("click", (e) => {
  const btn = e.target.closest(".tw-tab[data-tab]");
  if (!btn) return;
  timingTab = btn.dataset.tab;
  document.querySelectorAll(".tw-tab").forEach((b) => b.classList.toggle("active", b.dataset.tab === timingTab));
  lastTowerKey = "";
  if (latestState) renderTower(latestState, latestState.telemetry);
});

let lastUiModeKey = "";

/* ---------- main render ---------- */
function renderState(payload) {
  latestState = payload;
  const t = payload.telemetry;
  if (!t) return;

  const isDesktop = Boolean(payload.has_desktop);
  const isSpectator = !isDesktop && !payload.is_loopback && payload.features && !payload.features.allow_remote_mic_chat;
  const uiModeKey = `${isDesktop ? 1 : 0}:${isSpectator ? 1 : 0}:${payload.is_fullscreen ? 1 : 0}`;
  if (uiModeKey !== lastUiModeKey) {
    lastUiModeKey = uiModeKey;
    document.body.classList.toggle("mode-app", isDesktop);
    document.body.classList.toggle("mode-web", !isDesktop);
    document.body.classList.toggle("spectator-locked", Boolean(isSpectator));
    $("b-tray").classList.toggle("hidden", !isDesktop);
    $("b-full")?.classList.remove("hidden");
    $("b-awake")?.classList.toggle("hidden", isDesktop);
    setText("brand-title", isDesktop ? "PIT-WALL" : "WEB HUD");
    setText("mode-badge", isDesktop ? "APP" : isSpectator ? "VIEW ONLY" : "LIVE");
    for (const id of ["q-in", "b-ptt"]) { const el = $(id); if (el) el.disabled = Boolean(isSpectator); }
    const sb = document.querySelector(".send-btn");
    if (sb) sb.disabled = Boolean(isSpectator);
    syncFullscreenBtn(payload.is_fullscreen);
  }

  const udpPort = payload.config?.udp_port ?? 20777;
  if (!t.connected && wasConnected) {
    manualHomeLock = false;
  }
  wasConnected = Boolean(t.connected);
  if (autoEnterHud && layoutPref === "home" && !manualHomeLock && t.connected && !t.game_paused && num(t.speed_kmh) > 15) {
    selectLayout(hudTargetPref, false);
  }
  const conn = $("pill-conn");
  if (!t.connected) {
    const hadSignal = Array.isArray(t.packet_types_seen) && t.packet_types_seen.length > 0;
    conn.textContent = hadSignal ? "IDLE" : `AWAITING UDP :${udpPort}`;
    conn.className = hadSignal ? "meta-pill warn" : "meta-pill";
  } else if (t.game_paused) {
    conn.textContent = `PAUSED · ${num(t.packets_per_sec).toFixed(0)} Hz`;
    conn.className = "meta-pill warn";
  } else {
    conn.textContent = `LIVE · ${num(t.packets_per_sec).toFixed(0)} Hz`;
    conn.className = "meta-pill live";
  }
  setText("pill-track", t.track_name && t.track_name !== "-" ? `${t.track_name} · ${t.session_type}` : "No Circuit");
  const sc = $("pill-sc");
  sc.textContent = t.safety_car;
  sc.className = t.safety_car === "Normal" ? "meta-pill" : "meta-pill warn";
  const rMaster = payload.features ? payload.features.radio_master : true;
  setText("b-radio", rMaster ? "Radio: ON" : "Radio: OFF");
  $("b-radio").classList.toggle("active", Boolean(rMaster));
  if (payload.engineer) setText("radio-eng-lbl", payload.engineer);

  if (effectiveLayout() === "home") {
    renderHome(payload, t);
  } else {
    renderEnvStrip(t);
    renderAlert(t);
    renderDial(t);
    renderLap(t);
    renderDuel(t);
    renderStrategy(t);
    renderCar(t);
    renderCarSpecs(t);
    pushTraceSample(t);
    drawTelemetryTrace(t);
    renderTower(payload, t);

    setText("v-map-pct", `${t.map_mapped_pct || 0}%`);
    setText("b-map-rot", payload.features?.map_rotate_with_car ? "Car-Up" : "North-Up");
    drawCircuitMap(t, payload.revs);
    renderCorner(t);
  }

  if (inspectedDriverIdx !== null) {
    refreshDriverModalContent();
  }

  const micSt = payload.mic ? String(payload.mic.state || "") : "";
  const micTx = /record|listen/i.test(micSt);
  window.__micTx = micTx;
  syncRadio(payload.radio_log || [], micTx);
  if (payload.mic) {
    syncMicUiState(micSt);
    const db = payload.mic.live_db ?? -96;
    const pct = clamp(((db + 64) / 64) * 100, 0, 100);
    const setFill = $("set-vu-fill");
    if (setFill) {
      setFill.style.width = pct + "%";
      $("set-vu-db").textContent = `${db.toFixed(1)} dB (Peak ${num(payload.mic.peak_db, -96).toFixed(1)})`;
    }
  }
}

/* ---------- always-on env strip (Weather, G-Force, Time) ---------- */
let lastFcSig = "";
function renderEnvStrip(t) {
  setText("env-wx-name", t.weather && t.weather !== "-" ? t.weather : "-");
  setText("env-trk-t", t.track_temp_c ? `${t.track_temp_c}°C` : "-");
  setText("env-air-t", t.air_temp_c ? `${t.air_temp_c}°C` : "-");
  const eta = $("env-rain-eta");
  if (eta) {
    const rf = t.rain_forecast || "No weather data";
    eta.textContent = rf;
    eta.className = "env-fc-pill" + (/rain|storm|wet/i.test(rf) ? " wet" : "");
  }
  const fc = Array.isArray(t.weather_forecast) ? t.weather_forecast.slice(0, 3) : [];
  const fcSig = fc.map((x) => `${x.time_offset_min}:${x.weather}:${x.track_temp_c}`).join("|");
  if (fcSig !== lastFcSig) {
    lastFcSig = fcSig;
    const list = $("env-fc-list");
    if (list) {
      list.innerHTML = fc.map((w) => `<span class="env-fc-chip">+${w.time_offset_min}m ${escHtml(w.weather)} ${w.track_temp_c}°</span>`).join("");
    }
  }

  const glat = num(t.g_lat), glon = num(t.g_lon), gvert = num(t.g_vert);
  setText("env-g-lat", `${glat >= 0 ? "+" : ""}${glat.toFixed(2)}G`);
  setText("env-g-lon", `${glon >= 0 ? "+" : ""}${glon.toFixed(2)}G`);
  setText("env-g-vert", `${gvert >= 0 ? "+" : ""}${gvert.toFixed(2)}G`);
  const gDot = $("g-dot");
  if (gDot) {
    const gx = clamp(glat / 4.5, -1, 1) * 13;
    const gy = clamp(-glon / 4.5, -1, 1) * 13;
    gDot.setAttribute("cx", gx.toFixed(1));
    gDot.setAttribute("cy", gy.toFixed(1));
  }

  const hasLeft = t.session_time_left_fmt && t.session_time_left_fmt !== "-";
  const tVal = hasLeft ? `LEFT ${t.session_time_left_fmt}` : (t.session_elapsed_fmt && t.session_elapsed_fmt !== "-" ? `TIME ${t.session_elapsed_fmt}` : "-");
  setText("env-time-left", tVal);
  setText("env-lap-prog", t.total_laps > 0 ? `${t.current_lap}/${t.total_laps}` : (t.current_lap > 0 ? `${t.current_lap}` : "-"));
}

function renderAlert(t) {
  const bar = $("alert-strip");
  let cls = "", label = "", text = "";
  if (t.puncture_detected) {
    cls = "urgent"; label = "CRITICAL"; text = "PUNCTURE DETECTED. BOX THIS LAP.";
  } else if (t.spotter_status === "Three Wide!") {
    cls = "urgent"; label = "SPOTTER"; text = "THREE WIDE";
  } else if (String(t.hazard_alert || "").startsWith("HAZARD:")) {
    cls = "urgent"; label = "HAZARD"; text = t.hazard_alert;
  } else if (t.fia_flag === "Red") {
    cls = "urgent"; label = "RED FLAG"; text = "Session suspended";
  } else if (t.safety_car === "Safety Car") {
    label = "SAFETY CAR"; text = `Hold delta positive (${fmtSigned(num(t.safety_car_delta_sec), 2)}s)`;
  } else if (t.safety_car === "Virtual Safety Car") {
    label = "VSC"; text = `Stay above delta (${fmtSigned(num(t.safety_car_delta_sec), 2)}s)`;
  } else if (t.fia_flag === "Yellow" || (t.yellow_zones && t.yellow_zones.length > 0)) {
    label = "YELLOW"; text = "Hazard on track, no overtaking";
  } else if (t.spotter_status && t.spotter_status !== "Clear") {
    label = "SPOTTER"; text = t.spotter_status;
  } else if (t.fia_flag === "Blue") {
    cls = "info"; label = "BLUE FLAG"; text = "Let the faster car through";
  }
  if (!label) { bar.classList.add("hidden"); return; }
  bar.className = `alert-bar ${cls}`;
  setText("alert-label", label);
  setText("alert-text", text);
}

function renderDial(t) {
  const maxRpm = (t.max_rpm >= 8000 && t.max_rpm <= 18000) ? t.max_rpm : 13000;
  const idle = (t.idle_rpm >= 2000 && t.idle_rpm < maxRpm - 2000) ? t.idle_rpm : 3200;
  const rpm = num(t.rpm);
  const pct = rpm <= 0 ? 0 : clamp((rpm - idle) / (maxRpm - idle), 0.02, 1);
  const arc = $("rpm-arc");
  arc.setAttribute("stroke-dashoffset", ((1 - pct) * 100).toFixed(2));
  const lights = typeof t.rev_lights_pct === "number" ? t.rev_lights_pct : pct * 100;
  arc.setAttribute("class", "dial-arc" + (t.pit_limiter_active ? " limiter" : lights >= 95 ? " red flash" : lights >= 85 ? " red" : lights >= 65 ? " hi" : lights >= 40 ? " mid" : ""));

  const g = typeof t.gear === "number" ? t.gear : 0;
  setText("g-gear", g === -1 ? "R" : g === 0 ? "N" : g > 0 && g <= 8 ? g : "N");
  setText("g-spd", num(t.speed_kmh));
  setText("g-rpm", rpm);
  $("pedal-thr").style.height = `${clamp(num(t.throttle_pct), 0, 100)}%`;
  $("pedal-brk").style.height = `${clamp(num(t.brake_pct), 0, 100)}%`;

  const drs = $("chip-drs");
  if (t.drs_fault) { drs.textContent = "DRS FAULT"; drs.className = "chip fault"; }
  else if (t.drs_active) { drs.textContent = "DRS OPEN"; drs.className = "chip on"; }
  else if (t.drs_allowed) { drs.textContent = "DRS READY"; drs.className = "chip ready"; }
  else { drs.textContent = "DRS"; drs.className = "chip"; }

  const mode = String(t.ers_mode || "NONE").toUpperCase();
  const ers = $("chip-ers");
  ers.textContent = `ERS ${mode === "-" ? "NONE" : mode} ${Math.round(num(t.ers_percent))}%`;
  ers.className = "chip " + (mode === "OVERTAKE" ? "ovt" : num(t.ers_percent) < 15 ? "warn" : "ers");

  $("chip-lim").className = "chip fault" + (t.pit_limiter_active ? "" : " hidden");
  const sug = t.suggested_gear;
  setText("chip-sugg", sug > 0 && sug <= 8 ? `SUG G${sug}` : "SUG -");
  const sp = t.spotter_status;
  $("spot-l").setAttribute("class", "spot-arc" + (sp === "Three Wide!" || sp === "Car Left" ? " active" : ""));
  $("spot-r").setAttribute("class", "spot-arc" + (sp === "Three Wide!" || sp === "Car Right" ? " active" : ""));
}

function renderLap(t) {
  setText("v-pos", t.position > 0 ? `P${t.position}` : "P-");
  const gd = t.grid_position > 0 && t.position > 0 ? t.grid_position - t.position : 0;
  setText("v-pos-grid", t.grid_position > 0 ? `Grid P${t.grid_position} (${gd >= 0 ? "+" : ""}${gd}) · ${t.active_cars_count || 0} cars` : `${t.active_cars_count || 0} cars`);
  setText("v-lap-num", t.total_laps > 0 ? `${t.current_lap}/${t.total_laps}` : `${t.current_lap}`);
  setText("v-cur-lap", t.current_lap_fmt && t.current_lap_fmt !== "-" ? t.current_lap_fmt : "0:00.000");
  setText("v-last-lap", t.last_lap_fmt && t.last_lap_fmt !== "-" ? t.last_lap_fmt : "-");
  setText("v-best-lap", t.best_lap_fmt && t.best_lap_fmt !== "-" ? t.best_lap_fmt : "-");
  setText("v-sess-fl", t.fastest_lap_fmt && t.fastest_lap_fmt !== "-" ? `${t.fastest_lap_fmt} (${t.fastest_lap_driver})` : "-");
  setText("v-clock", t.session_time_left_fmt && t.session_time_left_fmt !== "-" ? `Left ${t.session_time_left_fmt}` : `Elapsed ${t.session_elapsed_fmt || "-"}`);

  const dv = t.live_delta_sec;
  const dEl = $("v-delta"), dBar = $("delta-bar");
  if (dv !== null && dv !== undefined) {
    dEl.textContent = fmtSigned(dv);
    dEl.className = "delta-val " + (dv <= -0.005 ? "fast" : dv >= 0.005 ? "slow" : "");
    const mag = Math.min(49, (Math.abs(dv) / 2) * 49);
    dBar.className = "delta-fill " + (dv < 0 ? "fast" : "slow");
    dBar.style.left = dv < 0 ? `${50 - mag}%` : "50%";
    dBar.style.width = `${mag}%`;
  } else {
    dEl.textContent = "+0.000"; dEl.className = "delta-val"; dBar.style.width = "0%";
  }
  setText("v-pred-lap", t.predicted_lap_fmt && t.predicted_lap_fmt !== "-" ? `Est ${t.predicted_lap_fmt}` : "Est -");

  const setSec = (n, cur, pb, status) => {
    const ms = cur || pb;
    setText("v-s" + n, ms > 0 ? (ms / 1000).toFixed(3) : "-");
    const cls = status === "purple" ? "purple" : status === "green" ? "pb" : status === "yellow" ? "yellow" : "";
    $("sec-" + n).className = "sec-box" + (cls ? " " + cls : "");
  };
  setSec(1, t.cur_s1_ms, t.pb_s1_ms, t.s1_status);
  setSec(2, t.cur_s2_ms, t.pb_s2_ms, t.s2_status);
  setSec(3, t.cur_s3_ms, t.pb_s3_ms, t.s3_status);

  const note = String(t.overtake_advice && t.overtake_advice !== "-" ? t.overtake_advice : "").toLowerCase();
  const tb = $("v-tac-badge");
  let txt = "PACE", cls = "";
  if (note.includes("hold") || note.includes("do not overtake") || note.includes("no overtake")) { txt = "HOLD"; cls = "hold"; }
  else if (t.drs_active || note.includes("green light") || note.includes("attack")) { txt = t.drs_active ? "DRS OPEN" : "ATTACK"; cls = "attack"; }
  else if (t.drs_allowed) { txt = "DRS"; cls = "drs"; }
  else if (t.gap_behind_sec !== null && t.gap_behind_sec !== undefined && t.gap_behind_sec <= 1.1) { txt = "DEFEND"; cls = "defend"; }
  tb.textContent = txt;
  tb.className = "tac-badge" + (cls ? " " + cls : "");
}

function renderDuel(t) {
  const side = (p, name, gap, tyre, pen, closing, isAhead) => {
    setText(`v-${p}-name`, name && name !== "-" ? name : "-");
    setText(`v-${p}-gap`, gap !== null && gap !== undefined ? `${gap.toFixed(2)}s` : "-");
    setText(`v-${p}-meta`, tyre && tyre !== "-" ? `${tyre}${pen ? ` · +${pen}s` : ""}` : "");
    const tr = $(`v-${p}-trend`);
    let txt = "", cls = "";
    if (gap !== null && gap !== undefined && Math.abs(closing || 0) >= 0.15) {
      if (isAhead) { txt = closing > 0 ? `▼ ${closing.toFixed(2)}s/lap closing` : `▲ ${Math.abs(closing).toFixed(2)}s/lap`; cls = closing > 0 ? "closing" : ""; }
      else { txt = closing < 0 ? "▼ closing" : "▲ pulling away"; cls = closing < 0 ? "threat" : "closing"; }
    } else if (gap !== null && gap !== undefined && gap <= 1.0) {
      txt = isAhead ? "IN DRS RANGE" : "DRS THREAT"; cls = isAhead ? "closing" : "threat";
    }
    tr.textContent = txt;
    tr.className = "duel-trend" + (cls ? " " + cls : "");
  };
  side("ahead", t.rival_ahead_name, t.gap_ahead_sec, t.rival_ahead_tyre, t.rival_ahead_penalties, t.closing_ahead_sps, true);
  side("behind", t.rival_behind_name, t.gap_behind_sec, t.rival_behind_tyre, t.rival_behind_penalties, t.closing_behind_sps, false);
}

function renderStrategy(t) {
  const big = $("v-pit-window-big");
  let txt;
  const box = t.puncture_detected || String(t.pit_window_advice || "").includes("BOX");
  if (box) txt = "BOX NOW";
  else if (!t.is_race_session) txt = t.session_time_left_fmt && t.session_time_left_fmt !== "-" ? t.session_time_left_fmt : (t.session_type || "SESSION");
  else if (t.est_tyre_laps_left !== null && t.est_tyre_laps_left !== undefined && t.total_laps > 0) {
    const target = Math.min(Math.max(1, t.total_laps - 1), (t.current_lap || 1) + Math.max(1, Math.round(t.est_tyre_laps_left)));
    const end = Math.min(Math.max(target, t.total_laps - 1), target + 3);
    txt = t.est_tyre_laps_left >= (t.total_laps - t.current_lap + 1) ? "NO STOP" : `L${target}-${end}`;
  } else txt = "STAY OUT";
  big.textContent = txt;
  big.className = box ? "box" : "";
  const adv = t.next_compound_advice;
  const pitLossTxt = t.connected && t.is_race_session
    ? `Loss ~${(t.safety_car === "Safety Car" || t.safety_car === "Virtual Safety Car") ? "12.5" : "21.5"}s`
    : "-";
  setText("v-pit-target-comp", adv && adv !== "-" ? `Next: ${adv}` : pitLossTxt);

  const kg = num(t.fuel_in_tank_kg);
  const margin = num(t.fuel_remaining_laps);
  setText("v-fuel-big", `${kg.toFixed(1)} kg`);
  setText("v-fuel-unit", `${margin >= 0 ? "+" : ""}${margin.toFixed(2)} laps`);
  const cap = t.fuel_capacity_kg > 5 ? t.fuel_capacity_kg : 110;
  const mf = $("meter-fuel");
  mf.style.width = `${clamp((kg / cap) * 100, 0, 100)}%`;
  mf.className = margin < -0.3 ? "low" : "";

  const ers = clamp(num(t.ers_percent), 0, 100);
  setText("v-ers-pct", `${Math.round(ers)}%`);
  const mode = String(t.ers_mode || "").toUpperCase();
  setText("v-ers-mode", mode && mode !== "-" ? mode : "");
  setText("v-ers-mj", `${num(t.ers_deployed_this_lap_mj).toFixed(2)} / 4.00 MJ`);
  const me = $("meter-ers");
  me.style.width = `${ers}%`;
  me.className = mode === "OVERTAKE" ? "ovt" : ers < 15 ? "low" : "";

  setText("rejoin-pill", t.pit_rejoin_advice && t.pit_rejoin_advice !== "-" ? t.pit_rejoin_advice : "-");
}

/* ---------- CAR: 16+ subsystems & clickable SVG ---------- */
function buildCarSubsystems(t) {
  const cs = t.car_setup || {};
  const flw = num(t.front_left_wing_dmg), frw = num(t.front_right_wing_dmg), rw = num(t.rear_wing_dmg);
  const eng = num(t.engine_dmg), gbx = num(t.gearbox_dmg);
  const noseDmg = Math.max(flw, frw);
  const brk = t.brakes_temp || [0, 0, 0, 0];
  const maxBrk = Math.max(...brk);
  const susp = t.suspension_pos || [0, 0, 0, 0];
  const wDmg = t.tyres_damage || [0, 0, 0, 0];
  const wWear = t.tyres_wear || [0, 0, 0, 0];
  const inT = t.tyres_inner_temp || [0, 0, 0, 0];
  const psi = t.tyres_pressure || [0, 0, 0, 0];
  const clsDmg = (v) => v >= 35 ? "crit" : v >= 10 ? "warn" : "ok";
  const clsBrk = (v) => v >= 850 ? "crit" : v >= 650 ? "warn" : "ok";

  return [
    { id: "flw", name: "Front Wing L", val: `${flw}% dmg`, cls: clsDmg(flw), detail: `Left Front Wing damage ${flw}%${cs.has_setup ? ` | Setup wing ${cs.front_wing}` : ""}` },
    { id: "frw", name: "Front Wing R", val: `${frw}% dmg`, cls: clsDmg(frw), detail: `Right Front Wing damage ${frw}%${cs.has_setup ? ` | Setup wing ${cs.front_wing}` : ""}` },
    { id: "nose", name: "Nose & Aero", val: `${noseDmg}% dmg`, cls: clsDmg(noseDmg), detail: `Nose cone peak ${noseDmg}% | Front Wing ${cs.has_setup ? cs.front_wing : "-"} / Rear ${cs.has_setup ? cs.rear_wing : "-"}` },
    { id: "rw", name: "Rear Wing", val: `${rw}% dmg`, cls: clsDmg(rw), detail: `Rear Wing damage ${rw}%${cs.has_setup ? ` | Wing angle ${cs.rear_wing}` : ""}` },
    { id: "drs", name: "DRS Actuator", val: t.drs_fault ? "FAULT" : t.drs_active ? "OPEN" : t.drs_allowed ? "READY" : "IDLE", cls: t.drs_fault ? "crit" : t.drs_active ? "ok" : "info", detail: `DRS ${t.drs_fault ? "Mechanical Fault" : t.drs_active ? "Flap Open" : t.drs_allowed ? "Ready in zone" : "Closed"} | Activation ${num(t.drs_distance_m)}m` },
    { id: "engine", name: "ICE Engine", val: `${eng}% dmg`, cls: clsDmg(eng), detail: `Power Unit wear ${eng}% | ${num(t.rpm)} RPM (Max ${num(t.max_rpm)})` },
    { id: "cooling", name: "Cooling / Temp", val: `${num(t.engine_temp_c)}°C`, cls: num(t.engine_temp_c) >= 122 ? "crit" : num(t.engine_temp_c) >= 112 ? "warn" : "ok", detail: `Engine temp ${num(t.engine_temp_c)}°C | Air ${num(t.air_temp_c)}°C | Track ${num(t.track_temp_c)}°C` },
    { id: "ers", name: "ERS / MGU-K+H", val: `${Math.round(num(t.ers_percent))}%`, cls: num(t.ers_percent) < 15 ? "warn" : "info", detail: `ERS ${Math.round(num(t.ers_percent))}% (${t.ers_mode}) | Deploy ${num(t.ers_deployed_this_lap_mj).toFixed(2)}MJ | MGU-K ${num(t.ers_harvested_mguk_mj).toFixed(2)}MJ / MGU-H ${num(t.ers_harvested_mguh_mj).toFixed(2)}MJ` },
    { id: "gearbox", name: "Gearbox", val: `${gbx}% dmg`, cls: clsDmg(gbx), detail: `Gearbox wear ${gbx}% | Gear ${t.gear === -1 ? "R" : t.gear === 0 ? "N" : t.gear}/${num(t.max_gears, 8)} | On-Diff ${cs.has_setup ? cs.on_throttle_diff_pct + "%" : "-"}` },
    { id: "fuel", name: "Fuel Cell", val: `${num(t.fuel_in_tank_kg).toFixed(1)}kg`, cls: num(t.fuel_remaining_laps) < -0.3 ? "crit" : "ok", detail: `Fuel ${num(t.fuel_in_tank_kg).toFixed(2)}/${num(t.fuel_capacity_kg).toFixed(1)}kg (${num(t.fuel_remaining_laps) >= 0 ? "+" : ""}${num(t.fuel_remaining_laps).toFixed(2)} laps) | Mix: ${t.fuel_mix}` },
    { id: "fsusp", name: "Front Susp", val: `${susp[2].toFixed(1)} / ${susp[3].toFixed(1)}`, cls: "info", detail: `Front Suspension FL ${susp[2].toFixed(1)} / FR ${susp[3].toFixed(1)} | Steer ${num(t.steer_pct)}% | Susp ${cs.has_setup ? cs.front_suspension : "-"} ARB ${cs.has_setup ? cs.front_arb : "-"} RH ${cs.has_setup ? cs.front_ride_height : "-"}` },
    { id: "rsusp", name: "Rear Susp", val: `${susp[0].toFixed(1)} / ${susp[1].toFixed(1)}`, cls: "info", detail: `Rear Suspension RL ${susp[0].toFixed(1)} / RR ${susp[1].toFixed(1)} | Susp ${cs.has_setup ? cs.rear_suspension : "-"} ARB ${cs.has_setup ? cs.rear_arb : "-"} RH ${cs.has_setup ? cs.rear_ride_height : "-"}` },
    { id: "diff", name: "Diff & Ride", val: cs.has_setup ? `${cs.on_throttle_diff_pct}/${cs.off_throttle_diff_pct}%` : `BB ${num(t.brake_bias_pct)}%`, cls: "info", detail: `On-Throttle Diff ${cs.has_setup ? cs.on_throttle_diff_pct + "%" : "-"} | Off-Throttle ${cs.has_setup ? cs.off_throttle_diff_pct + "%" : "-"} | Ballast ${cs.has_setup ? cs.ballast : "-"}` },
    { id: "brk_fl", name: "Brake FL", val: `${brk[2]}°C`, cls: clsBrk(brk[2]), detail: `Front Left Carbon Brake ${brk[2]}°C | Bias ${num(t.brake_bias_pct)}% | Pressure ${cs.has_setup ? cs.brake_pressure_pct + "%" : "-"}` },
    { id: "brk_fr", name: "Brake FR", val: `${brk[3]}°C`, cls: clsBrk(brk[3]), detail: `Front Right Carbon Brake ${brk[3]}°C | Bias ${num(t.brake_bias_pct)}% | Max Brake ${maxBrk}°C` },
    { id: "brk_rl", name: "Brake RL", val: `${brk[0]}°C`, cls: clsBrk(brk[0]), detail: `Rear Left Carbon Brake ${brk[0]}°C | Lockup ${t.wheel_lockups?.[0] ? "YES" : "NO"}` },
    { id: "brk_rr", name: "Brake RR", val: `${brk[1]}°C`, cls: clsBrk(brk[1]), detail: `Rear Right Carbon Brake ${brk[1]}°C | Lockup ${t.wheel_lockups?.[1] ? "YES" : "NO"}` },
    { id: "tyre_fl", name: "Tyre FL", val: `${Math.round(wWear[2])}% / ${wDmg[2]}%d`, cls: clsDmg(Math.max(wWear[2], wDmg[2])), detail: `FL Tyre Wear ${wWear[2].toFixed(1)}% | Carcass Dmg ${wDmg[2]}% | Core ${inT[2]}°C | ${psi[2].toFixed(1)} PSI` },
    { id: "tyre_fr", name: "Tyre FR", val: `${Math.round(wWear[3])}% / ${wDmg[3]}%d`, cls: clsDmg(Math.max(wWear[3], wDmg[3])), detail: `FR Tyre Wear ${wWear[3].toFixed(1)}% | Carcass Dmg ${wDmg[3]}% | Core ${inT[3]}°C | ${psi[3].toFixed(1)} PSI` },
    { id: "tyre_rl", name: "Tyre RL", val: `${Math.round(wWear[0])}% / ${wDmg[0]}%d`, cls: clsDmg(Math.max(wWear[0], wDmg[0])), detail: `RL Tyre Wear ${wWear[0].toFixed(1)}% | Carcass Dmg ${wDmg[0]}% | Core ${inT[0]}°C | ${psi[0].toFixed(1)} PSI` },
    { id: "tyre_rr", name: "Tyre RR", val: `${Math.round(wWear[1])}% / ${wDmg[1]}%d`, cls: clsDmg(Math.max(wWear[1], wDmg[1])), detail: `RR Tyre Wear ${wWear[1].toFixed(1)}% | Carcass Dmg ${wDmg[1]}% | Core ${inT[1]}°C | ${psi[1].toFixed(1)} PSI` },
  ];
}

let lastPartsSig = "";
function renderCar(t) {
  const keys = ["rl", "rr", "fl", "fr"];
  const code = t.tyre_code || "";
  const cc = COMP_COLOR[code] || "#64748b";
  keys.forEach((k, i) => {
    const wear = Math.round(num(t.tyres_wear?.[i]));
    const dmg = num(t.tyres_damage?.[i]);
    const inT = num(t.tyres_inner_temp?.[i]);
    const surf = num(t.tyres_surface_temp?.[i]);
    const psi = num(t.tyres_pressure?.[i]);
    const brk = num(t.brakes_temp?.[i]);
    const spdMs = num(t.wheel_speed_ms?.[i]);
    const surfName = (t.connected && t.surface_names && t.surface_names[i]) ? t.surface_names[i] : "-";
    const lock = Boolean(t.wheel_lockups?.[i]);
    const spin = Boolean(t.wheel_spins?.[i]);

    $("pod-" + k).className = "tcard" + (lock ? " lockup" : spin ? " spin" : "");
    const dot = $("c-" + k);
    dot.className = "tc-dot " + code;
    dot.style.borderColor = cc;
    const w = $("w-" + k);
    w.textContent = dmg >= 60 ? "PUNCT" : lock ? "LOCK" : spin ? "SPIN" : `${wear}%`;
    w.style.color = dmg >= 60 || lock ? "#ef4444" : spin ? "#f59e0b" : wearColor(wear);
    const te = $("t-" + k);
    te.textContent = inT > 0 ? `${inT}°C${surf > 0 ? ` / ${surf}°` : ""}` : "-°C";
    te.style.color = tyreTempColor(inT);
    setText("p-" + k, psi > 0 ? `${psi.toFixed(1)} psi${dmg > 0 ? ` · ${dmg}% dmg` : ""}` : "- psi");
    const be = $("b-" + k);
    be.textContent = brk > 0 ? `BRK ${brk}°C` : "BRK -";
    be.style.color = brk > 0 ? brakeColor(brk) : "var(--muted)";
    setText("x-" + k, `${Math.round(spdMs * 3.6)} km/h · ${surfName}`);
    const bar = $("wb-" + k);
    bar.style.width = `${clamp(100 - wear, 0, 100)}%`;
    bar.style.background = wearColor(wear);

    const tyre = $("svg-t-" + k);
    tyre.style.fill = "#181a16";
    tyre.style.stroke = lock ? "#ef4444" : dmg >= 30 ? "#f59e0b" : cc;
    tyre.style.strokeWidth = "4.5";
    const tlbl = $("svg-c-" + k);
    if (tlbl) { tlbl.textContent = code || "-"; tlbl.style.fill = cc; }
    const brkEl = $("svg-brk-" + k);
    if (brkEl) brkEl.style.fill = brakeColor(brk);
    $("svg-w-" + k).setAttribute("height", String((clamp(wear, 0, 100) / 100) * TYRE_H[k]));
  });

  const flw = num(t.front_left_wing_dmg), frw = num(t.front_right_wing_dmg), rw = num(t.rear_wing_dmg);
  const eng = num(t.engine_dmg), gbx = num(t.gearbox_dmg);
  $("svg-flw").style.fill = dmgColor(flw);
  $("svg-frw").style.fill = dmgColor(frw);
  $("svg-nose").style.fill = dmgColor(Math.max(flw, frw));
  $("svg-rw").style.fill = dmgColor(rw);
  $("svg-eng").style.fill = dmgColor(eng);
  $("svg-gbx").style.fill = dmgColor(gbx);
  const coolColor = num(t.engine_temp_c) >= 122 ? "#e10600" : num(t.engine_temp_c) >= 112 ? "#f59e0b" : "#1e3a5f";
  $("svg-cool-l").style.fill = coolColor;
  $("svg-cool-r").style.fill = coolColor;
  const ersColor = num(t.ers_percent) < 15 ? "#f59e0b" : "#0ea5e9";
  $("svg-ers").style.fill = ersColor;
  $("svg-mgu").style.fill = ersColor;
  $("svg-fuel").style.fill = num(t.fuel_remaining_laps) < -0.3 ? "#e10600" : "#1f3d2b";
  $("svg-diff").style.fill = dmgColor(Math.round(rw * 0.5));
  $("svg-drs-flap").setAttribute("class", "drs-flap clickable-part" + (t.drs_active ? " open" : t.drs_fault ? " fault" : ""));

  setText("car-comp-pill", `${t.tyre_compound && t.tyre_compound !== "-" ? t.tyre_compound : "-"} · ${num(t.tyre_age_laps)}L`);
  const bbStr = t.brake_bias_pct > 0 ? `${num(t.brake_bias_pct)}%` : "-";
  setText("car-engine-txt", `BB ${bbStr} · FW ${flw}/${frw}% · RW ${rw}% · ENG ${eng}%${t.engine_temp_c ? ` ${t.engine_temp_c}°C` : ""} · GBX ${gbx}%`);

  if (effectiveLayout() === "car") {
    const parts = buildCarSubsystems(t);
    const active = parts.find((p) => p.id === selectedCarPart) || parts[0];
    setText("car-part-focus", `${active.name.toUpperCase()}: ${active.detail}`);
    const sig = parts.map((p) => `${p.id}:${p.val}:${p.id === selectedCarPart ? 1 : 0}`).join("|");
    if (sig !== lastPartsSig) {
      lastPartsSig = sig;
      const grid = $("car-parts-grid");
      if (grid) {
        grid.innerHTML = parts.map((p) => `
          <div class="cp-item${p.id === selectedCarPart ? " selected" : ""}" data-part="${p.id}" tabindex="0" role="button">
            <div class="cp-top"><span>${escHtml(p.name)}</span></div>
            <div class="cp-val ${p.cls}">${escHtml(p.val)}</div>
          </div>
        `).join("");
      }
    }
    document.querySelectorAll("#f1-car-svg .clickable-part").forEach((el) => {
      el.classList.toggle("selected", el.getAttribute("data-part") === selectedCarPart);
    });
  }
}

function selectCarPart(partId) {
  if (!partId) return;
  selectedCarPart = partId;
  lastPartsSig = "";
  if (latestState?.telemetry) renderCar(latestState.telemetry);
}

$("f1-car-svg")?.addEventListener("click", (e) => {
  const el = e.target.closest(".clickable-part[data-part]");
  if (el) selectCarPart(el.getAttribute("data-part"));
});
$("f1-car-svg")?.addEventListener("keydown", (e) => {
  if (e.key !== "Enter" && e.key !== " ") return;
  const el = e.target.closest(".clickable-part[data-part]");
  if (el) { e.preventDefault(); selectCarPart(el.getAttribute("data-part")); }
});
$("car-parts-grid")?.addEventListener("click", (e) => {
  const el = e.target.closest(".cp-item[data-part]");
  if (el) selectCarPart(el.getAttribute("data-part"));
});
$("car-parts-grid")?.addEventListener("keydown", (e) => {
  if (e.key !== "Enter" && e.key !== " ") return;
  const el = e.target.closest(".cp-item[data-part]");
  if (el) { e.preventDefault(); selectCarPart(el.getAttribute("data-part")); }
});

function renderCarSpecs(t) {
  if (effectiveLayout() !== "car") return;
  const cs = t.car_setup || {};
  setText("cs-setup-badge", cs.has_setup ? "SETUP: LIVE" : "SETUP: PARTIAL");

  const mkRows = (pairs) => pairs.map(([k, v]) => `<div class="cs-row"><span>${escHtml(k)}</span><b>${escHtml(v)}</b></div>`).join("");
  const gStr = t.gear === -1 ? "R" : t.gear === 0 ? "N" : `G${t.gear}`;
  const sgStr = t.suggested_gear > 0 ? `G${t.suggested_gear}` : "-";

  $("cs-powertrain").innerHTML = mkRows([
    ["Speed / RPM", `${num(t.speed_kmh)} km/h · ${num(t.rpm)} RPM`],
    ["Idle / Max RPM", `${num(t.idle_rpm)} / ${num(t.max_rpm)}`],
    ["Gear / Sugg", `${gStr} / ${num(t.max_gears, 8)} (Sugg ${sgStr})`],
    ["Throttle / Brake", `${num(t.throttle_pct)}% / ${num(t.brake_pct)}%`],
    ["Clutch / Steer", `${num(t.clutch_pct)}% / ${num(t.steer_pct)}%`],
    ["TC / ABS / Lim", `TC ${num(t.tc_level)} · ABS ${t.abs_active ? "ON" : "OFF"} · ${t.pit_limiter_active ? "LIM" : "OPEN"}`],
    ["Engine Temp", `${num(t.engine_temp_c)}°C (${num(t.engine_dmg)}% dmg)`],
  ]);

  $("cs-ers-fuel").innerHTML = mkRows([
    ["Fuel Tank", `${num(t.fuel_in_tank_kg).toFixed(2)} / ${num(t.fuel_capacity_kg).toFixed(1)} kg`],
    ["Fuel Margin", `${num(t.fuel_remaining_laps) >= 0 ? "+" : ""}${num(t.fuel_remaining_laps).toFixed(2)} laps (${t.fuel_mix})`],
    ["Burn / Lap", t.fuel_burn_per_lap_kg ? `${t.fuel_burn_per_lap_kg.toFixed(2)} kg/lap` : "Measuring..."],
    ["ERS Store", `${Math.round(num(t.ers_percent))}% (${t.ers_mode})`],
    ["ERS Deploy", `${num(t.ers_deployed_this_lap_mj).toFixed(2)} / 4.00 MJ (Left ${num(t.ers_lap_allowance_left_mj).toFixed(2)}MJ)`],
    ["MGU-K / MGU-H", `${num(t.ers_harvested_mguk_mj).toFixed(2)} / ${num(t.ers_harvested_mguh_mj).toFixed(2)} MJ`],
  ]);

  const sp = t.suspension_pos || [0, 0, 0, 0];
  const sv = t.suspension_vel || [0, 0, 0, 0];
  const sl = t.wheel_slip || [0, 0, 0, 0];
  $("cs-motion").innerHTML = mkRows([
    ["G-Force L/Lon/V", `${num(t.g_lat).toFixed(2)} / ${num(t.g_lon).toFixed(2)} / ${num(t.g_vert).toFixed(2)} G`],
    ["Pitch / Roll / Yaw", `${num(t.pitch).toFixed(2)} / ${num(t.roll).toFixed(2)} / ${num(t.yaw).toFixed(2)} rad`],
    ["Front Wheel Ang", `${(num(t.front_wheels_angle_rad) * 57.2958).toFixed(1)}°`],
    ["Susp Pos (RL/RR/FL/FR)", `${sp[0].toFixed(1)} / ${sp[1].toFixed(1)} / ${sp[2].toFixed(1)} / ${sp[3].toFixed(1)}`],
    ["Susp Vel (RL/RR/FL/FR)", `${sv[0].toFixed(1)} / ${sv[1].toFixed(1)} / ${sv[2].toFixed(1)} / ${sv[3].toFixed(1)}`],
    ["Wheel Slip", `${sl[0].toFixed(2)} / ${sl[1].toFixed(2)} / ${sl[2].toFixed(2)} / ${sl[3].toFixed(2)}`],
  ]);

  $("cs-setup").innerHTML = cs.has_setup ? mkRows([
    ["Aero Wing F / R", `${cs.front_wing} / ${cs.rear_wing}`],
    ["Diff On / Off", `${cs.on_throttle_diff_pct}% / ${cs.off_throttle_diff_pct}%`],
    ["Camber F / R", `${cs.front_camber.toFixed(2)}° / ${cs.rear_camber.toFixed(2)}°`],
    ["Toe F / R", `${cs.front_toe.toFixed(2)}° / ${cs.rear_toe.toFixed(2)}°`],
    ["Susp / ARB F-R", `${cs.front_suspension}-${cs.rear_suspension} / ${cs.front_arb}-${cs.rear_arb}`],
    ["Ride Height F / R", `${cs.front_ride_height} / ${cs.rear_ride_height}`],
    ["Brakes / Ballast", `${cs.brake_pressure_pct}% Press · ${num(t.brake_bias_pct)}% Bias · Bal ${cs.ballast}`],
  ]) : mkRows([
    ["Active Brake Bias", `${num(t.brake_bias_pct)}%`],
    ["Setup Packet", "Drive out on track or open Setup in-game to populate"],
  ]);

  const prog = t.programme || {};
  const aero = prog.aero || {};
  const te = prog.tyre_endurance || {};
  const fa = prog.fuel_analysis || {};
  setText("cs-aero-verdict", aero.verdict || "Collecting Data");
  setText("cs-aero-advice", aero.wing_advice || "Drive flying corners to evaluate wing balance");
  setText("cs-prog-wear", t.wear_per_lap_pct > 0.05 ? `${t.wear_per_lap_pct.toFixed(1)}%/L` : "-");
  setText("cs-prog-fuel", fa.avg_burn_per_lap_kg ? `${fa.avg_burn_per_lap_kg.toFixed(2)} kg` : "-");
}

/* ---------- Live HiDPI telemetry trace (Speed / Throttle / Brake) ---------- */
const traceBuf = [];
const TRACE_MAX = 140;

function pushTraceSample(t) {
  if (!t || !t.connected) return;
  traceBuf.push({
    spd: clamp(num(t.speed_kmh) / 360, 0, 1),
    thr: clamp(num(t.throttle_pct) / 100, 0, 1),
    brk: clamp(num(t.brake_pct) / 100, 0, 1),
  });
  while (traceBuf.length > TRACE_MAX) traceBuf.shift();
}

function drawTelemetryTrace(t) {
  if (effectiveLayout() !== "car") return;
  const c = $("tel-trace");
  if (!c) return;
  const cw = Math.max(80, c.clientWidth || 320);
  const ch = Math.max(40, c.clientHeight || 64);
  const dpr = clamp(window.devicePixelRatio || 1, 1, 2.5);
  const pw = Math.round(cw * dpr);
  const ph = Math.round(ch * dpr);
  if (c.width !== pw || c.height !== ph) {
    c.width = pw;
    c.height = ph;
  }
  const ctx = c.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, cw, ch);

  ctx.strokeStyle = "rgba(255,255,255,0.06)";
  ctx.lineWidth = 1;
  [0.25, 0.5, 0.75].forEach((f) => {
    const y = Math.round(ch * f) + 0.5;
    ctx.beginPath();
    ctx.moveTo(0, y);
    ctx.lineTo(cw, y);
    ctx.stroke();
  });

  if (!traceBuf.length) {
    ctx.fillStyle = "#7d837a";
    ctx.font = "10.5px monospace";
    ctx.textAlign = "center";
    ctx.fillText(t && t.connected ? "Collecting telemetry samples..." : "Awaiting live telemetry...", cw / 2, ch / 2 + 3);
    return;
  }

  const drawSeries = (key, color) => {
    ctx.beginPath();
    traceBuf.forEach((pt, idx) => {
      const x = (idx / Math.max(1, TRACE_MAX - 1)) * cw;
      const y = ch - 3 - pt[key] * (ch - 6);
      if (idx === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    });
    ctx.strokeStyle = color;
    ctx.lineWidth = 1.6;
    ctx.lineJoin = "round";
    ctx.stroke();
  };
  drawSeries("spd", "#38bdf8");
  drawSeries("thr", "#22c55e");
  drawSeries("brk", "#ef4444");
}

/* ---------- CSV export & non-blocking update check ---------- */
$("b-export-hist")?.addEventListener("click", () => {
  const kind = encodeURIComponent(activeHistKind || "laps");
  window.location.href = `/history/export?kind=${kind}`;
});

setTimeout(() => {
  fetch("/update-check")
    .then((r) => (r.ok ? r.json() : null))
    .then((info) => {
      if (info && info.update_available && info.latest) {
        const pill = $("update-pill");
        if (pill) {
          pill.textContent = `UPDATE v${info.latest}`;
          pill.href = info.url || "https://github.com/gilank-dev/F1-2020-PitWall/releases";
          pill.classList.remove("hidden");
        }
        const hNote = $("h-update-note");
        if (hNote) {
          const url = escHtml(info.url || "https://github.com/gilank-dev/F1-2020-PitWall/releases");
          hNote.innerHTML = `New release available: <a href="${url}" target="_blank" rel="noopener">v${escHtml(info.latest)}</a>`;
          hNote.classList.remove("hidden");
        }
      }
    })
    .catch(() => {});
}, 2500);

/* ---------- HOME SCREEN & SESSION PROGRAMMES ---------- */
let homeSessionMode = (() => {
  const s = localStorage.getItem("f1_home_smode");
  return ["practice", "qualifying", "race"].includes(s) ? s : "practice";
})();
let homeModeAutoSync = localStorage.getItem("f1_home_msync") !== "0";
let homePracProg = (() => {
  const p = localStorage.getItem("f1_home_prac");
  return ["aero", "tyre", "fuel", "stint"].includes(p) ? p : "aero";
})();
let lastStintSig = "";
let homeLanUrl = "";
let homeStaticLoadedAt = 0;

function syncHomeTabsUi() {
  document.querySelectorAll(".hm-btn[data-smode]").forEach((b) => {
    const act = b.dataset.smode === homeSessionMode;
    b.classList.toggle("active", act);
    b.setAttribute("aria-selected", String(act));
  });
  document.querySelectorAll(".h-mode-pane").forEach((p) => p.classList.remove("active"));
  $("hp-" + homeSessionMode)?.classList.add("active");
  $("h-prac-tabs-wrap")?.classList.toggle("hidden", homeSessionMode !== "practice");

  document.querySelectorAll(".hp-btn[data-prog]").forEach((b) => {
    const act = b.dataset.prog === homePracProg;
    b.classList.toggle("active", act);
    b.setAttribute("aria-selected", String(act));
  });
  document.querySelectorAll(".h-prac-pane").forEach((p) => p.classList.remove("active"));
  $("hp-prac-" + homePracProg)?.classList.add("active");

  if ($("h-auto-enter")) $("h-auto-enter").checked = autoEnterHud;
  if ($("h-mode-sync")) $("h-mode-sync").checked = homeModeAutoSync;
}

function setBalanceBar(barId, valId, score) {
  const bar = $(barId);
  const val = $(valId);
  const s = clamp(num(score), -100, 100);
  if (val) val.textContent = `${s > 0 ? "+" : ""}${s.toFixed(1)}`;
  if (!bar) return;
  const pct = Math.abs(s) * 0.5;
  bar.classList.remove("under", "over");
  if (s <= -6) {
    bar.classList.add("under");
    bar.style.left = `${50 - pct}%`;
    bar.style.width = `${pct}%`;
  } else if (s >= 6) {
    bar.classList.add("over");
    bar.style.left = "50%";
    bar.style.width = `${pct}%`;
  } else {
    bar.style.left = "48%";
    bar.style.width = "4%";
  }
}

function renderHome(payload, t) {
  const udpPort = payload.config?.udp_port ?? 20777;
  setText("h-udp-port", udpPort);
  const hStatus = $("h-udp-status");
  if (hStatus) {
    if (!t.connected) {
      hStatus.textContent = `AWAITING UDP :${udpPort}`;
      hStatus.className = "meta-pill";
    } else if (t.game_paused) {
      hStatus.textContent = `PAUSED · ${num(t.packets_per_sec).toFixed(0)} Hz`;
      hStatus.className = "meta-pill warn";
    } else {
      hStatus.textContent = `LIVE · ${t.track_name} · ${t.session_type}`;
      hStatus.className = "meta-pill live";
    }
  }
  $("h-udp-guide")?.classList.toggle("live-ok", Boolean(t.connected));
  if (t.connected || t.track_name !== "-") {
    const drv = t.player_name && t.player_name !== "-" ? t.player_name : "Driver";
    const tm = t.player_team && t.player_team !== "-" ? ` (${t.player_team})` : "";
    const trk = t.track_name && t.track_name !== "-" ? `${t.track_name} · ${t.session_type}` : "Waiting for circuit";
    setText("h-driver-line", `${drv}${tm} · ${trk} · Tyre ${t.tyre_compound} (${t.tyre_age_laps}L)`);
  } else {
    setText("h-driver-line", `Waiting for F1 2020 telemetry packets on UDP port ${udpPort}.`);
  }

  const enterBtn = $("h-enter-hud");
  if (enterBtn) {
    const tgt = resolvedHudTarget();
    const lbl = tgt.charAt(0).toUpperCase() + tgt.slice(1);
    enterBtn.textContent = t.connected ? `Resume ${lbl} HUD` : `Open ${lbl} HUD`;
  }

  if (homeModeAutoSync && t.connected && t.session_type && t.session_type !== "-") {
    const st = t.session_type.toLowerCase();
    const mapped = st.includes("race")
      ? "race"
      : (st.includes("q1") || st.includes("q2") || st.includes("q3") || st.includes("quali"))
        ? "qualifying"
        : "practice";
    if (mapped !== homeSessionMode) {
      homeSessionMode = mapped;
      localStorage.setItem("f1_home_smode", homeSessionMode);
    }
  }
  syncHomeTabsUi();

  const prog = t.programme || {};
  // 1. Practice: Aero Balance
  const aero = prog.aero || {};
  const cs = t.car_setup || {};
  const vEl = $("h-aero-verdict");
  const verdict = aero.verdict || "Collecting Data";
  if (vEl) {
    vEl.textContent = verdict;
    const vl = verdict.toLowerCase();
    vEl.className = "hs-title" + (vl.includes("understeer") ? " understeer" : (vl.includes("oversteer") || vl.includes("damaged")) ? " oversteer" : vl.includes("balanced") ? " balanced" : "");
  }
  setText("h-aero-fw", cs.has_setup ? cs.front_wing : "-");
  setText("h-aero-rw", cs.has_setup ? cs.rear_wing : "-");
  setText("h-aero-spd", aero.straight_max_kmh > 0 ? `${aero.straight_max_kmh} km/h` : "-");
  setText("h-aero-drs", aero.drs_max_kmh > 0 ? `${aero.drs_max_kmh} km/h` : "-");
  setText("h-aero-samples", `HS ${num(aero.high_speed_samples)} / LS ${num(aero.low_speed_samples)}`);
  setBalanceBar("h-hs-bar", "h-hs-val", aero.high_speed_balance);
  setBalanceBar("h-ls-bar", "h-ls-val", aero.low_speed_balance);
  setText("h-aero-advice", aero.wing_advice || "Drive flying corners (HS >=165 km/h & LS <165 km/h) to evaluate wing balance.");

  // 2. Practice: Tyre Endurance
  const te = prog.tyre_endurance || {};
  const wr = te.wheel_wear_per_lap || [0, 0, 0, 0];
  setText("h-tyre-proj", te.projected_stint_laps ? `Projected Stint Life: ~${te.projected_stint_laps.toFixed(1)} Laps` : "Awaiting Lap Wear");
  setText("h-tyre-comp", t.tyre_compound || "-");
  setText("h-tyre-window", te.temp_window_status || "-");
  setText("h-tyre-f-rate", te.front_wear_per_lap > 0 ? `${te.front_wear_per_lap.toFixed(2)}%/L` : "-");
  setText("h-tyre-r-rate", te.rear_wear_per_lap > 0 ? `${te.rear_wear_per_lap.toFixed(2)}%/L` : "-");
  setText("h-tw-fl", wr[2] > 0 ? `${wr[2].toFixed(2)}%/L` : "-");
  setText("h-tw-fr", wr[3] > 0 ? `${wr[3].toFixed(2)}%/L` : "-");
  setText("h-tw-rl", wr[0] > 0 ? `${wr[0].toFixed(2)}%/L` : "-");
  setText("h-tw-rr", wr[1] > 0 ? `${wr[1].toFixed(2)}%/L` : "-");
  setText("h-tyre-advice", te.endurance_advice || "Complete 1 flying lap to measure per-tyre wear rate.");

  // 3. Practice: Fuel / Lap
  const fa = prog.fuel_analysis || {};
  setText("h-fuel-avg-title", fa.avg_burn_per_lap_kg ? `Average Burn: ${fa.avg_burn_per_lap_kg.toFixed(2)} kg/lap` : "Awaiting Full Lap");
  setText("h-fuel-mix", t.fuel_mix || "-");
  setText("h-fuel-last", fa.last_lap_burn_kg ? `${fa.last_lap_burn_kg.toFixed(2)} kg` : "-");
  setText("h-fuel-minmax", (fa.min_burn_kg && fa.max_burn_kg) ? `${fa.min_burn_kg.toFixed(2)} / ${fa.max_burn_kg.toFixed(2)} kg` : "-");
  setText("h-fuel-avg", fa.avg_burn_per_lap_kg ? `${fa.avg_burn_per_lap_kg.toFixed(2)} kg/L` : "-");
  setText("h-fuel-25", fa.est_race_fuel_25_kg ? `${fa.est_race_fuel_25_kg.toFixed(1)} kg` : "-");
  setText("h-fuel-50", fa.est_race_fuel_50_kg ? `${fa.est_race_fuel_50_kg.toFixed(1)} kg` : "-");
  setText("h-fuel-sess", fa.est_session_fuel_kg ? `${fa.est_session_fuel_kg.toFixed(1)} kg` : "-");
  setText("h-fuel-advice", fa.fuel_test_advice || "Complete 1 full lap to measure exact kg/lap fuel burn.");

  // 4. Practice: 1-Stint Opt
  const st = prog.stint || {};
  const laps = Array.isArray(st.laps) ? st.laps : [];
  setText("h-stint-opt-title", st.optimal_stint_laps ? `Optimal 1-Stint Target: Lap ${st.optimal_stint_laps}` : "Collecting Stint Laps");
  setText("h-stint-deg", typeof st.pace_deg_sec_per_lap === "number" ? `${st.pace_deg_sec_per_lap >= 0 ? "+" : ""}${st.pace_deg_sec_per_lap.toFixed(3)}s/L` : "-");
  setText("h-stint-spread", typeof st.consistency_spread_ms === "number" ? `${st.consistency_spread_ms} ms` : "-");
  setText("h-stint-opt", st.optimal_stint_laps ? `Lap ${st.optimal_stint_laps}` : "-");
  setText("h-stint-advice", st.stint_advice || "Complete 2+ clean laps to calculate stint degradation and optimal crossover.");
  const sSig = laps.map((l) => `${l.lap_num}:${l.lap_time_fmt}:${l.max_wear_pct}`).join("|");
  if (sSig !== lastStintSig) {
    lastStintSig = sSig;
    const tb = $("h-stint-tbody");
    if (tb) {
      tb.innerHTML = laps.length ? laps.slice().reverse().map((l) => `<tr>
        <td>L${l.lap_num}${l.invalid ? "*" : ""}</td>
        <td>${escHtml(l.lap_time_fmt)}</td>
        <td>${num(l.max_wear_pct).toFixed(1)}%</td>
        <td>${num(l.peak_inner_temp_c)}°C</td>
        <td>${l.fuel_burn_kg ? l.fuel_burn_kg.toFixed(2) + " kg" : "-"}</td>
      </tr>`).join("") : '<tr><td colspan="5" class="empty-cell">No completed stint laps yet.</td></tr>';
    }
  }

  // Qualifying pane
  const avgIn = (t.tyres_inner_temp || [0, 0, 0, 0]).reduce((a, b) => a + b, 0) / 4;
  const avgBrk = (t.brakes_temp || [0, 0, 0, 0]).reduce((a, b) => a + b, 0) / 4;
  setText("h-q-title", t.connected ? `${t.session_type} Run Readiness (${t.track_name})` : "Out-Lap & Hotlap Readiness");
  setText("h-q-pos", t.position > 0 ? `P${t.position}` : "-");
  setText("h-q-best", t.best_lap_fmt || "-");
  setText("h-q-left", t.session_time_left_fmt || "-");
  setText("h-q-warmup", avgIn > 10 ? `${Math.round(avgIn)}°C Tyre / ${Math.round(avgBrk)}°C Brk` : "-");
  setText("h-q-delta", typeof t.gap_to_leader_sec === "number" ? (t.gap_to_leader_sec <= 0.005 ? "P1 Provisional" : `+${t.gap_to_leader_sec.toFixed(3)}s to P1`) : (typeof t.live_delta_sec === "number" ? fmtSigned(t.live_delta_sec, 3) : "-"));
  setText("h-q-ers", `${Math.round(num(t.ers_percent))}% (${num(t.ers_lap_allowance_left_mj).toFixed(2)} MJ left)`);
  setText("h-q-traffic", t.quali_traffic_alert && t.quali_traffic_alert !== "-" ? t.quali_traffic_alert : (t.gap_ahead_sec ? `${t.rival_ahead_name} ${t.gap_ahead_sec.toFixed(1)}s ahead` : "Clear Air"));
  setText("h-q-sector", t.weakest_sector_advice || "Drive a clean flying lap to compare Sector 1, 2, and 3 against session purple.");

  // Race pane
  setText("h-r-title", t.connected ? `${t.session_type} Pit-Wall Strategy (${t.track_name})` : "Grand Prix Readiness");
  setText("h-r-pos", t.position > 0 ? `P${t.position}/${t.active_cars_count || "-"}` : "-");
  setText("h-r-lap", t.total_laps > 0 ? `${t.current_lap}/${t.total_laps}` : (t.current_lap > 0 ? `${t.current_lap}` : "-"));
  setText("h-r-sc", t.safety_car || "Normal");
  setText("h-r-pit", t.pit_window_advice || "-");
  setText("h-r-rejoin", t.pit_rejoin_advice || "-");
  setText("h-r-fuel", t.connected ? `${num(t.fuel_remaining_laps) >= 0 ? "+" : ""}${num(t.fuel_remaining_laps).toFixed(2)} L (${t.fuel_mix})` : "-");
  setText("h-r-comp", t.next_compound_advice || "-");
  setText("h-r-overtake", t.overtake_advice || "Awaiting live race gaps and tyre data.");

  // Audio & AI summary
  setText("h-ai-status", payload.engineer || "Instant Pit-Wall");
  setText("h-mic-dev", payload.mic?.device_name ? `${payload.mic.device_name} (${payload.mic.state || "Ready"})` : "System Default");
  setText("h-out-dev", payload.output_device_name || "System Default");
}

function hydrateHomeStatic() {
  const now = Date.now();
  if (now - homeStaticLoadedAt < 4000) return;
  homeStaticLoadedAt = now;
  fetch("/connect-info").then((r) => r.json()).then((info) => {
    homeLanUrl = info.primary_url || "";
    const qr = $("h-qr-img");
    if (qr && homeLanUrl) qr.src = "/qr.svg?url=" + encodeURIComponent(homeLanUrl);
    const link = $("h-lan-url");
    if (link && homeLanUrl) { link.textContent = homeLanUrl; link.href = homeLanUrl; }
    const ck = $("h-cockpit-url");
    if (ck && homeLanUrl) ck.href = homeLanUrl + (homeLanUrl.includes("?") ? "&" : "?") + "layout=cockpit";
  }).catch(() => {});

  fetch("/history").then((r) => r.json()).then((h) => {
    const box = $("h-hist-list");
    if (!box) return;
    const laps = Array.isArray(h.laps) ? h.laps : [];
    if (laps.length) {
      box.innerHTML = laps.slice(0, 4).map((l) => `<div class="h-hist-row">
        <span>${escHtml(l.track_name)} · L${l.lap_num} (${escHtml(l.compound)})</span>
        <b>${escHtml(l.lap_time_fmt)} · P${l.position}</b>
      </div>`).join("");
      return;
    }
    const radio = Array.isArray(h.radio) ? h.radio : [];
    if (radio.length) {
      box.innerHTML = radio.slice(0, 4).map((m) => `<div class="h-hist-row">
        <span>${escHtml(m.timestamp)} · ${m.role === "driver" ? "YOU" : "ENG"}</span>
        <b>${escHtml(String(m.text || "").slice(0, 38))}</b>
      </div>`).join("");
      return;
    }
    box.innerHTML = '<div class="rf-empty">No sessions recorded yet.</div>';
  }).catch(() => {});
}

$("h-enter-hud")?.addEventListener("click", () => selectLayout(hudTargetPref, true));
document.querySelectorAll(".h-qbtn[data-launch]").forEach((b) => b.addEventListener("click", () => selectLayout(b.dataset.launch, true)));
$("h-auto-enter")?.addEventListener("change", (e) => {
  autoEnterHud = Boolean(e.target.checked);
  localStorage.setItem("f1_auto_enter_hud", autoEnterHud ? "1" : "0");
});
$("h-mode-sync")?.addEventListener("change", (e) => {
  homeModeAutoSync = Boolean(e.target.checked);
  localStorage.setItem("f1_home_msync", homeModeAutoSync ? "1" : "0");
  if (latestState?.telemetry) renderHome(latestState, latestState.telemetry);
});
document.querySelectorAll(".hm-btn[data-smode]").forEach((b) => b.addEventListener("click", () => {
  homeSessionMode = b.dataset.smode;
  localStorage.setItem("f1_home_smode", homeSessionMode);
  if (latestState?.telemetry?.connected) {
    homeModeAutoSync = false;
    localStorage.setItem("f1_home_msync", "0");
  }
  syncHomeTabsUi();
}));
document.querySelectorAll(".hp-btn[data-prog]").forEach((b) => b.addEventListener("click", () => {
  homePracProg = b.dataset.prog;
  localStorage.setItem("f1_home_prac", homePracProg);
  syncHomeTabsUi();
}));
$("h-copy-url")?.addEventListener("click", async () => {
  if (!homeLanUrl) return;
  try {
    await navigator.clipboard.writeText(homeLanUrl);
    setText("h-copy-url", "Copied!");
    setTimeout(() => setText("h-copy-url", "Copy URL"), 1800);
  } catch (_) {}
});
$("h-test-mic")?.addEventListener("click", async () => {
  setText("h-audio-msg", "Recording 3.0s mic test... speak now!");
  try {
    const r = await fetch("/audio/test-mic", { method: "POST" });
    const res = await r.json();
    setText("h-audio-msg", res.ok
      ? `PASS (${res.device_name}) -> "${res.transcript}"`
      : `Mic check: ${res.error}`);
  } catch (_) {
    setText("h-audio-msg", "Mic test failed.");
  }
});
$("h-test-voice")?.addEventListener("click", () => {
  setText("h-audio-msg", "Playing Ryan UK radio sample...");
  fetch("/audio/test-voice", { method: "POST" }).catch(() => {});
});
$("h-export-csv")?.addEventListener("click", () => {
  window.location.href = "/history/export?kind=laps";
});
$("h-open-settings")?.addEventListener("click", openDrawer);

syncHomeTabsUi();
hydrateHomeStatic();

/* ---------- TOWER / STANDINGS (Race preserved + Timing multi-column & menu) ---------- */
function renderTower(payload, t) {
  const box = $("tower-body");
  const colHead = $("tw-colhead");
  const eff = effectiveLayout();
  const rows = t.leaderboard || [];
  const key = payload.revs ? `${eff}:${payload.revs.lb}:${towerMode}:${timingTab}:${t.fia_flag}:${rows.length}` : "";
  if (key && key === lastTowerKey) return;
  if (key) lastTowerKey = key;

  if (!rows.length) {
    if (colHead) colHead.classList.add("hidden");
    box.innerHTML = '<div class="tw-empty">Waiting for timing...</div>';
    return;
  }

  if (eff === "timing") {
    let viewRows = rows.slice();
    if (timingTab === "fastest") {
      viewRows.sort((a, b) => {
        const at = a.best_lap_time > 15 ? a.best_lap_time : 9999;
        const bt = b.best_lap_time > 15 ? b.best_lap_time : 9999;
        return at - bt;
      });
    } else if (timingTab === "top10") {
      viewRows = viewRows.filter((r) => r.position >= 1 && r.position <= 10);
    } else if (timingTab === "rivals") {
      const pPos = t.position || 1;
      viewRows = viewRows.filter((r) => Math.abs(r.position - pPos) <= 4 || r.is_player);
    }

    if (colHead) {
      colHead.classList.remove("hidden");
      if (timingTab === "pitpen") {
        colHead.innerHTML = `<span>POS</span><span></span><span>DRIVER</span><span class="tw-cell">GAP</span><span class="tw-cell">STOPS</span><span class="tw-cell">PIT</span><span class="tw-cell">PEN</span><span class="tw-cell">WEAR</span><span class="tw-cell">DMG</span><span class="tw-cell">ERS</span><span class="tw-cell">TYRE</span><span class="tw-cell">SPD</span>`;
      } else {
        colHead.innerHTML = `<span>POS</span><span></span><span>DRIVER</span><span class="tw-cell">GAP</span><span class="tw-cell">INT</span><span class="tw-cell">LAST</span><span class="tw-cell">BEST</span><span class="tw-cell">S1</span><span class="tw-cell">S2</span><span class="tw-cell">S3</span><span class="tw-cell">TYRE</span><span class="tw-cell">STS</span>`;
      }
    }

    box.innerHTML = viewRows.map((r) => {
      const color = TEAM_COLORS[r.team_id] || "#64748b";
      const inPit = r.pit_status > 0;
      const tc = escHtml(r.tyre_code || "-");
      const cls = ["tw-row", "tw-row-wide", r.is_player ? "player" : "", r.position === 1 ? "p1" : "", r.result_status !== "Active" ? "out" : ""].filter(Boolean).join(" ");
      const gapStr = r.position === 1 ? "LEADER" : r.laps_behind_leader > 0 ? `+${r.laps_behind_leader}L` : r.gap_to_leader_sec !== null && r.gap_to_leader_sec !== undefined ? `+${r.gap_to_leader_sec.toFixed(2)}` : "-";
      const intStr = r.position === 1 ? "-" : r.interval_ahead_sec !== null && r.interval_ahead_sec !== undefined ? `+${r.interval_ahead_sec.toFixed(2)}` : "-";
      const chg = r.pos_gain > 0 ? `<span class="tw-chg up">▲${r.pos_gain}</span>` : r.pos_gain < 0 ? `<span class="tw-chg dn">▼${Math.abs(r.pos_gain)}</span>` : "";

      if (timingTab === "pitpen") {
        const pitStr = inPit ? "IN PIT" : r.driver_status === "In Garage" ? "GARAGE" : "TRACK";
        const penStr = r.penalties_sec > 0 ? `+${r.penalties_sec}s` : "-";
        const wearStr = r.tyre_wear_max > 0.5 ? `${Math.round(r.tyre_wear_max)}%` : "-";
        const dmgStr = r.wing_dmg_max > 0 ? `${r.wing_dmg_max}%` : "0%";
        const ersStr = r.ers_pct > 0 ? `${Math.round(r.ers_pct)}%` : "-";
        return `<div class="${cls}" data-idx="${r.idx}" data-driver="${escHtml(r.name)}" tabindex="0" role="button">
          <span class="tw-pos">${r.position}</span>
          <span class="tw-bar" style="background:${color}"></span>
          <span class="tw-name"><b>${escHtml(r.code)}</b><span>${escHtml(r.name)}</span>${chg}</span>
          <span class="tw-cell">${escHtml(gapStr)}</span>
          <span class="tw-cell">${num(r.pit_stops)}P</span>
          <span class="tw-cell${inPit ? " fast" : " muted"}">${pitStr}</span>
          <span class="tw-cell">${penStr}</span>
          <span class="tw-cell">${wearStr}</span>
          <span class="tw-cell">${dmgStr}</span>
          <span class="tw-cell">${ersStr}</span>
          <span class="tw-tyre"><i class="tyre-pill ${tc}">${tc}</i>${num(r.tyre_age)}</span>
          <span class="tw-cell">${num(r.speed_kmh)}</span>
        </div>`;
      }

      const tag = [];
      if (r.has_fastest_lap) tag.push('<span class="fl-badge">FL</span>');
      if (r.result_status !== "Active") tag.push(`<span class="st-tag dnf">${escHtml(r.result_status)}</span>`);
      else if (inPit) tag.push('<span class="st-tag pit">PIT</span>');
      else if (r.penalties_sec > 0) tag.push(`<span class="st-tag pen">+${r.penalties_sec}</span>`);
      const bestCls = r.has_fastest_lap ? " fl" : "";
      return `<div class="${cls}" data-idx="${r.idx}" data-driver="${escHtml(r.name)}" tabindex="0" role="button">
        <span class="tw-pos">${r.position}</span>
        <span class="tw-bar" style="background:${color}"></span>
        <span class="tw-name"><b>${escHtml(r.code)}</b><span>${escHtml(r.name)}</span>${chg}</span>
        <span class="tw-cell">${escHtml(gapStr)}</span>
        <span class="tw-cell muted">${escHtml(intStr)}</span>
        <span class="tw-cell">${escHtml(r.last_lap_fmt || "-")}</span>
        <span class="tw-cell${bestCls}">${escHtml(r.best_lap_fmt || "-")}</span>
        <span class="tw-cell muted">${escHtml(r.s1_fmt || "-")}</span>
        <span class="tw-cell muted">${escHtml(r.s2_fmt || "-")}</span>
        <span class="tw-cell muted">${escHtml(r.s3_fmt || "-")}</span>
        <span class="tw-tyre"><i class="tyre-pill ${tc}">${tc}</i>${num(r.tyre_age)}</span>
        <span class="tw-st">${tag.join("") || `${num(r.pit_stops)}P`}</span>
      </div>`;
    }).join("");
    return;
  }

  // RACE (and compact fallback) Standings Tower (exact preserved clean style)
  if (colHead) colHead.classList.add("hidden");
  box.innerHTML = rows.map((r) => {
    const color = TEAM_COLORS[r.team_id] || "#64748b";
    let metric = "-";
    if (towerMode === "best") metric = r.best_lap_fmt || "-";
    else if (towerMode === "last") metric = r.last_lap_fmt || "-";
    else {
      const g = towerMode === "gap" ? r.gap_to_leader_sec : r.interval_ahead_sec;
      if (r.position === 1) metric = "LEADER";
      else if (r.laps_behind_leader > 0) metric = `+${r.laps_behind_leader}L`;
      else if (g !== null && g !== undefined) metric = `+${g.toFixed(2)}`;
    }
    const inPit = r.pit_status > 0;
    const tag = [];
    if (r.has_fastest_lap) tag.push('<span class="fl-badge">FL</span>');
    if (r.result_status !== "Active") tag.push(`<span class="st-tag dnf">${escHtml(r.result_status)}</span>`);
    else if (inPit) tag.push('<span class="st-tag pit">PIT</span>');
    else if (r.penalties_sec > 0) tag.push(`<span class="st-tag pen">+${r.penalties_sec}</span>`);
    else if (r.is_player && t.fia_flag === "Blue") tag.push('<span class="st-tag blue">B</span>');
    const chg = r.pos_gain > 0 ? `<span class="tw-chg up">▲${r.pos_gain}</span>` : r.pos_gain < 0 ? `<span class="tw-chg dn">▼${Math.abs(r.pos_gain)}</span>` : "";
    const tc = escHtml(r.tyre_code || "-");
    const cls = ["tw-row", r.is_player ? "player" : "", r.position === 1 ? "p1" : "", r.result_status !== "Active" ? "out" : ""].filter(Boolean).join(" ");
    return `<div class="${cls}" data-idx="${r.idx}" data-driver="${escHtml(r.name)}" tabindex="0" role="button">
      <span class="tw-pos">${r.position}</span>
      <span class="tw-bar" style="background:${color}"></span>
      <span class="tw-name"><b>${escHtml(r.code)}</b><span>${escHtml(r.name)}</span>${chg}</span>
      <span class="tw-gap${inPit ? " pit" : ""}">${inPit ? "IN PIT" : escHtml(metric)}</span>
      <span class="tw-tyre"><i class="tyre-pill ${tc}">${tc}</i>${num(r.tyre_age)}</span>
      <span class="tw-st">${tag.join("") || `${num(r.pit_stops)}P`}</span>
    </div>`;
  }).join("");
}

function renderCorner(t) {
  const nc = t.next_corner;
  if (nc) {
    setText("nc-turn", nc.label);
    setText("nc-dir", nc.direction);
    setText("nc-dist", `${Math.round(nc.distance_m)} m`);
    setText("nc-brake", nc.brake_in_m !== null ? `Brake ${Math.round(nc.brake_in_m)}m` : "Learning");
    setText("nc-gear", nc.target_gear !== null ? `G${nc.target_gear}` : "G-");
    setText("nc-apex", nc.ref_apex_kmh !== null ? `${nc.ref_apex_kmh} km/h` : "-");
    const nd = $("nc-delta");
    nd.textContent = nc.last_delta_ms !== null ? fmtSigned(nc.last_delta_ms / 1000, 2) : "-";
    nd.style.color = nc.last_delta_ms === null ? "var(--muted)" : nc.last_delta_ms <= -10 ? "#4ade80" : nc.last_delta_ms >= 10 ? "#ff6b63" : "var(--text)";
  } else {
    setText("nc-turn", "T-");
    setText("nc-dir", t.connected ? "Mapping..." : "Offline");
    for (const id of ["nc-dist", "nc-brake", "nc-gear", "nc-apex", "nc-delta"]) setText(id, "-");
  }
}

/* ---------- DRIVER INSPECTOR MODAL (Click Rival on Standings or Map) ---------- */
function findDriverByIdx(idx) {
  const lb = latestState?.telemetry?.leaderboard || [];
  return lb.find((r) => r.idx === idx) || null;
}

function openDriverInspector(idx) {
  const d = findDriverByIdx(idx);
  if (!d) return;
  inspectedDriverIdx = idx;
  refreshDriverModalContent();
  $("drv-backdrop").classList.remove("hidden");
  $("drv-modal").classList.remove("hidden");
  $("b-dm-close")?.focus();
}

function closeDriverInspector() {
  inspectedDriverIdx = null;
  $("drv-backdrop").classList.add("hidden");
  $("drv-modal").classList.add("hidden");
}

function refreshDriverModalContent() {
  const d = findDriverByIdx(inspectedDriverIdx);
  if (!d) { closeDriverInspector(); return; }
  setText("dm-pos", `P${d.position}`);
  $("dm-bar").style.background = TEAM_COLORS[d.team_id] || "#38bdf8";
  setText("dm-name", `${d.name}${d.race_number ? ` #${d.race_number}` : ""}`);
  const gainTxt = d.grid_position > 0 ? ` · Grid P${d.grid_position} (${d.pos_gain >= 0 ? "+" : ""}${d.pos_gain})` : "";
  setText("dm-team", `${d.team} · ${d.pit_status > 0 ? "IN PIT LANE" : d.driver_status} · ${d.result_status}${gainTxt}`);

  const gapP = d.gap_to_player_sec !== null && d.gap_to_player_sec !== undefined
    ? `${d.gap_to_player_sec <= 0 ? "-" : "+"}${Math.abs(d.gap_to_player_sec).toFixed(2)}s`
    : "-";
  const trend = Math.abs(d.closing_rate_sps || 0) >= 0.12
    ? (d.closing_rate_sps > 0 ? ` (${d.closing_rate_sps.toFixed(2)}s/l)` : ` (${d.closing_rate_sps.toFixed(2)}s/l)`)
    : "";
  const wear = d.tyre_wear_max > 0.5 ? `${Math.round(d.tyre_wear_max)}%` : "Protected";
  const dmg = (d.wing_dmg_max || d.engine_dmg || d.gearbox_dmg)
    ? `W:${d.wing_dmg_max}% E:${d.engine_dmg}% G:${d.gearbox_dmg}%`
    : "0% / Clean";

  const stats = [
    ["GAP TO LEADER", d.position === 1 ? "LEADER" : d.laps_behind_leader > 0 ? `+${d.laps_behind_leader}L` : (d.gap_to_leader_sec !== null && d.gap_to_leader_sec !== undefined ? `+${d.gap_to_leader_sec.toFixed(2)}s` : "-")],
    ["INTERVAL AHEAD", d.position === 1 ? "-" : (d.interval_ahead_sec !== null && d.interval_ahead_sec !== undefined ? `+${d.interval_ahead_sec.toFixed(2)}s` : "-")],
    ["GAP TO YOU", `${gapP}${trend}`],
    ["LAST LAP", d.last_lap_fmt || "-"],
    ["BEST LAP", `${d.best_lap_fmt || "-"}${d.has_fastest_lap ? " (FL)" : ""}`],
    ["SECTORS S1 / S2 / S3", `${d.s1_fmt || "-"} / ${d.s2_fmt || "-"} / ${d.s3_fmt || "-"}`],
    ["TYRE & AGE", `${d.tyre_compound} (${d.tyre_age}L)`],
    ["TYRE MAX WEAR", wear],
    ["PIT STOPS / PEN", `${num(d.pit_stops)} stops · ${d.penalties_sec > 0 ? `+${d.penalties_sec}s` : "0s pen"}`],
    ["LIVE SPEED / DRS", `${num(d.speed_kmh)} km/h · ${d.drs_active ? "DRS OPEN" : "Closed"}`],
    ["ERS / FUEL", `${d.ers_pct > 0 ? Math.round(d.ers_pct) + "% (" + d.ers_mode + ")" : "-"} · ${d.fuel_remaining_laps ? d.fuel_remaining_laps.toFixed(1) + "L" : "-"}`],
    ["CAR DAMAGE", dmg],
  ];

  $("dm-body").innerHTML = stats.map(([k, v]) => `
    <div class="dm-stat"><span class="lbl">${escHtml(k)}</span><b>${escHtml(v)}</b></div>
  `).join("");
}

$("b-dm-close")?.addEventListener("click", closeDriverInspector);
$("drv-backdrop")?.addEventListener("click", closeDriverInspector);
$("b-dm-chat")?.addEventListener("click", () => {
  const d = findDriverByIdx(inspectedDriverIdx);
  if (d) askQuestion(`info lengkap ${d.name}`, false);
  closeDriverInspector();
});
$("b-dm-voice")?.addEventListener("click", () => {
  const d = findDriverByIdx(inspectedDriverIdx);
  if (d) askQuestion(`driver report on ${d.name}`, true);
});

const towerBody = $("tower-body");
towerBody.addEventListener("click", (ev) => {
  const row = ev.target.closest(".tw-row[data-idx]");
  if (row) openDriverInspector(Number(row.getAttribute("data-idx")));
});
towerBody.addEventListener("keydown", (ev) => {
  if (ev.key !== "Enter" && ev.key !== " ") return;
  const row = ev.target.closest(".tw-row[data-idx]");
  if (!row) return;
  ev.preventDefault();
  openDriverInspector(Number(row.getAttribute("data-idx")));
});

/* ---------- FULLSCREEN (Desktop Native + Browser Web) ---------- */
function getFullscreenElement() {
  return document.fullscreenElement || document.webkitFullscreenElement || null;
}

function syncFullscreenBtn(desktopFs) {
  const active = Boolean(desktopFs) || Boolean(getFullscreenElement()) || document.body.classList.contains("immersive-full");
  const btn = $("b-full");
  if (!btn) return;
  btn.textContent = active ? "Exit Full" : "Fullscreen";
  btn.classList.toggle("active", active);
}

async function toggleFullscreen() {
  if (latestState && latestState.has_desktop) {
    const r = await fetch("/app/fullscreen", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({}),
    }).then((x) => x.json()).catch(() => null);
    if (r && r.ok) {
      syncFullscreenBtn(r.fullscreen);
      setTimeout(() => {
        if (latestState?.telemetry) drawCircuitMap(latestState.telemetry, latestState.revs);
      }, 90);
      return;
    }
  }

  const el = document.documentElement;
  if (getFullscreenElement()) {
    try {
      if (document.exitFullscreen) await document.exitFullscreen();
      else if (document.webkitExitFullscreen) await document.webkitExitFullscreen();
    } catch {}
    document.body.classList.remove("immersive-full");
    syncFullscreenBtn(false);
    return;
  }
  if (document.body.classList.contains("immersive-full")) {
    document.body.classList.remove("immersive-full");
    syncFullscreenBtn(false);
    return;
  }
  try {
    if (el.requestFullscreen) await el.requestFullscreen();
    else if (el.webkitRequestFullscreen) await el.webkitRequestFullscreen();
    else document.body.classList.add("immersive-full");
  } catch {
    document.body.classList.toggle("immersive-full");
  }
  syncFullscreenBtn(false);
  if (latestState?.telemetry) setTimeout(() => drawCircuitMap(latestState.telemetry, latestState.revs), 80);
}

$("b-full")?.addEventListener("click", toggleFullscreen);
document.addEventListener("fullscreenchange", () => {
  if (!getFullscreenElement()) document.body.classList.remove("immersive-full");
  syncFullscreenBtn(latestState?.is_fullscreen);
  if (latestState?.telemetry) drawCircuitMap(latestState.telemetry, latestState.revs);
});
document.addEventListener("webkitfullscreenchange", () => syncFullscreenBtn(latestState?.is_fullscreen));
document.addEventListener("keydown", (e) => {
  const tag = (e.target && e.target.tagName) || "";
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
  if (((e.key === "f" || e.key === "F") && !e.ctrlKey && !e.metaKey && !e.altKey) || e.key === "F11") {
    e.preventDefault();
    toggleFullscreen();
  }
});

async function ensureWakeLock() {
  if (!keepAwakeOn) return;
  try {
    const vid = $("nosleep-vid");
    if (vid && vid.paused) await vid.play().catch(() => {});
  } catch {}
  try {
    if ("wakeLock" in navigator && !wakeLockRef) {
      wakeLockRef = await navigator.wakeLock.request("screen");
      wakeLockRef.addEventListener("release", () => { wakeLockRef = null; });
    }
  } catch {}
}

$("b-awake").addEventListener("click", async () => {
  keepAwakeOn = !keepAwakeOn;
  $("b-awake").textContent = keepAwakeOn ? "Screen: ON" : "Screen: OFF";
  $("b-awake").classList.toggle("active", keepAwakeOn);
  const vid = $("nosleep-vid");
  if (!keepAwakeOn) {
    if (vid) vid.pause();
    if (wakeLockRef) { await wakeLockRef.release().catch(() => {}); wakeLockRef = null; }
  } else {
    ensureWakeLock();
  }
});
document.addEventListener("visibilitychange", () => { if (document.visibilityState === "visible") ensureWakeLock(); });
document.addEventListener("pointerdown", () => ensureWakeLock(), { once: true });

$("b-radio").addEventListener("click", async () => {
  if (!loadedConfig) await fetchConfig();
  if (!loadedConfig) return;
  const next = !loadedConfig.features.radio_master;
  loadedConfig.features.radio_master = next;
  $("b-radio").textContent = next ? "Radio: ON" : "Radio: OFF";
  $("b-radio").classList.toggle("active", next);
  await saveConfigObject(loadedConfig);
});

$("b-tray").addEventListener("click", async () => {
  await fetch("/app/hide-tray", { method: "POST" }).catch(() => {});
});

/* ---------- INTERACTIVE 2D CIRCUIT MAP (Zoom / Pan / Follow / Hover / Click) ---------- */
const mapView = {
  zoom: 1.0,
  panX: 0,
  panY: 0,
  followPlayer: false,
  showLabels: true,
};
let mapHitCars = [];
let mapHitCorners = [];
let mapDrag = null;
let mapLastHover = { x: -1, y: -1 };

function syncMapToolbar() {
  setText("b-map-reset", `${mapView.zoom.toFixed(1)}x`);
  $("b-map-follow")?.classList.toggle("active", mapView.followPlayer);
  $("b-map-layers")?.classList.toggle("active", mapView.showLabels);
}

function redrawMapNow() {
  if (latestState?.telemetry) drawCircuitMap(latestState.telemetry, latestState.revs);
}

$("b-map-zin")?.addEventListener("click", () => {
  mapView.zoom = clamp(mapView.zoom * 1.3, 0.75, 6.0);
  syncMapToolbar();
  redrawMapNow();
});
$("b-map-zout")?.addEventListener("click", () => {
  mapView.zoom = clamp(mapView.zoom / 1.3, 0.75, 6.0);
  syncMapToolbar();
  redrawMapNow();
});
$("b-map-reset")?.addEventListener("click", () => {
  mapView.zoom = 1.0;
  mapView.panX = 0;
  mapView.panY = 0;
  mapView.followPlayer = false;
  syncMapToolbar();
  redrawMapNow();
});
$("b-map-follow")?.addEventListener("click", () => {
  mapView.followPlayer = !mapView.followPlayer;
  if (mapView.followPlayer && mapView.zoom < 1.5) mapView.zoom = 2.0;
  syncMapToolbar();
  redrawMapNow();
});
$("b-map-layers")?.addEventListener("click", () => {
  mapView.showLabels = !mapView.showLabels;
  syncMapToolbar();
  redrawMapNow();
});
syncMapToolbar();

const mapCanvas = $("radar");
const mapWrap = $("map-wrap");

mapCanvas?.addEventListener("wheel", (e) => {
  e.preventDefault();
  const rect = mapCanvas.getBoundingClientRect();
  const mx = e.clientX - rect.left - rect.width / 2;
  const my = e.clientY - rect.top - rect.height / 2;
  const oldZ = mapView.zoom;
  const factor = e.deltaY < 0 ? 1.18 : 1 / 1.18;
  const nextZ = clamp(oldZ * factor, 0.75, 6.0);
  if (!mapView.followPlayer) {
    const ratio = nextZ / oldZ;
    mapView.panX = mx - (mx - mapView.panX) * ratio;
    mapView.panY = my - (my - mapView.panY) * ratio;
  }
  mapView.zoom = nextZ;
  syncMapToolbar();
  redrawMapNow();
}, { passive: false });

mapCanvas?.addEventListener("dblclick", () => {
  mapView.zoom = 1.0;
  mapView.panX = 0;
  mapView.panY = 0;
  mapView.followPlayer = false;
  syncMapToolbar();
  redrawMapNow();
});

mapCanvas?.addEventListener("pointerdown", (e) => {
  if (e.button !== 0) return;
  mapDrag = { x: e.clientX, y: e.clientY, startPanX: mapView.panX, startPanY: mapView.panY, moved: false };
  mapWrap?.classList.add("dragging");
  try { mapCanvas.setPointerCapture(e.pointerId); } catch {}
});

mapCanvas?.addEventListener("pointermove", (e) => {
  const rect = mapCanvas.getBoundingClientRect();
  const cx = e.clientX - rect.left;
  const cy = e.clientY - rect.top;
  mapLastHover = { x: cx, y: cy };

  if (mapDrag) {
    const dx = e.clientX - mapDrag.x;
    const dy = e.clientY - mapDrag.y;
    if (Math.hypot(dx, dy) > 4) {
      mapDrag.moved = true;
      mapView.followPlayer = false;
      mapView.panX = mapDrag.startPanX + dx;
      mapView.panY = mapDrag.startPanY + dy;
      syncMapToolbar();
      redrawMapNow();
    }
    return;
  }
  updateMapTooltip(cx, cy);
});

mapCanvas?.addEventListener("pointerup", (e) => {
  try { if (mapCanvas.hasPointerCapture(e.pointerId)) mapCanvas.releasePointerCapture(e.pointerId); } catch {}
  mapWrap?.classList.remove("dragging");
  const wasClick = mapDrag && !mapDrag.moved;
  mapDrag = null;
  if (wasClick) {
    const rect = mapCanvas.getBoundingClientRect();
    const cx = e.clientX - rect.left;
    const cy = e.clientY - rect.top;
    const hitCar = findNearestHit(mapHitCars, cx, cy, 16);
    if (hitCar) {
      openDriverInspector(hitCar.idx);
      return;
    }
    const hitCorner = findNearestHit(mapHitCorners, cx, cy, 14);
    if (hitCorner && hitCorner.label) {
      askQuestion(`tikungan ${hitCorner.label}`, false);
    }
  }
});

mapCanvas?.addEventListener("pointerleave", () => {
  mapDrag = null;
  mapWrap?.classList.remove("dragging");
  $("map-tip")?.classList.add("hidden");
});

function findNearestHit(list, x, y, maxR) {
  let best = null, bestD = maxR;
  for (const item of list) {
    const d = Math.hypot(item.x - x, item.y - y);
    if (d <= bestD) { bestD = d; best = item; }
  }
  return best;
}

function updateMapTooltip(cx, cy) {
  const tip = $("map-tip");
  if (!tip || !mapCanvas) return;
  const maxTipW = Math.max(10, (mapCanvas.clientWidth || mapCanvas.width) - 210);
  const maxTipH = Math.max(10, (mapCanvas.clientHeight || mapCanvas.height) - 28);
  const car = findNearestHit(mapHitCars, cx, cy, 14);
  if (car) {
    const gap = car.gap_to_player_sec !== null && car.gap_to_player_sec !== undefined
      ? (car.is_player ? "YOU" : `${car.gap_to_player_sec <= 0 ? "-" : "+"}${Math.abs(car.gap_to_player_sec).toFixed(2)}s`)
      : "";
    tip.textContent = `P${car.position} ${car.name} (${car.tyre_code || "-"}${car.tyre_age || 0}L) ${gap} · Click for full info`;
    tip.style.left = `${clamp(cx + 12, 6, maxTipW)}px`;
    tip.style.top = `${clamp(cy - 28, 6, maxTipH)}px`;
    tip.classList.remove("hidden");
    return;
  }
  const cnr = findNearestHit(mapHitCorners, cx, cy, 12);
  if (cnr) {
    tip.textContent = `${cnr.label} ${cnr.direction}${cnr.target_gear ? ` · G${cnr.target_gear}` : ""}${cnr.ref_apex_kmh ? ` · ${cnr.ref_apex_kmh} km/h` : ""}`;
    tip.style.left = `${clamp(cx + 12, 6, Math.max(10, (mapCanvas.clientWidth || mapCanvas.width) - 180))}px`;
    tip.style.top = `${clamp(cy - 28, 6, maxTipH)}px`;
    tip.classList.remove("hidden");
    return;
  }
  tip.classList.add("hidden");
}

function drawCircuitMap(t) {
  const canvas = $("radar");
  if (!canvas) return;
  const wrap = canvas.parentElement;
  const cw = Math.max(20, wrap ? wrap.clientWidth : 340);
  const ch = Math.max(20, wrap ? wrap.clientHeight : 200);
  const dpr = clamp(window.devicePixelRatio || 1, 1, 2.5);
  const pw = Math.round(cw * dpr);
  const ph = Math.round(ch * dpr);
  if (canvas.width !== pw || canvas.height !== ph) {
    canvas.width = pw;
    canvas.height = ph;
  }
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const w = cw;
  const h = ch;
  ctx.clearRect(0, 0, w, h);
  mapHitCars = [];
  mapHitCorners = [];

  const pts = t.track_outline || [];
  if (pts.length < 4) {
    ctx.fillStyle = "#9aa096";
    ctx.font = "12px monospace";
    ctx.textAlign = "center";
    ctx.fillText(t.connected ? "Mapping circuit spline from live traffic..." : "Awaiting circuit telemetry...", w / 2, h / 2);
    return;
  }

  let minX = Infinity, maxX = -Infinity, minZ = Infinity, maxZ = -Infinity;
  for (const p of pts) {
    if (p[0] < minX) minX = p[0];
    if (p[0] > maxX) maxX = p[0];
    if (p[1] < minZ) minZ = p[1];
    if (p[1] > maxZ) maxZ = p[1];
  }
  const spanX = Math.max(10, maxX - minX);
  const spanZ = Math.max(10, maxZ - minZ);
  const pad = 24;
  const baseScale = Math.min((w - pad * 2) / spanX, (h - pad * 2) / spanZ);
  const scale = baseScale * mapView.zoom;
  const midX = (minX + maxX) / 2;
  const midZ = (minZ + maxZ) / 2;

  const rotateCar = latestState && latestState.features && latestState.features.map_rotate_with_car;
  const hLen = Math.hypot(t.heading_x || 0, t.heading_z || 1) || 1;
  const hx = (t.heading_x || 0) / hLen;
  const hz = (t.heading_z || 1) / hLen;

  const rawOffset = (wx, wz) => {
    let dx = wx - midX;
    let dz = wz - midZ;
    if (rotateCar) {
      const rx = -dx * hz + dz * hx;
      const rz = -(dx * hx + dz * hz);
      dx = rx;
      dz = rz;
    }
    return [dx * scale, dz * scale];
  };

  let ox = mapView.panX;
  let oy = mapView.panY;
  if (mapView.followPlayer && (t.world_x !== 0 || t.world_z !== 0)) {
    const [pxOff, pyOff] = rawOffset(t.world_x, t.world_z);
    ox = -pxOff;
    oy = -pyOff;
  }

  const proj = (wx, wz) => {
    const [dx, dy] = rawOffset(wx, wz);
    return [w / 2 + dx + ox, h / 2 + dy + oy];
  };

  // Track ribbon
  ctx.beginPath();
  pts.forEach((p, idx) => {
    const [sx, sy] = proj(p[0], p[1]);
    if (idx === 0) ctx.moveTo(sx, sy);
    else ctx.lineTo(sx, sy);
  });
  if (t.map_mapped_pct >= 85) ctx.closePath();
  ctx.strokeStyle = "#29354d";
  ctx.lineWidth = clamp(7 * Math.sqrt(mapView.zoom), 6, 13);
  ctx.lineJoin = "round";
  ctx.stroke();

  ctx.strokeStyle = "#526078";
  ctx.lineWidth = 2;
  ctx.stroke();

  // Start/Finish marker
  if (pts.length > 0) {
    const [sx, sy] = proj(pts[0][0], pts[0][1]);
    ctx.fillStyle = "#ffffff";
    ctx.fillRect(sx - 4, sy - 4, 8, 8);
  }

  // S2 / S3 Broadcast sector split markers & corner labels
  if (mapView.showLabels && pts.length >= 24) {
    [
      [t.s2_start_frac, "S2"],
      [t.s3_start_frac, "S3"],
    ].filter(([frac]) => typeof frac === "number" && frac > 0 && frac < 1).forEach(([frac, lbl]) => {
      const idx = Math.floor(frac * pts.length) % pts.length;
      const p = pts[idx];
      if (!p) return;
      const [sx, sy] = proj(p[0], p[1]);
      ctx.beginPath();
      ctx.arc(sx, sy, 3.5, 0, Math.PI * 2);
      ctx.fillStyle = "#64748b";
      ctx.fill();
      ctx.fillStyle = "#cbd5e1";
      ctx.font = "bold 9px monospace";
      ctx.textAlign = "center";
      ctx.fillText(lbl, sx, sy + 12);
    });
  }

  if (mapView.showLabels) {
    (t.corners || []).forEach((c) => {
      const [cx, cy] = proj(c.apex_world_x, c.apex_world_z);
      mapHitCorners.push({ x: cx, y: cy, ...c });
      ctx.fillStyle = t.next_corner && t.next_corner.id === c.id ? "#38bdf8" : "#cbd5e1";
      ctx.font = "bold 9.5px monospace";
      ctx.textAlign = "center";
      ctx.fillText(c.label, cx, cy - 6);
    });
  }

  // Yellow marshal zones
  (t.yellow_zones || []).forEach((frac) => {
    const idx = Math.floor(frac * pts.length) % pts.length;
    const p = pts[idx];
    if (p) {
      const [sx, sy] = proj(p[0], p[1]);
      ctx.beginPath();
      ctx.arc(sx, sy, 11, 0, Math.PI * 2);
      ctx.strokeStyle = "#f59e0b";
      ctx.lineWidth = 2.2;
      ctx.stroke();
    }
  });

  // Pit Rejoin Ghost Marker
  if (pts.length >= 24 && t.pit_rejoin_track_frac !== null && t.pit_rejoin_track_frac !== undefined) {
    const rIdx = Math.floor(((t.pit_rejoin_track_frac % 1 + 1) % 1) * pts.length) % pts.length;
    const rp = pts[rIdx];
    if (rp) {
      const [rx, ry] = proj(rp[0], rp[1]);
      ctx.save();
      ctx.setLineDash([3, 3]);
      ctx.beginPath();
      ctx.arc(rx, ry, 9, 0, Math.PI * 2);
      ctx.strokeStyle = "#22d3ee";
      ctx.lineWidth = 2;
      ctx.stroke();
      ctx.restore();
      ctx.fillStyle = "#22d3ee";
      ctx.font = "bold 9px monospace";
      ctx.textAlign = "center";
      ctx.fillText("PIT", rx, ry - 12);
    }
  }

  // 22 Car dots
  const cars = t.leaderboard || [];
  let playerDot = null;
  const showCodes = mapView.zoom >= 1.55 || cars.length <= 8;
  cars.forEach((c) => {
    if (c.world_x === 0 && c.world_z === 0) return;
    if (c.is_player) { playerDot = c; return; }
    const [sx, sy] = proj(c.world_x, c.world_z);
    mapHitCars.push({ x: sx, y: sy, ...c });
    ctx.beginPath();
    ctx.arc(sx, sy, c.pit_status > 0 ? 3.2 : 4.4, 0, Math.PI * 2);
    ctx.fillStyle = c.pit_status > 0 ? "#f59e0b" : TEAM_COLORS[c.team_id] || "#94a3b8";
    ctx.fill();
    if (showCodes && c.code) {
      ctx.fillStyle = "#e2e8f0";
      ctx.font = "bold 8.5px monospace";
      ctx.textAlign = "center";
      ctx.fillText(c.code, sx, sy - 7);
    }
  });

  if (playerDot) {
    const [px, py] = proj(playerDot.world_x, playerDot.world_z);
    mapHitCars.push({ x: px, y: py, ...playerDot });
    if (t.drs_active || t.drs_allowed) {
      ctx.beginPath();
      ctx.arc(px, py, 10, 0, Math.PI * 2);
      ctx.strokeStyle = t.drs_active ? "#22c55e" : "#38bdf8";
      ctx.lineWidth = 1.8;
      ctx.stroke();
    }
    ctx.beginPath();
    ctx.arc(px, py, 6.8, 0, Math.PI * 2);
    ctx.fillStyle = "#e10600";
    ctx.fill();
    ctx.strokeStyle = "#ffffff";
    ctx.lineWidth = 2;
    ctx.stroke();
  }
}

/* ---------- ask & PTT ---------- */
async function askQuestion(q, speak = true) {
  const clean = q.trim();
  if (!clean) return;
  await fetch("/ask", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ question: clean, speak }),
  }).catch(() => {});
}

$("ask-form").addEventListener("submit", (e) => {
  e.preventDefault();
  const q = $("q-in").value;
  $("q-in").value = "";
  askQuestion(q, true);
});

const pttBtn = $("b-ptt");
let pttDownAt = 0;
let pttLatched = false;
let pttActive = false;

function syncMicUiState(micState) {
  const rec = micState.includes("Recording");
  if (!rec && !pttLatched && pttBtn.classList.contains("latched")) {
    pttBtn.classList.remove("latched");
    pttBtn.textContent = "HOLD MIC";
  }
  if (!rec && micState.includes("Idle") && pttActive && performance.now() - pttDownAt > 500) {
    pttActive = false;
    pttLatched = false;
    pttBtn.classList.remove("held", "latched");
    pttBtn.textContent = "HOLD MIC";
  }
}

const setPtt = async (down, latched = false) => {
  pttActive = down;
  pttLatched = latched;
  pttBtn.classList.toggle("held", down);
  pttBtn.classList.toggle("latched", latched);
  pttBtn.textContent = latched ? "STOP MIC" : down ? "LISTENING" : "HOLD MIC";
  await fetch("/ptt", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ down }),
  }).catch(() => {});
};

pttBtn.addEventListener("pointerdown", (e) => {
  e.preventDefault();
  try { pttBtn.setPointerCapture(e.pointerId); } catch (_) {}
  if (pttLatched) { setPtt(false, false); return; }
  pttDownAt = performance.now();
  setPtt(true, false);
});
pttBtn.addEventListener("pointerup", (e) => {
  try { if (pttBtn.hasPointerCapture(e.pointerId)) pttBtn.releasePointerCapture(e.pointerId); } catch (_) {}
  if (!pttActive || pttLatched) return;
  if (performance.now() - pttDownAt < 220) {
    pttLatched = true;
    pttBtn.classList.add("latched");
    pttBtn.textContent = "STOP MIC";
  } else {
    setPtt(false, false);
  }
});
pttBtn.addEventListener("pointercancel", () => { if (pttActive && !pttLatched) setPtt(false, false); });
pttBtn.addEventListener("keydown", (e) => {
  if (e.key === " " || e.key === "Enter") {
    e.preventDefault();
    setPtt(!pttActive, !pttActive);
  }
});

// Map rotation toggle
$("b-map-rot").addEventListener("click", async () => {
  if (!loadedConfig) await fetchConfig();
  if (!loadedConfig) return;
  loadedConfig.features.map_rotate_with_car = !loadedConfig.features.map_rotate_with_car;
  await saveConfigObject(loadedConfig);
});

/* ---------- COMMAND DRAWER LOGIC ---------- */
function openDrawer() {
  $("drawer-backdrop").classList.remove("hidden");
  $("cmd-drawer").classList.remove("hidden");
  loadDrawerData();
}
function closeDrawer() {
  $("drawer-backdrop").classList.add("hidden");
  $("cmd-drawer").classList.add("hidden");
}

$("b-drawer").addEventListener("click", openDrawer);
$("b-drawer-close").addEventListener("click", closeDrawer);
$("drawer-backdrop").addEventListener("click", closeDrawer);
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    if (!$("drv-modal").classList.contains("hidden")) closeDriverInspector();
    else if (!$("cmd-drawer").classList.contains("hidden")) closeDrawer();
  }
});

document.querySelectorAll(".dtab").forEach((tab) => {
  tab.addEventListener("click", () => {
    const id = tab.getAttribute("data-tab");
    document.querySelectorAll(".dtab").forEach((t) => t.classList.remove("active"));
    document.querySelectorAll(".tab-pane").forEach((p) => p.classList.remove("active"));
    tab.classList.add("active");
    $("tab-" + id).classList.add("active");
    if (id === "corners") refreshCorners();
    if (id === "history") refreshHistory();
    if (id === "devices") refreshConnectInfo();
  });
});

async function fetchConfig() {
  const r = await fetch("/config");
  loadedConfig = await r.json();
  return loadedConfig;
}

async function saveConfigObject(cfg, msgElId) {
  const r = await fetch("/config", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(cfg),
  });
  const res = await r.json();
  if (msgElId) {
    const el = $(msgElId);
    el.textContent = res.ok ? "Saved" : (res.error || "Failed");
    setTimeout(() => { el.textContent = ""; }, 2400);
  }
  return res.ok;
}

async function refreshAudioDevices(cfg) {
  const r = await fetch("/audio/devices");
  const devs = await r.json();
  const inSel = $("a-input-dev");
  const outSel = $("a-output-dev");
  inSel.innerHTML = `<option value="">System Default Input</option>` + (devs.inputs || []).map((d) =>
    `<option value="${escHtml(d.id)}">${escHtml(d.name)}${d.is_default ? " (Default)" : ""}</option>`
  ).join("");
  outSel.innerHTML = `<option value="">System Default Output</option>` + (devs.outputs || []).map((d) =>
    `<option value="${escHtml(d.id)}">${escHtml(d.name)}${d.is_default ? " (Default)" : ""}</option>`
  ).join("");
  if (cfg) {
    inSel.value = cfg.audio.input_device || "";
    outSel.value = cfg.audio.output_device || "";
  }
}

function renderRouters(routers) {
  const list = $("routers-list");
  list.innerHTML = routers.map((r, idx) => `
    <div class="router-card" data-ridx="${idx}">
      <div class="router-head">
        <label class="row-inline"><input type="checkbox" class="r-en" ${r.enabled ? "checked" : ""} /> <b>${escHtml(r.name || r.id)}</b></label>
        <div class="row-inline">
          <button type="button" class="tb-btn r-test">Test API</button>
          <button type="button" class="tb-btn danger r-del">Remove</button>
        </div>
      </div>
      <div class="router-grid">
        <input type="text" class="r-name" value="${escHtml(r.name)}" placeholder="Provider Name" />
        <input type="text" class="r-model" value="${escHtml(r.model)}" placeholder="Model ID" />
        <input type="text" class="r-url" value="${escHtml(r.base_url)}" placeholder="https://.../v1" />
        <input type="password" class="r-key" value="${escHtml(r.api_key)}" placeholder="API Key (optional)" />
        <select class="r-role">
          <option value="fast" ${r.role === "fast" ? "selected" : ""}>Role: Fast</option>
          <option value="strategy" ${r.role === "strategy" ? "selected" : ""}>Role: Strategy</option>
        </select>
        <input type="number" class="r-timeout" value="${r.timeout_ms || 3500}" min="1000" max="20000" placeholder="Timeout ms" />
      </div>
      <div class="diag-box r-test-out">Not tested yet</div>
    </div>
  `).join("");

  list.querySelectorAll(".router-card").forEach((card) => {
    const idx = Number(card.getAttribute("data-ridx"));
    card.querySelector(".r-del").addEventListener("click", () => {
      loadedConfig.routers.splice(idx, 1);
      renderRouters(loadedConfig.routers);
    });
    card.querySelector(".r-test").addEventListener("click", async () => {
      const ep = readRouterCard(card, loadedConfig.routers[idx].id);
      const out = card.querySelector(".r-test-out");
      out.textContent = "Testing endpoint latency...";
      const r = await fetch("/api/test", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(ep),
      });
      const res = await r.json();
      out.textContent = res.ok
        ? `OK HTTP ${res.status} · ${res.ttft_ms}ms -> "${res.sample}"`
        : `ERR HTTP ${res.status} · ${res.ttft_ms}ms -> ${res.error}`;
    });
  });
}

function readRouterCard(card, id) {
  return {
    id: id || ("ep-" + Math.random().toString(36).slice(2, 7)),
    enabled: card.querySelector(".r-en").checked,
    name: card.querySelector(".r-name").value.trim(),
    model: card.querySelector(".r-model").value.trim(),
    base_url: card.querySelector(".r-url").value.trim(),
    api_key: card.querySelector(".r-key").value.trim(),
    role: card.querySelector(".r-role").value,
    timeout_ms: Number(card.querySelector(".r-timeout").value) || 3500,
  };
}

async function loadDrawerData() {
  const cfg = await fetchConfig();
  const f = cfg.features;
  $("f-radio-master").checked = f.radio_master;
  $("f-radio-fx").checked = cfg.audio.radio_fx;
  $("f-spotter").checked = f.spotter;
  $("f-corner-callouts").checked = f.corner_callouts;
  $("f-pit-strategy").checked = f.pit_strategy;
  $("f-tyre-wear").checked = f.tyre_temp_wear;
  $("f-fuel-ers").checked = f.fuel_ers_alerts;
  $("f-damage").checked = f.damage_alerts;
  $("f-sc-vsc").checked = f.sc_vsc_delta;
  $("f-rival-pit").checked = f.rival_pit_penalties;
  $("f-hazards").checked = f.track_hazards;
  $("f-lap-brief").checked = f.lap_ai_briefing;
  $("f-position-updates").checked = f.position_race_updates !== false;
  $("f-map-rot").checked = f.map_rotate_with_car;
  $("f-remote-mic").checked = f.allow_remote_mic_chat;
  $("f-tray-close").checked = f.low_ram_tray_on_close;
  $("f-corner-lead").value = f.corner_lead_m;
  $("lbl-corner-lead").textContent = `${f.corner_lead_m} m`;

  await refreshAudioDevices(cfg);
  $("a-cap-mode").value = cfg.audio.capture_mode || "ptt";
  $("a-ptt-key").value = (cfg.audio.ptt_key_codes || [86, 120]).join(",");
  $("a-preamp").value = cfg.audio.preamp_gain_db;
  $("lbl-preamp").textContent = `+${cfg.audio.preamp_gain_db} dB`;
  $("a-vad").value = cfg.audio.vad_threshold_db;
  $("lbl-vad").textContent = `${cfg.audio.vad_threshold_db} dB`;
  $("a-hang").value = cfg.audio.hang_ms;
  $("lbl-hang").textContent = `${cfg.audio.hang_ms} ms`;
  $("a-stt-engine").value = cfg.audio.stt_engine || "auto";
  $("a-stt-lang").value = cfg.audio.stt_primary_lang || "auto";
  $("a-whisper-model").value = cfg.audio.whisper_model || "whisper-large-v3-turbo";
  $("a-whisper-url").value = cfg.audio.whisper_base_url || "";
  $("a-whisper-key").value = cfg.audio.whisper_api_key || "";
  $("a-tts-vol").value = Math.round((cfg.audio.tts_volume || 1.0) * 100);
  $("lbl-tts-vol").textContent = `${$("a-tts-vol").value}%`;
  $("a-alert-vol").value = Math.round((cfg.audio.alert_volume || 0.85) * 100);
  $("lbl-alert-vol").textContent = `${$("a-alert-vol").value}%`;

  $("s-udp-port").value = cfg.udp_port;
  $("s-web-port").value = cfg.web_port;
  renderRouters(cfg.routers || []);
}

$("f-corner-lead").addEventListener("input", (e) => { $("lbl-corner-lead").textContent = `${e.target.value} m`; });
$("a-preamp").addEventListener("input", (e) => { $("lbl-preamp").textContent = `+${e.target.value} dB`; });
$("a-vad").addEventListener("input", (e) => { $("lbl-vad").textContent = `${e.target.value} dB`; });
$("a-hang").addEventListener("input", (e) => { $("lbl-hang").textContent = `${e.target.value} ms`; });
$("a-tts-vol").addEventListener("input", (e) => { $("lbl-tts-vol").textContent = `${e.target.value}%`; });
$("a-alert-vol").addEventListener("input", (e) => { $("lbl-alert-vol").textContent = `${e.target.value}%`; });

$("b-save-features").addEventListener("click", async () => {
  if (!loadedConfig) await fetchConfig();
  const f = loadedConfig.features;
  f.radio_master = $("f-radio-master").checked;
  loadedConfig.audio.radio_fx = $("f-radio-fx").checked;
  f.spotter = $("f-spotter").checked;
  f.corner_callouts = $("f-corner-callouts").checked;
  f.pit_strategy = $("f-pit-strategy").checked;
  f.tyre_temp_wear = $("f-tyre-wear").checked;
  f.fuel_ers_alerts = $("f-fuel-ers").checked;
  f.damage_alerts = $("f-damage").checked;
  f.sc_vsc_delta = $("f-sc-vsc").checked;
  f.rival_pit_penalties = $("f-rival-pit").checked;
  f.track_hazards = $("f-hazards").checked;
  f.lap_ai_briefing = $("f-lap-brief").checked;
  f.position_race_updates = $("f-position-updates").checked;
  f.map_rotate_with_car = $("f-map-rot").checked;
  f.allow_remote_mic_chat = $("f-remote-mic").checked;
  f.low_ram_tray_on_close = $("f-tray-close").checked;
  f.corner_lead_m = Number($("f-corner-lead").value);
  await saveConfigObject(loadedConfig, "msg-features");
});

$("b-refresh-devs").addEventListener("click", () => refreshAudioDevices(loadedConfig));
$("b-test-beep").addEventListener("click", () => fetch("/audio/test-beep", { method: "POST" }));
$("b-test-voice").addEventListener("click", () => fetch("/audio/test-voice", { method: "POST" }));

$("b-test-mic").addEventListener("click", async () => {
  const out = $("mic-test-out");
  out.textContent = "Recording 3.0s from selected microphone... speak now!";
  const r = await fetch("/audio/test-mic", { method: "POST" });
  const res = await r.json();
  if (res.ok) {
    out.textContent = `PASS (${res.device_name}) · Peak ${res.peak_db.toFixed(1)} dB | RMS ${res.rms_db.toFixed(1)} dB | ${res.engine} -> "${res.transcript}"`;
  } else {
    out.textContent = `CHECK FAILED (${res.device_name || "Mic"}) · Peak ${(res.peak_db ?? -96).toFixed(1)} dB -> ${res.error}`;
  }
});

$("b-save-audio").addEventListener("click", async () => {
  if (!loadedConfig) await fetchConfig();
  const a = loadedConfig.audio;
  a.input_device = $("a-input-dev").value;
  a.output_device = $("a-output-dev").value;
  a.capture_mode = $("a-cap-mode").value;
  a.ptt_key_codes = $("a-ptt-key").value.split(",").map(Number).filter(Boolean);
  a.preamp_gain_db = Number($("a-preamp").value);
  a.vad_threshold_db = Number($("a-vad").value);
  a.hang_ms = Number($("a-hang").value);
  a.stt_engine = $("a-stt-engine").value;
  a.stt_primary_lang = $("a-stt-lang").value;
  a.whisper_model = $("a-whisper-model").value.trim();
  a.whisper_base_url = $("a-whisper-url").value.trim();
  a.whisper_api_key = $("a-whisper-key").value.trim();
  a.tts_volume = Number($("a-tts-vol").value) / 100;
  a.alert_volume = Number($("a-alert-vol").value) / 100;
  await saveConfigObject(loadedConfig, "msg-audio");
});

$("b-add-router").addEventListener("click", () => {
  if (!loadedConfig) return;
  loadedConfig.routers.push({
    id: "custom-" + Date.now(),
    name: "New OpenAI-Compatible API",
    base_url: "http://127.0.0.1:20128/v1",
    api_key: "",
    model: "meta-llama/llama-3.3-70b-instruct",
    role: "fast",
    enabled: true,
    timeout_ms: 4000,
  });
  renderRouters(loadedConfig.routers);
});

$("b-save-apis").addEventListener("click", async () => {
  if (!loadedConfig) await fetchConfig();
  const cards = document.querySelectorAll("#routers-list .router-card");
  loadedConfig.routers = Array.from(cards).map((c, idx) =>
    readRouterCard(c, loadedConfig.routers[idx] ? loadedConfig.routers[idx].id : null)
  );
  await saveConfigObject(loadedConfig, "msg-apis");
});

async function refreshCorners() {
  const r = await fetch("/corners");
  const data = await r.json();
  const cs = data.corners || [];
  const tb = $("corners-body");
  if (cs.length === 0) {
    tb.innerHTML = '<tr><td colspan="9" class="empty-cell">No corners mapped yet. Drive onto the circuit to map turns.</td></tr>';
    return;
  }
  tb.innerHTML = cs.map((c) => `
    <tr>
      <td>${escHtml(c.label)}</td>
      <td>${escHtml(c.direction)}</td>
      <td>S${c.sector}</td>
      <td>${c.brake_start_m !== null ? Math.round(c.brake_start_m) + "m" : "-"}</td>
      <td>${c.target_gear !== null ? "G" + c.target_gear : "-"}</td>
      <td>${c.ref_apex_kmh !== null ? c.ref_apex_kmh + " km/h" : "-"}</td>
      <td>${c.last_apex_kmh !== null ? c.last_apex_kmh + " km/h" : "-"}</td>
      <td>${c.delta_ms !== null ? (c.delta_ms >= 0 ? "+" : "") + (c.delta_ms / 1000).toFixed(2) + "s" : "-"}</td>
      <td><input type="checkbox" class="c-voice-tog" data-cid="${c.id}" ${c.voice_enabled ? "checked" : ""} /></td>
    </tr>
  `).join("");
  tb.querySelectorAll(".c-voice-tog").forEach((chk) => {
    chk.addEventListener("change", async () => {
      await fetch("/corners/toggle", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ id: Number(chk.getAttribute("data-cid")), enabled: chk.checked }),
      });
    });
  });
}

$("b-refresh-corners").addEventListener("click", refreshCorners);
$("b-reset-corners").addEventListener("click", async () => {
  await fetch("/corners/reset", { method: "POST" });
  refreshCorners();
});

async function refreshHistory() {
  const r = await fetch("/history");
  const h = await r.json();
  const box = $("hist-content");
  if (activeHistKind === "radio") {
    const items = h.radio || [];
    box.innerHTML = items.length ? items.map((m) => `
      <div class="msg ${m.role === "driver" ? "drv" : "eng"}">
        <span class="msg-who">${m.role === "driver" ? "DRIVER" : "RYAN UK"} · ${escHtml(m.timestamp)}</span>
        <span class="msg-meta">${escHtml(m.meta || "")}${m.raw_stt ? ` (raw: ${escHtml(m.raw_stt)})` : ""}</span>
        <div class="msg-txt">${escHtml(m.text)}</div>
      </div>
    `).join("") : '<div class="diag-box">No radio history recorded yet.</div>';
  } else if (activeHistKind === "laps") {
    const laps = h.laps || [];
    box.innerHTML = laps.length ? `<div class="table-wrap"><table class="data-tbl">
      <thead><tr><th>LAP</th><th>TIME</th><th>S1</th><th>S2</th><th>S3</th><th>TYRE</th><th>WEAR</th><th>FUEL</th><th>POS</th></tr></thead>
      <tbody>${laps.map((l) => `<tr>
        <td>${l.lap_num}${l.invalid ? "*" : ""}</td>
        <td>${escHtml(l.lap_time_fmt)}</td>
        <td>${l.s1_ms ? (l.s1_ms / 1000).toFixed(3) : "-"}</td>
        <td>${l.s2_ms ? (l.s2_ms / 1000).toFixed(3) : "-"}</td>
        <td>${l.s3_ms ? (l.s3_ms / 1000).toFixed(3) : "-"}</td>
        <td>${escHtml(l.compound)}</td>
        <td>${Math.round(l.max_wear_pct)}%</td>
        <td>${l.fuel_in_tank_kg.toFixed(1)}kg</td>
        <td>P${l.position}</td>
      </tr>`).join("")}</tbody></table></div>` : '<div class="diag-box">No completed laps recorded yet.</div>';
  } else {
    const diags = h.diagnostics || [];
    box.innerHTML = diags.length ? diags.map((d) => `
      <div class="diag-box">[${escHtml(d.timestamp)}] [${escHtml(d.level)} · ${escHtml(d.category)}] ${escHtml(d.message)}</div>
    `).join("") : '<div class="diag-box">No diagnostics logged yet.</div>';
  }
}

document.querySelectorAll(".hist-sub").forEach((b) => {
  b.addEventListener("click", () => {
    activeHistKind = b.getAttribute("data-hkind");
    document.querySelectorAll(".hist-sub").forEach((x) => x.classList.remove("active"));
    b.classList.add("active");
    refreshHistory();
  });
});

$("b-refresh-hist").addEventListener("click", refreshHistory);
$("b-clear-hist").addEventListener("click", async () => {
  await fetch("/history/clear", { method: "POST" });
  refreshHistory();
});

async function refreshConnectInfo() {
  const r = await fetch("/connect-info");
  const info = await r.json();
  $("qr-img").src = "/qr.svg?url=" + encodeURIComponent(info.primary_url);
  $("urls-list").innerHTML = (info.urls || []).map((u) => {
    const w = u + (u.includes("?") ? "&" : "?") + "layout=cockpit";
    return `<li><a href="${escHtml(u)}" target="_blank" rel="noopener">${escHtml(u)}</a> &nbsp;|&nbsp; <a href="${escHtml(w)}" target="_blank" rel="noopener">Cockpit Mode</a></li>`;
  }).join("");
}

$("b-save-ports").addEventListener("click", async () => {
  if (!loadedConfig) await fetchConfig();
  loadedConfig.udp_port = Number($("s-udp-port").value) || 20777;
  loadedConfig.web_port = Number($("s-web-port").value) || 8765;
  await saveConfigObject(loadedConfig, "msg-ports");
});

/* ---------- WebSocket + SSE fallback ---------- */
let cachedFullPayload = null;
let hydratingState = false;
let wsInstance = null;
let esInstance = null;
let wsFailures = 0;
let reconnectTimer = null;
let wasStreamOffline = false;

function mergeDeltaPayload(parsed) {
  if (!parsed || !parsed.partial) {
    cachedFullPayload = parsed;
    return parsed;
  }
  if (!cachedFullPayload) {
    if (!hydratingState) {
      hydratingState = true;
      fetch("/state")
        .then((r) => r.json())
        .then((full) => {
          cachedFullPayload = full;
          renderState(full);
        })
        .catch(() => {})
        .finally(() => { hydratingState = false; });
    }
    return null;
  }
  const merged = { ...cachedFullPayload, ...parsed };
  const omitted = Array.isArray(parsed.omitted) ? parsed.omitted : [];
  if (parsed.telemetry && cachedFullPayload.telemetry) {
    const t = { ...parsed.telemetry };
    if (omitted.includes("leaderboard")) t.leaderboard = cachedFullPayload.telemetry.leaderboard;
    if (omitted.includes("corners")) t.corners = cachedFullPayload.telemetry.corners;
    if (omitted.includes("track_outline")) t.track_outline = cachedFullPayload.telemetry.track_outline;
    if (omitted.includes("final_classification")) t.final_classification = cachedFullPayload.telemetry.final_classification;
    if (omitted.includes("programme_laps") && t.programme?.stint && cachedFullPayload.telemetry.programme?.stint) {
      t.programme = {
        ...t.programme,
        stint: {
          ...t.programme.stint,
          laps: cachedFullPayload.telemetry.programme.stint.laps,
        },
      };
    }
    merged.telemetry = t;
  }
  if (omitted.includes("radio_log")) merged.radio_log = cachedFullPayload.radio_log;
  if (omitted.includes("config")) merged.config = cachedFullPayload.config;
  if (omitted.includes("features")) merged.features = cachedFullPayload.features;
  if (omitted.includes("devices")) merged.devices = cachedFullPayload.devices;
  if (omitted.includes("mic")) merged.mic = cachedFullPayload.mic;
  cachedFullPayload = merged;
  return merged;
}

let pendingRender = null;
let renderScheduled = false;
function flushRender() {
  renderScheduled = false;
  const p = pendingRender;
  pendingRender = null;
  if (p) {
    try { renderState(p); } catch (err) { console.error("Stream render error:", err); }
  }
}
function scheduleRender(full) {
  pendingRender = full;
  if (document.hidden) { flushRender(); return; }
  if (!renderScheduled) {
    renderScheduled = true;
    requestAnimationFrame(flushRender);
  }
}

function handleStreamMessage(raw) {
  try {
    if (wasStreamOffline) {
      wasStreamOffline = false;
      fetchConfig().catch(() => {});
    }
    const parsed = JSON.parse(raw);
    const full = mergeDeltaPayload(parsed);
    if (full) scheduleRender(full);
  } catch (err) {
    console.error("Stream render error:", err);
  }
}

function markStreamOffline() {
  wasStreamOffline = true;
  const conn = $("pill-conn");
  if (conn) {
    conn.textContent = "SERVER OFFLINE";
    conn.className = "meta-pill crit";
  }
}

function connectSseFallback() {
  if (esInstance) { try { esInstance.close(); } catch (_) {} }
  const es = new EventSource("/events");
  esInstance = es;
  es.onmessage = (ev) => handleStreamMessage(ev.data);
  es.onerror = markStreamOffline;
}

function connectWebSocket() {
  if (!("WebSocket" in window) || wsFailures >= 3) {
    connectSseFallback();
    return;
  }
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  const ws = new WebSocket(`${proto}//${location.host}/ws`);
  wsInstance = ws;
  let opened = false;
  ws.onopen = () => { opened = true; wsFailures = 0; };
  ws.onmessage = (ev) => handleStreamMessage(ev.data);
  ws.onerror = () => { if (!opened) wsFailures++; };
  ws.onclose = () => {
    wsInstance = null;
    if (!opened) wsFailures++;
    markStreamOffline();
    if (reconnectTimer) clearTimeout(reconnectTimer);
    if (wsFailures >= 3) connectSseFallback();
    else reconnectTimer = setTimeout(connectWebSocket, Math.min(2000, 150 * Math.pow(2, wsFailures)));
  };
}

fetchConfig().catch(() => {});
fetch("/state").then((r) => r.json()).then((d) => {
  const full = mergeDeltaPayload(d);
  if (full) renderState(full);
}).catch(() => {});
connectWebSocket();
