# F1 2020 Pit-Wall Desktop App & Live Browser HUD

**Created by [M Gilank Putra Ramadhan (`gilank-dev`)](https://github.com/gilank-dev)** | Free for Personal Use | Bring Your Own API Key (BYOK)

[![Release](https://img.shields.io/badge/release-v1.2.0-a3e635?style=flat-square)](https://github.com/gilank-dev/F1-2020-PitWall/releases/tag/v1.2.0)
[![Author](https://img.shields.io/badge/author-gilank--dev-38bdf8?style=flat-square)](https://github.com/gilank-dev)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-111827?style=flat-square)](https://github.com/gilank-dev/F1-2020-PitWall/releases)
[![License](https://img.shields.io/badge/license-All%20Rights%20Reserved-e10600?style=flat-square)](./LICENSE)

Native Windows desktop telemetry app, bilingual AI race engineer, and live WebSocket Pit-Wall HUD for **Codemasters F1 2020**. Single executable (`F1-PitWall.exe`), zero Python, zero Node.js, zero `ffmpeg.exe`.

Free to use for personal sim-racing. Proactive radio callouts run locally with zero LLM tokens. If you want AI Q&A via Mic or Chat, plug in your own API key. No personal API keys are included in this repo.

## Previews

| Home & Practice Aero Launchpad | Race Layout |
| :---: | :---: |
| ![Home screen preview](docs/screenshots/home.png) | ![Race layout preview](docs/screenshots/race.png) |

| Car Layout + Live Trace & Aero | Timing Layout |
| :---: | :---: |
| ![Car layout preview](docs/screenshots/car.png) | ![Timing layout preview](docs/screenshots/timing.png) |

| Tablet / Mobile Home |
| :---: |
| ![Tablet preview](docs/screenshots/tablet.png) |

*Note: Screenshots show simulated telemetry data rendered by the actual HUD.*

## Download

Get the portable Windows x64 build from the official release page:

- [F1 2020 Pit-Wall v1.2.0 (Windows x64)](https://github.com/gilank-dev/F1-2020-PitWall/releases/tag/v1.2.0)
- Check file integrity using `SHA256SUMS.txt` attached to the release.
- Full Documentation & Settings Guide (Bahasa Indonesia): [https://gilank-dev.github.io/F1-2020-PitWall/](https://gilank-dev.github.io/F1-2020-PitWall/) (source: [`docs/index.html`](./docs/index.html)).

Only download from `github.com/gilank-dev/F1-2020-PitWall`. Unauthorized re-uploads and mirrors are not allowed.

## Features

- **Portable Single Binary (`F1-PitWall.exe`)**: Double-click to run directly (with embedded Windows F1 application icon), or run `Install_F1_PitWall.bat` to create Desktop and Start Menu shortcuts plus Windows Firewall rules.
- **Pit-Wall Home Screen & Session Programmes**:
  - Dedicated `Home` launchpad (`Home | Cockpit | Race | Timing | Car | Auto`) with optional `Auto-enter HUD when live UDP starts`, Tablet QR pairing, Mic/Voice checks, and Recent Session History.
  - **Session Mode Switcher (`Practice` | `Qualifying` | `Race`)** with `Auto-sync from UDP`.
  - **4 Practice Programmes**: **Aero Balance** (high-speed vs low-speed understeer/oversteer balance with concrete `Front Wing` / `Rear Wing` click guidance), **Tyre Endurance** (per-wheel wear/lap & stint life), **Fuel / Lap** (`kg/lap` burn + 25%/50%/session fuel calculator), and **1-Stint Opt** (lap-by-lap stint table, pace deg, optimal box lap).
- **4 Layouts + Auto Mode**:
  - `Race`: Standings tower, HiDPI 2D track map, RPM dial, F1 cutaway car, lap delta/sectors, rival duel, strategy, and Team Radio panel.
  - `Cockpit`: High-contrast large numbers for quick glances while driving.
  - `Timing`: 22-car multi-column timing table with filters (`ALL`, `FASTEST`, `SECTORS`, `PIT/PEN`, `TOP 10`, `RIVALS`) and clickable Driver Inspector modal.
  - `Car`: Interactive 21-zone F1 cutaway, Vehicle Systems & Setup cards, and a real-time HiDPI `LIVE TRACE` chart (Speed, Throttle, Brake).
  - Responsive across desktop, laptop (`1366x768`, `1280x720`), tablet (`1024x768`, `768x1024`), phone portrait (`390x844`), and phone landscape (`844x390`).
- **Always-On Telemetry Strip**: Weather (track/air temp, rain ETA, forecast chips), live G-Force vector meter (`Lat`, `Lon`, `Vert`), session time/lap progress, and local clock.
- **Interactive HiDPI 2D Circuit Map**: Zoom, pan, `Follow`, `Labels` (`S2`/`S3` splits and turns), `North-Up` / `Car-Up`, hover tooltips, Pit Rejoin marker, Yellow Flag zones, and clickable car dots.
- **CSV Export & Update Check**: Export persisted `laps`, `radio`, or `diag` history to CSV directly from `Settings -> History`. The app checks GitHub Releases on startup and shows a topbar pill when a newer version is out.
- **Borderless Fullscreen & Tray Mode**: Press `F` or `F11` (or click `Fullscreen`). Click `Tray` to free WebView RAM while UDP telemetry, voice radio, and the LAN web server keep running.
- **Zero-Token Radio & Bilingual Voice**: Proactive callouts across 4 priority tiers (`Tier 0` urgent interrupts like spotter/puncture/impact/spin/wrong-way through `Tier 3` ambient check-ins) with a Shuffle-Bag non-repeating phrase engine and deterministic telemetry templates. Mic input understands Indonesian and English; replies use British F1 English (`en-GB-RyanNeural`) with pure-Rust radio EQ.
- **No Fake Offline Data**: Displays clean `-` and `0` values until real F1 2020 UDP telemetry arrives.

## Bring Your Own API Key (BYOK)

Telemetry, timing, maps, and automatic pit-wall radio work without any API key. To enable AI Q&A with your own OpenAI-compatible provider (OpenAI, Groq, OpenRouter, Ollama, 9Router, etc.):

### Option 1: App UI (recommended)
1. Launch `F1-PitWall.exe`.
2. Open `Settings -> APIs & LLMs`.
3. Click `+ Add Provider`, enter `Base URL`, `Model`, and your own API key.
4. Click `Save Providers`.

### Option 2: Config file
1. Copy [`data/config.example.json`](./data/config.example.json) to `data/config.json`.
2. Fill in `base_url`, `model`, and your own `api_key` (optional: `whisper_api_key` for Whisper STT).
3. `data/config.json` stays local and is ignored by Git.

Remote LAN browsers always see API keys masked as `********`.

## F1 2020 Setup

1. Open **F1 2020 -> Settings -> Telemetry Settings**.
2. Set **UDP Telemetry**: `On`
3. Set **UDP Broadcast Mode**: `Off` (or `On` for LAN sharing)
4. Set **UDP IP Address**: `127.0.0.1`
5. Set **UDP Port**: `20777`
6. Set **UDP Send Rate**: `60Hz` (or `20Hz`)
7. Set **UDP Format**: `2020`
8. Open `Settings -> Tablet & QR` in the app to view the dashboard on your tablet or phone over Wi-Fi or Tailscale.

Headless mode:

```bat
F1-PitWall.exe --headless
```

## Windows SmartScreen Notice

Because `F1-PitWall.exe` is an independent unsigned Windows binary, Windows Defender SmartScreen may show **"Windows protected your PC"** on first run.

1. Verify the SHA-256 hash matches `SHA256SUMS.txt` from the official release:
   ```powershell
   Get-FileHash .\F1-PitWall.exe -Algorithm SHA256
   ```
2. Click **More info**, then click **Run anyway**.

You can also inspect the full source code in this repository or build it yourself.

## FAQ

- **Do I have to pay or use the creator's API key?** No. The app is free for personal use, and no personal API keys are bundled. Bring your own key if you want AI chat/Q&A.
- **Does it work if I do not set up an API key?** Yes. All telemetry, maps, timing tower, car diagnostics, CSV export, and proactive pit-wall radio callouts run with zero LLM tokens.
- **Why does the dashboard show `-` and `0`?** It is waiting for F1 2020 UDP packets on port `20777`. Start a session with UDP Format set to `2020`.
- **My tablet cannot open the URL.** Make sure both devices are on the same Wi-Fi (or Tailscale), and that `Install_F1_PitWall.bat` (or Windows Firewall) allows TCP port `8765`.
- **Can I uninstall cleanly?** Run `Uninstall_F1_PitWall.bat` to remove shortcuts and firewall rules. Delete `%LOCALAPPDATA%\F1-PitWall` (or the portable folder) to clear local config and history.

## Build from Source

Requires Rust (Edition 2024) on Windows:

```bat
cargo test -- --skip live_ryan_uk_tts
cargo build --release
```

GitHub Actions automatically runs tests on every push to `main` (`.github/workflows/ci.yml`) and publishes Windows release builds on every `v*.*.*` tag (`.github/workflows/release.yml`).

## Copyright & Anti-Plagiarism

**Copyright (c) 2026 M Gilank Putra Ramadhan ([`gilank-dev`](https://github.com/gilank-dev)). All Rights Reserved.**

Free for personal, non-commercial use. See [`LICENSE`](./LICENSE) and [`NOTICE.md`](./NOTICE.md) for full terms.

- Allowed: download and use for personal sim-racing with your own API key, and link to this repository.
- Not allowed without written permission: re-uploading or mirroring as your own, removing the author's credit, claiming authorship, or selling/monetizing this software or modified copies.

*Independent fan-made project. Not affiliated with Formula 1, FIA, Codemasters, or Electronic Arts.*
