# Marantz M-CR510 Control

A standalone, single-file native Windows controller for the **Marantz M-CR510 (Melody Stream)** over TCP Port 23 (Telnet) and Port 80 (HTTP/1.0 XML).

![Marantz M-CR510 Control — Sources & OSD Browser (Anodized Graphite)](docs/screenshots/sources-graphite.png)

## Versioning

Releases use `0.1.<build>` (auto-incremented from the Git commit count at compile time). The active version and build identifier (`v0.1.<build> (build <n> · <commit>)`) are shown in the window title, header bar, **CONSOLE** tab, and Windows executable File Properties.

## Prerequisite on the M-CR510

To allow remote control and power-on from standby over the network, enable **Network Control** on the receiver:

`Setup` → `Network` → `Network Control` → **Always On**

## Features

- **Single Portable Executable**: Built in Rust (`eframe`/`egui` + static CRT) as a single native Windows executable (`marantz-cr510.exe`) with zero installation or external runtime dependencies.
- **Manual Connection Control**: Connects only when you click **Connect** or select a receiver in **Scan LAN** (no unprompted auto-connect on launch or background reconnect loops).
- **Marantz-Only LAN Discovery**: Concurrent **mDNS** (`Marantz-M-CR510.local`, AirPlay/RAOP, HTTP, Spotify Connect) and **SSDP / UPnP** scanning that filters out non-Marantz network devices.
- **Two Hardware Finishes**: Switchable **Anodized Graphite** and **Champagne Silver** themes with Windows `Bahnschrift` + `Consolas` typography and a recessed OLED bezel.
- **Full M-CR510 Control (Telnet Port 23 + HTTP/1.0 XML Port 80)**:
  - **Power & Volume**: Power On / Standby (`PWON` / `PWSTANDBY`), custom rotary volume knob with soft-limit arc, `VOL -` / `VOL +` steps, and Mute (`MUON` / `MUOFF`).
  - **Input Source Matrix**: Internet Radio, Music Server (DLNA), Spotify, AirPlay, USB Front, USB Rear, Optical In, Analog In, and Favorites, with customizable `SI` wire-code overrides.
  - **Live OSD Sync & Browser**: Polls `/goform/formNetAudio_StatusXml.xml` and `/goform/AppCommand.xml` (`GetNetAudioStatus`) with Telnet `NSE`/`NSA` fallback and multi-pass XML/HTML entity decoding (handles double-escaped `&amp;apos;` and accented European radio metadata). Includes a **SYNC OSD** button, automatic refresh on tab switch, source change, and D-Pad navigation (`NS90`–`NS94`, `NS9X`/`NS9Y`), plus transport controls (`NS9A`–`NS9G`).
  - **Tone & Audio**: Source Direct (`PSSDI`), Dynamic Bass Boost (`PSSDB`), pixel-aligned Bass (`PSBAS`), Treble (`PSTRE`), Balance (`PSBAL`) faders, and Speaker Response (`PSSP`).
  - **Favorites (01–50)**: Live preset bank fetched via `FV ?`, 3-column station grid (`Show Filled` / `Show All 01–50`), quick **FAV CALL — RECALL PRESETS** jump button, preset recall via `/goform/formiPhoneAppFavorite_Call.xml` with Telnet `FV xx` fallback, store (`FVMEM xx`), add current (`FV MEM`), and custom local preset labels.
  - **Display & Timers**: Front OLED Dimmer (`DIM BRI/DIM/DAR/OFF/SEL`), Front Panel Illumination (`IL WHITE/BLUE/GREEN/ORANGE/OFF`), Sleep Timer (`SLP...`), Once Timer (`TOON/TOOFF`, `TSONCE`), and Everyday Timer (`TEON/TEOFF`, `TSEVERY`).
  - **Offline Demo Mode & Live Console**: Built-in M-CR510 simulator for testing without hardware, plus a live TX/RX/SYS monitor and raw command sender.

## Screenshots

### Sources & Live OSD Browser (Anodized Graphite)
![Sources and OSD Browser](docs/screenshots/sources-graphite.png)

### Tone, EQ & Speaker Response (Anodized Graphite)
![Tone and EQ Controls](docs/screenshots/tone-graphite.png)

### Display, Illumination & Schedule Timers (Champagne Silver)
![Display and Schedule Timers](docs/screenshots/timers-silver.png)

### Favorites Preset Bank 01–50 (Anodized Graphite)
![Favorites Preset Bank](docs/screenshots/favorites-graphite.png)

### Live Telnet Console & SI Code Overrides (Champagne Silver)
![Telnet Console and Setup](docs/screenshots/console-silver.png)

## Keyboard Shortcuts

When no text input is focused:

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

## Security

The Marantz M-CR510 exposes cleartext Telnet (port 23) and HTTP (port 80) control without authentication, so use this app only on a trusted private home LAN. See [`SECURITY.md`](SECURITY.md) for the full security policy and audit report.

## License

Licensed under the [MIT License](LICENSE).
