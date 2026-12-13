# F1 2020 Pit-Wall Desktop App & Live Browser HUD

Single-executable native Windows desktop telemetry application, bilingual AI race engineer, and live WebSocket LAN/Tablet Pit-Wall HUD for **Codemasters F1 2020**.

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
- **Zero-Token Automatic Pit-Wall Radio**: Proactive callouts (flags, SC/VSC, tyre swaps, pit entries/exits, rival battles, sector/lap appreciation, damage, fuel/ERS, corner guidance) run deterministically from live telemetry with zero LLM tokens. External OpenAI-compatible AI/LLMs are called only when you ask via Mic or Chat.
- **Bilingual Speech Pipeline**:
  - Real Windows WASAPI **Input Microphone** and **Output Speaker/Headset** selector + live dBFS VU meter + built-in **Record 3s Mic & STT Test**.
  - `300 ms` pre-roll + `700 ms` hang-time + `85 Hz` high-pass filter + preamp gain (`0..+24 dB`).
  - Understands **Indonesian and English**; replies in **British F1 English (`en-GB-RyanNeural`)** with pure-Rust FIA Tetra Radio EQ and Riedel squelch chirps.
- **Exact F1 2020 Telemetry Fidelity (All 10 UDP Packets, Zero Fake Data)**:
  - Offline/awaiting-UDP state displays clean `-` / `0` values with no fabricated placeholder telemetry.
  - Automatic **Corner-by-Corner Telemetry Learner (`T1..Tn`)**, configurable AI providers (`data/config.json`), and persisted **History** archive (`Radio Log`, `Lap Telemetry`, `Diagnostics`).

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

## Running Headless / Browser-Only

```bat
F1-PitWall.exe --headless
```

## Uninstall

Run `Uninstall_F1_PitWall.bat` to remove shortcuts and firewall rules. Delete `%LOCALAPPDATA%\F1-PitWall` (or the portable folder) if you also want to clear saved config/history.
