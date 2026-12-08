# Marantz M-CR510 Control

A standalone, single-file native Windows controller for the **Marantz M-CR510 (Melody Stream)** over TCP Port 23 (Telnet), Port 80 (HTTP/1.0 XML), and Port 8080 (UPnP/DLNA Web Radio streaming).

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
  - **Favorites (01–50)**: Live preset bank fetched via `FV ?`, spacious 2-column station grid (`Show Filled` / `Show All`), quick **FAV CALL** and **WEB RADIO** buttons, preset recall via `/goform/formiPhoneAppFavorite_Call.xml` with Telnet `FV xx` fallback, **`Recall` / `Store`** toggle (`FVMEM xx`), **`Add Current`** (`FV MEM`), and custom local preset labels.
  - **In-App Web Radio Browser (`960×620`)**: Separate larger window querying the free, open-source **[Radio Browser](https://www.radio-browser.info/)** community directory (`radio-browser.info`, no API key required via native Windows `WinHTTP`). Filter by station name, genre/tag, country, minimum bitrate, codec (`MP3` / `FLAC`), sort order, and **`M-CR510 compatible`** mode (includes both plain `http://` and `https://` MP3/FLAC/WAV/WMA stations while excluding `HLS` and raw ADTS `AAC` feeds that trigger `File Format Error`). Multi-quality streams for the same station are grouped together with the highest compatible quality (`[BEST]`) selected by default, automatic `https://` → `http://` direct playback downgrade when supported by the broadcaster, and a built-in local `HTTPS → HTTP` relay for HTTPS-only streams, plus local bookmarks (`★ Saved`) and one-click UPnP port `8080` playback.
  - **Display & Timers**: Front OLED Dimmer (`DIM BRI/DIM/DAR/OFF/SEL`), Front Panel Illumination (`IL WHITE/BLUE/GREEN/ORANGE/OFF`), Sleep Timer (`SLP...`), Once Timer (`TOON/TOOFF`, `TSONCE`), and Everyday Timer (`TEON/TEOFF`, `TSEVERY`).
  - **Offline Demo Mode**: Built-in M-CR510 simulator (under **Setup**) for testing without hardware.

## Web Radio Browser — How It Works

Because Marantz's legacy vTuner portal (`radiomarantz.com`) is gated behind a third-party subscription, **marantzControl** includes a built-in **Web Radio Browser** window powered by the free open-source **[Radio Browser](https://www.radio-browser.info/)** directory:

1. **Open the Browser:** Click **`WEB RADIO`** at the bottom-right of **SOURCES** or **`Web Radio`** in the **FAVORITES** toolbar to open the larger `960 × 620` station window.
2. **Search & Filter:** Filter by station name, genre/tag, country, minimum quality (`128k+`, `192k+`, `256k+`, `FLAC`), or codec (`All`, `MP3`, `FLAC`). Keep **`M-CR510 compatible`** checked to show **MP3 / FLAC / WAV / WMA** streams (`http://` and `https://`) while hiding `HLS` (`m3u8`) and raw ADTS `AAC` feeds that cause `File Format Error` on the 2013 M-CR510 (uncheck it to inspect excluded feeds).
3. **Automatic Best Quality:** Multiple feeds for the same station are grouped into one entry with all available bitrates/codecs listed on the right and the highest compatible quality (**`[BEST]`**) selected automatically.
4. **Automatic Direct HTTP or Built-In HTTPS Relay:** Because the 2013 M-CR510 lacks modern TLS 1.2/1.3, when you click **▶ Start Stream on M-CR510** (or double-click a station) on an `https://` station, **marantzControl** first checks if the broadcaster still serves the same stream over plain `http://` (which most public broadcasters like SWR3, DLF, BR, WDR, NDR, and BBC do — so playback keeps running directly on the receiver even if you close the app). For truly HTTPS-only stations, **marantzControl** automatically starts a lightweight local `HTTPS → HTTP` relay bound strictly to the LAN interface facing your M-CR510 via Windows `WinHTTP` (keep the app open while listening). Live ICY track metadata and post-play status errors mirror in the app OLED.
5. **Local Bookmarks vs. Hardware `FV01`–`FV50`:** Because UPnP streams play through `Media Server` rather than the unit's internal `Internet Radio` preset database, use **☆ Save / ★ Saved** inside the Web Radio Browser to bookmark stations locally in `config.json`. *(If you want standalone hardware `FV01`–`FV50` presets usable from the physical remote when your PC is off, see [Troubleshooting](TROUBLESHOOTING.md#6-web-radio-browser-file-format-error-https-stations-relay-blocked--bookmarks).)*

## Screenshots

### Sources & Live OSD Browser (Anodized Graphite)
![Sources and OSD Browser](docs/screenshots/sources-graphite.png)

### Tone, EQ & Speaker Response (Anodized Graphite)
![Tone and EQ Controls](docs/screenshots/tone-graphite.png)

### Display, Illumination & Schedule Timers (Champagne Silver)
![Display and Schedule Timers](docs/screenshots/timers-silver.png)

### Web Radio Browser (Anodized Graphite)
![Web Radio Browser](docs/screenshots/radio-browser-graphite.png)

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
- `--tab sources|tone|favorites|timers|console|radio` — Open a specific workspace tab, Console drawer, or the Web Radio Browser on launch.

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

The Marantz M-CR510 exposes cleartext Telnet (port 23), HTTP (port 80), and UPnP MediaRenderer control (port 8080) without authentication, so use this app only on a trusted private home LAN. When you explicitly open the optional **Web Radio Browser**, the app queries the free open-source **[Radio Browser](https://www.radio-browser.info/)** API (`*.api.radio-browser.info`) over HTTPS with zero telemetry or tracking. See [`SECURITY.md`](SECURITY.md) for the security audit report and [`PRIVACY.md`](PRIVACY.md) for the Privacy Policy.

## License

Licensed under the [MIT License](LICENSE).
