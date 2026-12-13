# F1 2020 Pit-Wall Desktop App & Live Browser HUD

**Created by [M Gilank Putra Ramadhan (`@gilank-dev`)](https://github.com/gilank-dev)** · **Free for Personal Use** · **Bring Your Own API Key (BYOK)**

[![Release](https://img.shields.io/badge/release-v1.0.0-a3e635?style=flat-square)](https://github.com/gilank-dev/F1-2020-PitWall/releases/tag/v1.0.0)
[![Author](https://img.shields.io/badge/author-gilank--dev-38bdf8?style=flat-square)](https://github.com/gilank-dev)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-111827?style=flat-square)](https://github.com/gilank-dev/F1-2020-PitWall/releases)
[![License](https://img.shields.io/badge/license-All%20Rights%20Reserved%20(Free%20Personal%20Use)-e10600?style=flat-square)](./LICENSE)

Single-executable native Windows desktop telemetry application, bilingual AI race engineer, and live WebSocket LAN/Tablet Pit-Wall HUD for **Codemasters F1 2020**.

> **100% Free to Use — Just Plug In Your Own API Key.**
> All proactive race-engineer radio callouts work **offline with zero LLM tokens**. External AI/LLM providers are optional and configured locally with your own API key. No personal API keys are included in this repo.

---

## Download (Ready to Run)

Download the latest portable Windows x64 package from the official release page:

- **Official Release:** [F1 2020 Pit-Wall v1.0.0 (Windows x64)](https://github.com/gilank-dev/F1-2020-PitWall/releases/tag/v1.0.0)
- **Verify Integrity:** Check `SHA256SUMS.txt` attached to the release.

> Only download from `github.com/gilank-dev/F1-2020-PitWall`. Unauthorized re-uploads and mirrors are not permitted.

---

## Key Features

- **Portable Single Binary (`F1-PitWall.exe`)**: Zero Python, zero Node.js, and zero `ffmpeg.exe` required. Double-click `F1-PitWall.exe` directly or run `Install_F1_PitWall.bat` to create Desktop/Start Menu shortcuts and Windows Firewall rules cleanly.
- **4 Adaptive Layouts + Auto Mode (Desktop, Tablet & Phone)**:
  - **`Race`**: Standings tower, enlarged HiDPI interactive 2D circuit map, sweeping RPM dial, F1 cutaway car, lap delta/sectors, rival duel, strategy, and integrated Team Radio panel.
  - **`Cockpit`**: High-contrast, large-format driver display built for quick glances mid-lap.
  - **`Timing`**: Multi-column 22-car timing table with instant filters (`ALL`, `FASTEST`, `SECTORS`, `PIT/PEN`, `TOP 10`, `RIVALS`) and clickable Driver Inspector modal.
  - **`Car`**: Interactive 21-zone F1 cutaway diagram paired with full **Vehicle Systems & Setup** telemetry (`Powertrain`, `ERS & Fuel`, `Chassis Motion & Suspension`, `Car Setup`).
  - Responsive across ultrawide/desktop, laptop (`1366x768`, `1280x720`), tablet (`1024x768`, `768x1024`), phone portrait (`390x844`), and phone landscape (`844x390`).
- **Always-On Telemetry Strip**: Weather (track/air temp, rain ETA, forecast chips), live G-Force vector meter (`Lat` / `Lon` / `Vert`), session time/lap progress, and local clock.
- **Interactive HiDPI 2D Circuit Map**: Scroll to zoom, drag to pan, `Follow` player car, toggle `Labels` (`S2`/`S3` splits & turns), `North-Up` / `Car-Up`, hover tooltips, Pit Rejoin ghost marker, Yellow Flag zones, and click any car dot to inspect full driver stats.
- **Borderless Fullscreen & Low-RAM Tray Mode**: Press `F` / `F11` (or click **Fullscreen**) for borderless fullscreen. Click **Tray** (or close the window) while gaming to free WebView RAM while UDP telemetry, voice race engineer, and the LAN browser server stay active.
- **Zero-Token Automatic Pit-Wall Radio**: Proactive callouts (flags, SC/VSC, tyre swaps, pit entries/exits, rival battles, sector/lap appreciation, damage, fuel/ERS, corner guidance) run deterministically from live telemetry with zero LLM tokens.
- **Bilingual Speech Pipeline**:
  - Real Windows WASAPI **Input Microphone** and **Output Speaker/Headset** selector + live dBFS VU meter + built-in **Record 3s Mic & STT Test**.
  - `300 ms` pre-roll + `700 ms` hang-time + `85 Hz` high-pass filter + preamp gain (`0..+24 dB`).
  - Understands **Indonesian and English**; replies in **British F1 English (`en-GB-RyanNeural`)** with pure-Rust FIA Tetra Radio EQ and Riedel squelch chirps.
- **Exact F1 2020 Telemetry Fidelity (All 10 UDP Packets, Zero Fake Data)**:
  - Offline/awaiting-UDP state displays clean `-` / `0` values with no fabricated placeholder telemetry.
  - Automatic **Corner-by-Corner Telemetry Learner (`T1..Tn`)**, configurable AI providers (`data/config.json`), and persisted **History** archive (`Radio Log`, `Lap Telemetry`, `Diagnostics`).

---

## Bring Your Own API Key (BYOK Setup)

This app works **right out of the box** for telemetry, timing, maps, and zero-token automatic radio callouts. To enable AI-powered Q&A (via Mic or Chat) with your own OpenAI-compatible provider (OpenAI, Groq, OpenRouter, Ollama, 9Router, etc.):

### Option 1 — Via App UI (Recommended)
1. Launch `F1-PitWall.exe`.
2. Open **Settings -> APIs & LLMs**.
3. Click **+ Add Provider**, enter your `Base URL`, `Model`, and **your own API key**.
4. Click **Save Providers**.

### Option 2 — Via Config File
1. Copy [`data/config.example.json`](./data/config.example.json) to `data/config.json`.
2. Fill in your `base_url`, `model`, and **your own `api_key`** (optional: `whisper_api_key` for Whisper STT).
3. `data/config.json` stays strictly local on your machine and is git-ignored so your key is never committed.

> **Security Note:** Remote/LAN browser devices see API keys redacted as `********`.

---

## Quick Start & F1 2020 In-Game Setup

1. Launch `F1-PitWall.exe` (or run `Install_F1_PitWall.bat` to install into `%LOCALAPPDATA%\F1-PitWall`).
2. In **F1 2020 -> Settings -> Telemetry Settings**:
   - **UDP Telemetry**: `On`
   - **UDP Broadcast Mode**: `Off` (or `On` if sharing on LAN)
   - **UDP IP Address**: `127.0.0.1`
   - **UDP Port**: `20777`
   - **UDP Send Rate**: `60Hz` (or `20Hz`)
   - **UDP Format**: `2020`
3. Open **Settings -> Tablet & QR** to connect your tablet or phone over Wi-Fi / Tailscale.

### Running Headless / Browser-Only

```bat
F1-PitWall.exe --headless
```

### Build from Source

Requires Rust (Edition 2024) on Windows:

```bat
cargo test -- --skip live_ryan_uk_tts
cargo build --release
```

### Uninstall

Run `Uninstall_F1_PitWall.bat` to remove shortcuts and firewall rules. Delete `%LOCALAPPDATA%\F1-PitWall` (or the portable folder) if you also want to clear saved config/history.

---

## Copyright, Attribution & Anti-Plagiarism

**Copyright © 2026 M Gilank Putra Ramadhan ([`gilank-dev`](https://github.com/gilank-dev)). All Rights Reserved.**

This software is provided **free for personal, non-commercial use**. Please read [`LICENSE`](./LICENSE) and [`NOTICE.md`](./NOTICE.md) before sharing or modifying:

- **Allowed:** Download and use free for personal sim-racing with your own API key, and share links to this official GitHub repository.
- **Not Allowed (without written permission):** Re-uploading/mirroring as your own, removing the author's name/credit, claiming authorship, or selling/monetizing this software or derivative works.

*Disclaimer: Independent fan-made project. Not affiliated with, endorsed by, or sponsored by Formula 1, FIA, Codemasters, or Electronic Arts.*
