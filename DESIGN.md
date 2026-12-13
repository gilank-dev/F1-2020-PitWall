# F1 2020 Pit-Wall HUD Design System

## Identity & Design Read
- **Product:** Live Motorsport Telemetry & Pit-Wall Cockpit HUD for Codemasters F1 2020 (Desktop App & 20 Hz Browser/Tablet HUD).
- **Visual Language:** Matte Obsidian Pit-Wall (`#0a0b09` / `#121310`) with high-contrast race telemetry accents.
- **Dial:** `ENERGY 2 / RHYTHM 2 / MOTION 1`

## Palette (R-29)
- **Neutral Base:** `#0a0b09` (background), `#121310` (panel surface), `#0d0e0c` (chrome), `#f5f6f2` (primary text, >14:1 contrast), `#9aa096` (secondary labels, >6.5:1 contrast on `#121310`).
- **Core Race Accents:**
  - `#a3e635` (Telemetry Lime: primary focus, active mode, player highlight, DRS/optimal state)
  - `#e10600` (FIA Crimson: P1 badge, critical alerts, redline, brake pedal, urgent flags)
  - `#f59e0b` (Caution Amber: yellow flags, safety car, mid-RPM, medium wear)
- **Semantic Motorsport Indicators:** `#22c55e` (green/fast delta/PB/throttle), `#38bdf8` (cyan/pit/blue/wet/cold), `#c084fc` (purple/overall fastest sector & lap).

## Typography (R-06)
- **Display & Labels:** `"Bahnschrift", "DIN Alternate", "Segoe UI", system-ui, sans-serif` — high-legibility condensed motorsport numerals for Gear, Position, and panel headers at racing glance speed.
- **Telemetry Numerals:** `"JetBrains Mono", "Cascadia Mono", Consolas, ui-monospace, monospace` with `font-variant-numeric: tabular-nums` so live lap times, gaps, G-forces, and RPM digits never jitter horizontally.

## Layout & Purpose Decisions (R-05, R-31)
- **Cockpit:** Strips secondary labels and micro-text so race-critical metrics (Gear, Speed, RPM, Position, Lap, Delta, Sectors, Gaps, Fuel/ERS, Tyre Wear/Temp) scale cleanly for high-speed glances.
- **Race:** Preserves the full-height left Standings tower while enlarging the interactive 2D Circuit Map, RPM/Speed Dial, and Car Cutaway, keeping Lap/Time and Strategy structured and non-overlapping.
- **Timing:** Multi-column high-density Standings with quick view tabs (`ALL`, `FASTEST`, `SECTORS`, `PIT/PEN`, `TOP 10`, `RIVALS`) paired with an interactive Circuit Map and Session Summary.
- **Car:** 16+ interactive vehicle zones mapped strictly to real F1 2020 UDP telemetry (no fabricated percentages) alongside full Powertrain, Dynamics/Motion, and Car Setup tables.
- **Integrated Radio Panel:** Docked directly into the CSS grid in every layout so engineer messages never float over or obscure live telemetry.
