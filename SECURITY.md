# Security Policy & Audit Report

## Security Model

**Marantz M-CR510 Control** communicates over your **local area network (LAN)** using the Marantz M-CR510's built-in **Telnet (TCP port 23)**, **HTTP/1.0 XML (TCP port 80)**, **mDNS (UDP 5353)**, and **SSDP / UPnP (UDP 1900 + LAN TCP)** interfaces.

Because the M-CR510 firmware itself provides these local control protocols in cleartext without authentication, **run this application only on trusted home / private LANs**. Never expose ports `23`, `80`, or `8080` of the receiver to the public Internet.

---

## Security & Dependency Audit Report (2026-12-06)

### Scope
- All Rust source files (`src/*.rs`, `build.rs`)
- All 277 locked crates in `Cargo.lock` queried against OSV / RustSec
- Static analysis via `cargo clippy --all-targets`
- Privacy & secrets review across repository files, screenshots (`docs/screenshots/*.png`), and Git commit history

### Findings & Remediations

| Severity | Finding | Location | Status | Fix Applied |
| :--- | :--- | :--- | :--- | :--- |
| **Medium** | SSDP `LOCATION` SSRF, unbounded UPnP HTTP read (OOM DoS), and HTTP path CRLF injection | `src/discovery.rs` (`fetch_upnp_xml_info`) | **Resolved** | `validate_upnp_location` enforces `addr.ip() == sender_ip`, private/link-local IPv4 only (rejects loopback, unspecified, multicast, broadcast, and public IPs), rejects control/whitespace characters in paths, and caps HTTP XML reads at `64 KiB` (`take(65_536)`). |
| **Low** | Unbounded Telnet RX line buffer and multi-line CRLF command injection | `src/telnet.rs`, `src/protocol.rs` | **Resolved** | `c.rx_buf` is capped at `64 KiB` (`MAX_TELNET_RX_BUF`, disconnects cleanly if exceeded). `ClientAction::SendCommand` rejects `\r`/`\n`, and `InputSource::to_wire_command` strips `\r`/`\n`. |
| **Low** | Unvalidated HTTP host/path tokens | `src/http_api.rs` | **Resolved** | `validate_http_token` validates both host and path before writing HTTP/1.0 requests, rejecting empty values, ASCII whitespace, and control bytes (`< 0x20`, `0x7F`). |
| **Low** | mDNS packet RR/label bounds and out-of-bounds compression pointer check | `src/discovery.rs` (`parse_mdns_response`, `parse_dns_name`) | **Resolved** | Caps `qdcount` (`<= 32`), total resource records (`<= 128`), and DNS labels (`< 64`), and verifies pointer targets fall inside the packet before dereferencing. |
| **Low** | Potential integer overflow in screenshot BMP size calculation | `src/app.rs` (`save_color_image_bmp`) | **Resolved** | Switched to checked conversions and checked multiplication (`try_from`, `checked_mul`, `checked_add`). |
| **Info** | Sample LAN IP literal in unit test fixture | `src/discovery.rs` | **Resolved** | Replaced with RFC 5737 documentation IPv4 test addresses (`192.0.2.10`, `192.0.2.20`). |

### Dependency Audit
- **277 locked crates** in `Cargo.lock` checked against OSV / RustSec: **0 known security vulnerabilities (CVEs)**.
- **1 informational advisory:** [`RUSTSEC-2026-0192`](https://rustsec.org/advisories/RUSTSEC-2026-0192.html) — `ttf-parser 0.25.1` (transitive dependency via `eframe 0.31.1`) is marked **unmaintained** (no CVE reported). In this application it only parses `eframe`'s built-in default font and local Windows system fonts (`bahnschrift.ttf`, `consola.ttf`).

### Code & Privacy Verification
- **`unsafe` Rust code:** None (`0` unsafe blocks in project source files).
- **Clippy (`cargo clippy --all-targets`):** Clean (`0` warnings).
- **Secrets / PII:** No API keys, passwords, tokens, MAC addresses, or personal emails in source files, screenshots (header IP blurred), or commit metadata (`users.noreply.github.com`).

---

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `0.2.x` | Yes |
| `0.1.x` | Yes |

## Reporting a Vulnerability

If you discover a security issue in this repository, please report it responsibly via [GitHub Security Advisories](../../security/advisories/new) or open an issue without posting sensitive network details.
