# Privacy Policy — marantzControl

**Last Updated:** December 2026

This Privacy Policy applies to **marantzControl** (also distributed as **Controller for Marantz M-CR510**), an open-source Windows desktop controller for the Marantz M-CR510 (Melody Stream) network receiver.

## 1. Summary

**marantzControl does not collect, store, sell, or transmit any personal data, usage analytics, crash telemetry, or tracking identifiers.**

## 2. Information Stored Locally on Your Device

To remember your preferences between launches, the application stores a small JSON configuration file strictly on your own Windows PC:

- **Standard location:** `%APPDATA%\MarantzCR510\config.json`
- **Portable mode:** `marantz-cr510.json` next to `marantz-cr510.exe` (when present)

Stored settings consist solely of your receiver's local LAN IP/hostname and Telnet port, up to 6 recent LAN hosts, chosen UI finish (`Graphite` or `Silver`), volume soft limit, background OSD poll interval, optional local Favorite slot display labels, optional locally bookmarked Web Radio stations, and custom `SI` input wire-code aliases. You can delete this file at any time to remove all stored settings.

## 3. Local Network & Optional Web Radio Directory Communication

When you click **Connect**, **Scan LAN**, or start a Web Radio stream, the application communicates on your local home network (LAN) directly with your Marantz M-CR510 receiver using:

- **TCP Port 23** (Telnet control commands and status frames)
- **HTTP Port 80** (local XML OSD/status sync and favorite recall on the receiver)
- **HTTP Port 8080** (local UPnP/DLNA `AVTransport` playback when starting a station from the Web Radio Browser)
- **UDP Ports 5353 (mDNS) and 1900 (SSDP/UPnP)** during manual **Scan LAN** device discovery

Only when you explicitly open or search inside the optional **Web Radio Browser** window does the application make HTTPS `GET` requests to the free, open-source community **Radio Browser** API (`*.api.radio-browser.info`) to retrieve public station listings. When you start a radio station, **marantzControl** checks stream redirect/`Content-Type` headers, and — for stations that strictly require `https://` (which the 2013 M-CR510 cannot decode natively) — fetches the selected public audio stream over Windows `WinHTTP` and relays it strictly over your local LAN to the configured M-CR510 IP address (not as an open proxy). No personal information, device identifiers, or tracking headers are sent, and no background cloud calls happen unless you open the Web Radio Browser.

## 4. Third-Party Services & SDKs

marantzControl contains **no third-party analytics SDKs, advertising frameworks, or external telemetry libraries**.

## 5. Trademark & Non-Affiliation Notice

marantzControl is an independent open-source utility licensed under the [MIT License](LICENSE) and is not affiliated with or endorsed by Marantz or Masimo Consumer.

## 6. Contact

If you have any questions about this Privacy Policy or the application's privacy practices, please open an issue on GitHub:

<https://github.com/guidooswald/marantzControl/issues>
