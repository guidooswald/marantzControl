# Marantz M-CR510 Control

A standalone, single-file native Windows controller for the **Marantz M-CR510 (Melody Stream)** over TCP Port 23 (Telnet).

## Prerequisite on the M-CR510

To allow remote control and power-on from standby over the network, enable **Network Control** on the receiver:

`Setup` → `Network` → `Network Control` → **Always On**

## Features

- **Single Portable Executable**: Built as a native Windows GUI (`marantz-cr510.exe`) requiring no installation or runtime dependencies.
- **Full M-CR510 Telnet Coverage**:
  - **Power & Volume**: Power On / Standby (`PWON` / `PWSTANDBY`), rotary volume knob with soft-limit marker, ± step buttons, and Mute (`MUON` / `MUOFF`).
  - **Input Sources**: Internet Radio, Music Server (DLNA), Spotify, AirPlay, USB Front, USB Rear, Optical In, Analog In, and Favorites, with customizable wire-code overrides (`SI...`).
  - **Live 9-Line OSD Browser**: Real-time `NSE0`–`NSE8` display parsing (with binary cursor/folder/playable flags), clickable rows, D-Pad navigation (`NS90`–`NS94`), Page Up/Down, and transport controls (`NS9A`–`NS9Y`).
  - **Tone & Audio**: Source Direct (`PSSDI`), Dynamic Bass Boost (`PSSDB`), Bass (`PSBAS`), Treble (`PSTRE`), Balance (`PSBAL`), and Speaker Response (`PSSP`).
  - **Favorites (01–50)**: Recall (`FV xx`), store (`FVMEM xx`), add current (`FV MEM`), and custom local preset labels.
  - **Display & Timers**: Front OLED Dimmer (`DIM BRI/DIM/DAR/OFF/SEL`), Front Panel Illumination, Sleep Timer (`SLP...`), Once Timer (`TOON/TOOFF`, `TSONCE`), and Everyday Timer (`TEON/TEOFF`, `TSEVERY`).
  - **LAN Discovery & Demo Mode**: SSDP/UPnP auto-discovery on the local subnet and an offline M-CR510 simulator for testing without hardware.
  - **Live Telnet Console**: Raw TX/RX/SYS log and direct command sender.
- **Two Hardware Finishes**: *Anodized Graphite* (default) and *Champagne Silver*.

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

## Building from Source

```powershell
cargo test
cargo build --release
```

The single executable is generated at `target\release\marantz-cr510.exe`.
