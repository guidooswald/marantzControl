# Marantz M-CR510 Control

A standalone, single-file native Windows controller for the **Marantz M-CR510 (Melody Stream)** over TCP Port 23 (Telnet) and Port 80 (HTTP/1.0 XML).

**Install on Windows:** [Get marantzControl from the Microsoft Store](https://apps.microsoft.com/store/detail/9NQHKH5X6Z0K?cid=DevShareMCLPCS)  
**Need help?** [Troubleshooting Guide](TROUBLESHOOTING.md) (Port 80 freezes, connection errors, Favorites drift & device tips)

![Marantz M-CR510 Control — Sources & OSD Browser (Anodized Graphite)](docs/screenshots/sources-graphite.png)

## Versioning

Releases use `0.1.<build>` (auto-incremented from the Git commit count at compile time). The active version and build identifier (`v0.1.<build>`) is shown in the window title, the bottom-right console status bar beside `LINKED` / `DISCONNECTED`, the expanded console drawer, the **Setup** modal, and Windows executable File Properties.

## Prerequisite on the M-CR510

To allow remote control and power-on from standby over the network, enable **Network Control** on the receiver:

`Setup` → `Network` → `Network Control` → **Always On**

## Features

- **Single Portable Executable**: Built in Rust (`eframe`/`egui` + static CRT) as a single native Windows executable (`marantz-cr510.exe`) with zero installation or external runtime dependencies.
- **Compact Headerless Controller (`820×508`) + Setup Modal**: No top bar clutter — **Power** and **Connect** sit directly above the OLED display alongside the **SOURCES**, **TONE & EQ**, **FAVORITES**, **TIMERS**, and **Setup** buttons with zero-scroll main tabs; **Setup** holds receiver `IP:Port`, recent hosts, `Scan LAN`, `Sync`, theme finish switch, `Demo` mode, volume soft limit, configurable `OSD POLL` interval (`OFF` / `10s` / `15s` / `30s` / `60s`), `SI` wire-code overrides, and direct GitHub / Troubleshooting links.
- **Slide-Out Console Drawer (`^ CONSOLE` / `F12`)**: Slim bottom status strip shows the latest log message, version number, and connection badge (`LINKED` / `DISCONNECTED` / `DEMO`); clicking **`^ CONSOLE`** (or pressing `F12` / ``Ctrl+` ``) expands the live Telnet & HTTP log drawer downward (with contextual troubleshooting tips) without disturbing the main layout.
- **Manual Connection Control**: Connects only when you click **Connect** or select a receiver in **Scan LAN** (no unprompted auto-connect on launch or background reconnect loops).
- **Marantz-Only LAN Discovery**: Concurrent **mDNS** (`Marantz-M-CR510.local`, AirPlay/RAOP, HTTP, Spotify Connect) and **SSDP / UPnP** scanning that filters out non-Marantz network devices.
- **Two Hardware Finishes**: Switchable **Anodized Graphite** and **Champagne Silver** themes with Windows `Bahnschrift` + `Consolas` typography and a recessed OLED bezel featuring hardware-style marquee scrolling for long track and station titles (hover to pause and inspect).
- **Full M-CR510 Control (Telnet Port 23 + HTTP/1.0 XML Port 80)**:
  - **Power & Volume**: Power On / Standby (`PWON` / `PWSTANDBY`), custom rotary volume knob with soft-limit arc, `VOL -` / `VOL +` steps, and Mute (`MUON` / `MUOFF`).
  - **Input Source Matrix**: Internet Radio, Music Server (DLNA), Spotify, AirPlay, USB Front, USB Rear, Optical In, Analog In, and Favorites, with customizable `SI` wire-code overrides.
  - **Live OSD Sync & Browser**: Polls `/goform/formNetAudio_StatusXml.xml` (default `15 s` focused, throttled `3×` in background, paused when minimized, exponential backoff on Port 80 stalls, with optional `AppCommand.xml` enrichment on connect / manual `SYNC OSD`) and Telnet `NSE`/`NSA` fallback plus multi-pass XML/HTML + UTF-8 mojibake decoding (handles double-escaped `&amp;apos;` and accented European radio metadata). Includes a **SYNC OSD** button and single coalesced follow-ups on station recall and D-Pad navigation (`NS90`–`NS94`, `NS9X`/`NS9Y`), plus transport controls (`NS9A`–`NS9G`).
  - **Tone & Audio**: Source Direct (`PSSDI`), Dynamic Bass Boost (`PSSDB`), pixel-aligned Bass (`PSBAS`), Treble (`PSTRE`), Balance (`PSBAL`) faders, and Speaker Response (`PSSP`).
  - **Favorites (01–50)**: Live preset bank fetched via `FV ?`, spacious 2-column station grid (`Show Filled` / `Show All 01–50`), quick **FAV CALL — RECALL PRESETS** jump button, preset recall via `/goform/formiPhoneAppFavorite_Call.xml` with Telnet `FV xx` fallback, store (`FVMEM xx`), add current (`FV MEM`), and custom local preset labels.
  - **Display & Timers**: Front OLED Dimmer (`DIM BRI/DIM/DAR/OFF/SEL`), Front Panel Illumination (`IL WHITE/BLUE/GREEN/ORANGE/OFF`), Sleep Timer (`SLP...`), Once Timer (`TOON/TOOFF`, `TSONCE`), and Everyday Timer (`TEON/TEOFF`, `TSEVERY`).
  - **Offline Demo Mode**: Built-in M-CR510 simulator (under **Setup**) for testing without hardware.

## Screenshots

### Sources & Live OSD Browser (Anodized Graphite)
![Sources and OSD Browser](docs/screenshots/sources-graphite.png)

### Tone, EQ & Speaker Response (Anodized Graphite)
![Tone and EQ Controls](docs/screenshots/tone-graphite.png)

### Display, Illumination & Schedule Timers (Champagne Silver)
![Display and Schedule Timers](docs/screenshots/timers-silver.png)

### Favorites Preset Bank 01–50 (Anodized Graphite)
![Favorites Preset Bank](docs/screenshots/favorites-graphite.png)

### Slide-Out Telnet Console Drawer (Champagne Silver)
![Slide-out Console Drawer](docs/screenshots/console-silver.png)

## Keyboard Shortcuts

- `F12` or ``Ctrl+` `` (when no text input is focused) — Toggle the bottom slide-out **Console** drawer.

When no text input is focused and connected:

| Key | Action |
| :--- | :--- |
| `Up` / `+` | Master Volume Up |
| `Down` / `-` | Master Volume Down |
| `M` | Toggle Mute |
| `Space` | Play / Pause |

## Portable Configuration

By default, settings are stored at `%APPDATA%\MarantzCR510\config.json`.
To run in portable mode (e.g., from a USB drive), create an empty `marantz-cr510.json` file alongside `marantz-cr510.exe`.

## Optional CLI Flags

- `--demo` — Launch with the built-in offline M-CR510 simulator active.
- `--theme graphite|silver` — Override the hardware finish for the session.
- `--tab sources|tone|favorites|timers|console` — Open a specific workspace tab on launch.

## Building from Source

```powershell
cargo test
cargo build --release
```

The single executable is generated at `target\release\marantz-cr510.exe`.

## Microsoft Store Installer (MSIX)

Available on the **[Microsoft Store](https://apps.microsoft.com/store/detail/9NQHKH5X6Z0K?cid=DevShareMCLPCS)**.

To package a Microsoft Store-ready `.msix` installer from source (requires the Windows 10/11 SDK `makeappx.exe`):

```powershell
.\store\build-msix.ps1 `
  -PackageIdentityName "<ReservedIdentityName>" `
  -Publisher "CN=<PartnerCenterPublisherId>" `
  -PublisherDisplayName "<YourPublisherName>"
```

- Outputs `dist\marantz-cr510-<version>-x64.msix` (or pass `-SignSelfSigned` to sign a local sideload test build).
- Localized Store titles, descriptions, feature bullets, search terms, and certification notes for **English**, **French**, **Spanish**, and **German** live in [`store/STORE_LISTINGS.md`](store/STORE_LISTINGS.md).

## Security & Privacy

The Marantz M-CR510 exposes cleartext Telnet (port 23) and HTTP (port 80) control without authentication, so use this app only on a trusted private home LAN. See [`SECURITY.md`](SECURITY.md) for the security audit report and [`PRIVACY.md`](PRIVACY.md) for the Privacy Policy (zero telemetry, local LAN communication only).

## License

Licensed under the [MIT License](LICENSE).
