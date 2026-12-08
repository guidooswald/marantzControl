# Troubleshooting Guide — Marantz M-CR510 Control

This guide covers common issues with **marantzControl** and the **Marantz M-CR510 (Melody Stream)** receiver hardware/firmware, including how to recover the receiver's network module without unplugging it whenever possible.

---

## Quick Symptom Index

| Symptom | Likely Cause | Jump To |
| :--- | :--- | :--- |
| OLED display stops updating; Console shows `HTTP read timed out` or `Empty HTTP response` | Receiver HTTP Port 80 web server (`GoAhead-Webs`) is frozen while Telnet Port 23 still works | [OLED Stops Updating / Port 80 Freeze](#1-oled-display-stops-updating--port-80-http-timeouts) |
| `Connection failed: ... (os error 10061)` (actively refused) | Port 23 already occupied by another client, or BridgeCo network stack is wedged | [Connection Refused (`os error 10061`)](#2-connection-refused-os-error-10061-on-port-23) |
| `Connection failed: ... (os error 10060)` (timed out) or `Scan LAN` finds nothing | Wrong IP, `Network Control` is Off in Standby, firewall/VLAN blocking, or DHCP IP changed | [Timed Out / Scan LAN Finds Nothing](#3-connection-timed-out-os-error-10060--scan-lan-finds-nothing) |
| Favorite slot plays a different station than its name says | M-CR510 internal NVRAM label/URL table drift | [Favorites Play a Different Station](#4-favorites-presets-play-a-different-station-than-listed) |
| An input source button switches to the wrong input or does nothing | Regional/firmware `SI` alias difference | [Input Source Button Mismatch](#5-input-source-button-doesnt-match-your-firmware) |
| Web Radio shows `File Format Error`, `Relay Blocked`, won't start, or won't save to `FV01`–`FV50` | M-CR510 DLNA rejects HLS and raw ADTS `AAC`; firewall blocking Port `8080` or local HTTPS relay; UPnP vs. hardware `FV` memory | [Web Radio Browser Issues](#6-web-radio-browser-file-format-error-https-stations-relay-blocked--bookmarks) |

---

## 1. OLED Display Stops Updating / Port 80 HTTP Timeouts

### What happens
You may still be able to change volume, switch inputs, or turn the unit on/off over Telnet (Port 23), while the app's OLED screen stops updating and the Console (`^ CONSOLE` / `F12`) shows errors like:
- `HTTP read timed out — receiver port 80 web server did not respond`
- `Empty HTTP response — receiver closed port 80 without data`
- *(Older versions)* `Invalid HTTP response status: ""`

**Why this happens:** Inside the M-CR510, Telnet (Port 23) and the HTTP XML API (Port 80, `GoAhead-Webs`) are separate daemons. Putting the unit into normal Standby leaves the network board powered on whenever **Network Control** is set to **Always On**, so the embedded web server can eventually lock up under memory leaks, DHCP lease renewals, or frequent HTTP polling.

### Fix A — Reboot the network module **without unplugging**
When the unit still responds to the remote control or front-panel buttons, you can force a clean cold reboot of the network board without pulling the AC plug:

1. On the M-CR510 (via remote/front panel), open:
   `Setup` → `Network` → `Network Control` → set to **Off** *(Off in Standby)*.
2. Put the M-CR510 into **Standby** for **15 seconds** (the network chip shuts down completely when `Network Control` is Off).
3. Turn the M-CR510 back **On** — Port 80 and the network stack perform a clean boot.
4. *(Optional)* Switch `Network Control` back to **Always On** only if you need LAN/AirPlay wake-from-standby.

> **Tip:** If you usually turn the M-CR510 on with its remote/front button and don't need LAN wake-from-standby, leaving **`Network Control = Off`** prevents long-term web-server lockups because the network card restarts cleanly every time you enter Standby.

*(Sometimes switching the input away from Internet Radio to Analog/Optical and back also nudges Port 80 back, though the Standby cycle with `Network Control = Off` is far more reliable.)*

### Fix B — Full AC power-cycle (if remote/menu cannot help)
If the front-panel menu/remote won't recover it or Port 23 + Port 80 are both dead:
1. Unplug the M-CR510 from wall AC power (or switch off its outlet strip) for **30–60 seconds** so internal capacitors drain completely.
2. Plug it back in, wait ~20 seconds for the network module to boot, then click **Disconnect → Connect** in the app.
3. If your M-CR510's wall outlet is hard to reach, a simple **Wi-Fi / smart plug** lets you AC-cycle it without crawling behind furniture.

### Preventing future Port 80 freezes
- **Reduce or disable background polling:** In the app's **Setup** window under **CONNECTION & SAFETY PREFERENCES → OSD POLL**, pick **`15s`** (default), **`30s`**, **`60s`**, or **`OFF`** (manual `SYNC OSD` + automatic refresh only when you switch station/track). Minimizing the app pauses polling completely, and unfocused windows automatically slow to `3×` (`≥ 30 s`).
- **Avoid duplicate pollers:** Running Home Assistant (`denonavr`), openHAB, or multiple remote apps simultaneously multiplies Port 80 traffic against the M-CR510's single embedded web daemon.
- **Assign a static / DHCP-reserved IP:** Reserve the M-CR510's IP in your router's DHCP table (or configure a static IP on the unit) so router lease renewals don't interrupt its network stack.

---

## 2. Connection Refused (`os error 10061`) on Port 23

### Why this happens
- **Single-client limit:** The Marantz M-CR510 only accepts **1 simultaneous Telnet (Port 23) TCP connection**. If another instance of `marantzControl`, the official Marantz Remote App, Home Assistant, or another PC is already connected, the receiver refuses the second connection with `os error 10061`.
- **Wedged network stack:** Even when the unit is powered on and playing music, its BridgeCo Telnet listener can hang after long uptime or rapid reconnects.

### How to fix it
1. Close any other Marantz control apps, browser sessions, or home-automation integrations talking to the receiver.
2. Check if another copy of `marantz-cr510.exe` is already open/minimized on your PC.
3. If nothing else is connected, reboot the network module using **[Fix A (Standby with Network Control = Off)](#fix-a--reboot-the-network-module-without-unplugging)** or **[Fix B (AC power-cycle)](#fix-b--full-ac-power-cycle-if-remotemenu-cannot-help)**.

---

## 3. Connection Timed Out (`os error 10060`) / `Scan LAN` Finds Nothing

1. **Check Receiver Power / Network Standby:** If the unit is in Standby and unreachable, set `Setup` → `Network` → `Network Control` → **Always On** on the receiver (otherwise it powers off its NIC in Standby).
2. **Verify IP Address:** DHCP can assign a new IP after a router restart. Run **Setup → Scan LAN** to rediscover the receiver, or check `Setup` → `Network` → `Information` on the M-CR510 front display and type the IP directly into **Setup**.
3. **Same Network / No Client Isolation:** Make sure your Windows PC and M-CR510 are on the same LAN subnet (not a Guest Wi-Fi network with AP/client isolation enabled).
4. **Windows Firewall:** Set your Wi-Fi/Ethernet profile in Windows to **Private** (not Public) and allow local UDP (`5353` mDNS / `1900` SSDP) and outbound TCP (`23` and `80`).
5. **Wired Ethernet:** If Wi-Fi drops periodically, connecting the M-CR510 via Ethernet is noticeably more stable.

---

## 4. Favorites Presets Play a Different Station Than Listed

### What happens
Recalling Favorite `02` might show one name in the **FAVORITES** grid (fetched from `FV ?`) while actually tuning a different station on the receiver.

### Why & how to fix it
The M-CR510 can accumulate internal NVRAM drift between its stored favorite label list (`FV ?` / `AppCommand.xml GetSystemFavoriteList`) and the actual stream pointers recalled by both HTTP (`formiPhoneAppFavorite_Call.xml`) and Telnet (`FV xx`). Because the mismatch originates inside the unit's firmware memory:
- **Quick fix in the app:** Right-click or edit the label locally in the **FAVORITES** tab — custom labels stored in your local config override the receiver's stale text without touching the unit's NVRAM.
- **Permanent fix on the unit:** Re-tune each desired station and save it explicitly into the intended slot (`FVMEM <slot>` via the Console or `Favorites → Save` mode), or clear stale slots (`FVDEL <slot>`).

---

## 5. Input Source Button Doesn't Match Your Firmware

Regional firmware variants of the M-CR510 occasionally report or expect slightly different `SI...` input codes (for example `SIDIGITALIN` vs. `SIAUXD` for Optical In, or `SIAUXA` vs. `SIANALOGIN` for Analog In).

- Open **Setup → INPUT WIRE CODE OVERRIDES (SI...)** and adjust the parameter for that input.
- Click **Reset Defaults** anytime to restore the standard M-CR510 table.

---

## 6. Web Radio Browser: File Format Error, HTTPS Stations, Relay Blocked & Bookmarks

### `File Format Error` or unsupported stream formats
The 2013 Marantz M-CR510 DLNA MediaRenderer (`Port 8080`) has strict hardware/firmware limits compared to a modern PC web browser:
- **No direct TLS 1.2/1.3 (`https://`):** The M-CR510 rejects `https://` URLs directly with UPnP error `600`. **marantzControl** solves this automatically in two steps: first it checks whether the broadcaster still serves the stream over plain `http://` (allowing direct playback that continues even after you close the app); if the server strictly requires `https://`, **marantzControl** transparently starts a local `HTTPS → HTTP` relay on your PC (keep **marantzControl** open while listening to relayed stations).
- **No raw ADTS `AAC` / `AAC+` streams (`audio/aac`, `audio/aacp`):** While the M-CR510's DLNA `GetProtocolInfo` profile supports `AAC_ISO` inside MP4/M4A file containers, live internet radio directories serve AAC as raw ADTS byte streams (`audio/aac` / `audio/aacp`), which trigger **`File Format Error`** on the M-CR510 (for example, Radio Swiss Jazz's `aacp` feeds fail while its `MP3 128 kbps` feed plays cleanly).
- **No Ogg Vorbis / Opus or HLS (`m3u8`):** Not supported by the M-CR510 DLNA decoder.

**How marantzControl handles this:**
- Keep **`M-CR510 compatible`** checked (default) to list playable **MP3, FLAC, WAV, and WMA** streams (`HTTP Direct` and `HTTPS (Auto HTTP / Relay)`).
- Before pushing to the receiver, **marantzControl** probes redirects and `Content-Type` headers (also rejecting mislabelled `play.aac` / `m3u8` URLs) so incompatible streams fail cleanly with an explanation instead of silently breaking playback.
- Uncheck **`M-CR510 compatible`** if you want to inspect all feeds for a station (incompatible feeds are labeled `HLS (unsupported)` or `AAC (unsupported)`).

### Web Radio fails to connect, or OLED shows `Relay Blocked`
1. Make sure you are **Connected** (or using **Demo Mode**) in the main window and the M-CR510 is on the same LAN.
2. Check Windows Defender Firewall (`Private` network profile) so outbound local TCP to Port **`8080`** on the receiver is allowed.
3. If playback of an **HTTPS-only** station reports **`Relay Blocked`**, Windows Defender Firewall blocked the M-CR510 from connecting inbound to **marantzControl**'s ephemeral local `HTTPS → HTTP` relay socket. Set your Wi-Fi/Ethernet network profile in Windows to **Private** and allow **`marantz-cr510.exe`** on Private networks in Windows Firewall, then try the station again.
4. Open the **Console** (`^ CONSOLE` / `F12`) to inspect exact `UPnP SetAVTransportURI` / `Play` / local relay logs.
5. Try another quality variant or station — individual public radio servers in `radio-browser.info` occasionally go offline or change URLs.

### Why Web Radio streams use `☆ Save` instead of hardware slots `FV01`–`FV50`
When **marantzControl** pushes a station via UPnP, the M-CR510 plays it under its **`Media Server`** engine (type `01`), not its built-in **`Internet Radio`** vTuner engine (type `00`). Even if you press **Add Current** (`FV MEM`) while listening, the receiver saves a Media Server entry that shows `---- empty ----` (`NO_MEDIA_PRESENT`) when recalled standalone.
- **Inside marantzControl:** Click **☆ Save** in the Web Radio Browser window to bookmark stations locally in **`★ Saved`**.
- **On the physical remote (PC turned off):** Restoring standalone hardware `00` Internet Radio presets without a paid `radiomarantz.com` vTuner subscription requires pointing your M-CR510's DNS to a free vTuner replacement such as **[Retune·FM](https://retunefm.com)** or a self-hosted **[YTuner](https://github.com/coffeegreg/YTuner)** / **[YCast](https://github.com/milaq/YCast)** instance.

---

## 7. Using the Live Console (`^ CONSOLE` / `F12`) & Demo Mode

- Click **`^ CONSOLE`** (or press `F12` / ``Ctrl+` ``) at the bottom of the window to inspect live traffic:
  - `TX ->` shows outgoing Telnet commands (`PW?`, `MV?`, `SIIRADIO`), Port 80 HTTP requests (`HTTP GET /goform/formNetAudio_StatusXml.xml`, `HTTP POST /goform/AppCommand.xml`), and Port 8080 UPnP calls (`UPnP SetAVTransportURI`, `Play`, `Stop`).
  - `RX <-` shows receiver responses, summarized HTTP OSD payloads, and UPnP status codes.
  - `SYS *` shows connection diagnostics and contextual `Tip:` messages.
- You can send manual Telnet queries (e.g. `PW?`, `MV?`, `SI?`, `FV ?`, `NSE`) from the input box at the top of the Console.
- To verify the app itself works independently of your LAN or hardware, open **Setup → Demo** (or launch with `--demo`).

---

## 8. Last Resort: M-CR510 Network / Factory Reset

> **Warning:** Resetting the receiver clears saved Wi-Fi credentials, network settings, tone/speaker settings, and Favorites presets. Try [Fix A](#fix-a--reboot-the-network-module-without-unplugging) and [Fix B](#fix-b--full-ac-power-cycle-if-remotemenu-cannot-help) first.

If the M-CR510 refuses network setup altogether:
- **Network Reset:** With the unit powered on, consult your M-CR510 Owner's Manual for resetting network settings (typically holding front-panel **INPUT + CURSOR DOWN** for ~3 seconds until *"Please wait..."* appears on newer/Melody units, or resetting from the Setup menu).
- **Factory Microprocessor Reset:** Consult the *"Resetting Factory Settings"* section of the Marantz M-CR510 Owner's Manual.

---

## 9. Reporting an Issue

If you encounter a bug in **marantzControl** itself:
- Open an issue on [GitHub Issues](https://github.com/guidooswald/marantzControl/issues).
- Include the app version (shown at the bottom-right next to `LINKED` / `DISCONNECTED` and inside **Setup**) and relevant **Console** log lines.
- **Privacy note:** Remove or mask your local IP address or personal station names before posting logs publicly.
