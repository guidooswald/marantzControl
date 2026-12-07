//! Marantz-only LAN device discovery via concurrent mDNS (UDP `5353`) and SSDP/UPnP (`1900`).
//!
//! Filters out non-Marantz UPnP renderers (NAS boxes, Sonos, TVs) and enforces strict SSRF guards
//! before fetching any UPnP `LOCATION` XML descriptor (origin-IP match, private/link-local LAN only,
//! CRLF rejection, and `64 KiB` read cap).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Upper bound on bytes read from a discovered UPnP XML descriptor (`64 KiB`).
const MAX_UPNP_XML_BYTES: u64 = 65_536;

/// Receiver entry surfaced in the "Scan LAN" discovery dialog.
#[derive(Debug, Clone)]
pub struct DiscoveredDevice {
    pub ip: String,
    pub name: String,
    pub model: String,
    pub mdns_host: Option<String>,
}

/// Spawns a non-blocking background LAN scan and wakes `egui` once results arrive.
pub fn scan_lan_async(
    egui_ctx: eframe::egui::Context,
) -> mpsc::Receiver<Vec<DiscoveredDevice>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let results = discover_marantz_devices();
        let _ = tx.send(results);
        egui_ctx.request_repaint();
    });
    rx
}

/// Returns `true` only if any advertised identity/host string matches a Marantz audio receiver.
pub fn is_marantz_match(
    name: &str,
    model: &str,
    manufacturer: &str,
    server: &str,
    location: &str,
    mdns_host: Option<&str>,
) -> bool {
    let combined = format!(
        "{name} {model} {manufacturer} {server} {location} {}",
        mdns_host.unwrap_or("")
    )
    .to_ascii_lowercase();

    const MARKERS: &[&str] = &[
        "marantz",
        "m-cr510",
        "m-cr610",
        "m-cr",
        "cr510",
        "cr-510",
        "melody stream",
        "melody media",
    ];
    MARKERS.iter().any(|m| combined.contains(m))
}

#[derive(Default)]
struct MergedDevice {
    name: String,
    model: String,
    manufacturer: String,
    server: String,
    location: String,
    sender_ip: Option<IpAddr>,
    mdns_host: Option<String>,
}

fn discover_marantz_devices() -> Vec<DiscoveredDevice> {
    let mut by_ip: BTreeMap<String, MergedDevice> = BTreeMap::new();

    // Run mDNS and SSDP concurrently so total scan latency stays ~2.4s
    let mdns_handle = thread::spawn(discover_mdns_entries);
    let ssdp_entries = discover_ssdp_entries();

    for (ip, entry) in ssdp_entries {
        by_ip.insert(ip, entry);
    }

    if let Ok(mdns_entries) = mdns_handle.join() {
        for (ip, mdns) in mdns_entries {
            let slot = by_ip.entry(ip).or_default();
            if slot.mdns_host.is_none() {
                slot.mdns_host = mdns.mdns_host;
            }
            if slot.name.is_empty() && !mdns.name.is_empty() {
                slot.name = mdns.name;
            }
            if slot.model.is_empty() && !mdns.model.is_empty() {
                slot.model = mdns.model;
            }
        }
    }

    // Native OS mDNS fallback for Marantz-M-CR510.local
    for host in ["Marantz-M-CR510.local", "Marantz-M-CR610.local"] {
        if let Ok(addrs) = (host, 23u16).to_socket_addrs() {
            for addr in addrs {
                if let std::net::IpAddr::V4(v4) = addr.ip() {
                    let ip = v4.to_string();
                    let slot = by_ip.entry(ip).or_default();
                    if slot.mdns_host.is_none() {
                        slot.mdns_host = Some(host.to_string());
                    }
                    if slot.name.is_empty() {
                        slot.name = "Marantz M-CR510".to_string();
                    }
                }
            }
        }
    }

    let mut devices: Vec<DiscoveredDevice> = by_ip
        .into_iter()
        .filter(|(_, d)| {
            is_marantz_match(
                &d.name,
                &d.model,
                &d.manufacturer,
                &d.server,
                &d.location,
                d.mdns_host.as_deref(),
            )
        })
        .map(|(ip, d)| {
            let name = if !d.name.is_empty() {
                d.name
            } else if let Some(host) = &d.mdns_host {
                host.trim_end_matches(".local").to_string()
            } else {
                "Marantz Network Receiver".to_string()
            };
            let model = if !d.model.is_empty() {
                d.model
            } else if !d.server.is_empty() {
                d.server
            } else {
                "Marantz Audio".to_string()
            };
            DiscoveredDevice {
                ip,
                name,
                model,
                mdns_host: d.mdns_host,
            }
        })
        .collect();

    devices.sort_by(|a, b| a.ip.cmp(&b.ip));
    devices
}

/// Sends UPnP `M-SEARCH` probes and enriches matching responders from their local device XML descriptor.
fn discover_ssdp_entries() -> BTreeMap<String, MergedDevice> {
    let mut out: BTreeMap<String, MergedDevice> = BTreeMap::new();
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return out;
    };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(200)));

    for st in [
        "urn:schemas-upnp-org:device:MediaRenderer:1",
        "ssdp:all",
    ] {
        let req = format!(
            "M-SEARCH * HTTP/1.1\r\n\
             HOST: 239.255.255.250:1900\r\n\
             MAN: \"ssdp:discover\"\r\n\
             MX: 2\r\n\
             ST: {st}\r\n\r\n"
        );
        let _ = socket.send_to(req.as_bytes(), "239.255.255.250:1900");
    }

    let deadline = Instant::now() + Duration::from_millis(2000);
    let mut buf = [0u8; 4096];

    while Instant::now() < deadline {
        if let Ok((len, addr)) = socket.recv_from(&mut buf) {
            let ip = addr.ip().to_string();
            let text = String::from_utf8_lossy(&buf[..len]);
            let location = extract_header(&text, "LOCATION");
            let server = extract_header(&text, "SERVER");
            let entry = out.entry(ip).or_default();
            if entry.sender_ip.is_none() {
                entry.sender_ip = Some(addr.ip());
            }
            if entry.location.is_empty() && !location.is_empty() {
                entry.location = location;
            }
            if entry.server.is_empty() && !server.is_empty() {
                entry.server = server;
            }
        }
    }

    for entry in out.values_mut() {
        if !entry.location.is_empty()
            && let Some(sender_ip) = entry.sender_ip
            && let Some((friendly, model, mfr)) = fetch_upnp_xml_info(&entry.location, sender_ip)
        {
            entry.name = friendly;
            entry.model = model;
            entry.manufacturer = mfr;
        }
    }

    out
}

/// Sends DNS-SD `PTR` and `.local` `A` multicast queries for AirPlay/HTTP/Spotify services.
fn discover_mdns_entries() -> BTreeMap<String, MergedDevice> {
    let mut out: BTreeMap<String, MergedDevice> = BTreeMap::new();
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return out;
    };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = socket.set_multicast_ttl_v4(255);

    let mdns_dest = "224.0.0.251:5353";
    // DNS-SD PTR queries (QTYPE=12) + direct A queries (QTYPE=1)
    let queries: [(&str, u16); 5] = [
        ("_raop._tcp.local", 12),
        ("_http._tcp.local", 12),
        ("_spotify-connect._tcp.local", 12),
        ("Marantz-M-CR510.local", 1),
        ("Marantz-M-CR610.local", 1),
    ];
    for (name, qtype) in queries {
        let pkt = build_mdns_query(name, qtype);
        let _ = socket.send_to(&pkt, mdns_dest);
    }

    let deadline = Instant::now() + Duration::from_millis(2000);
    let mut buf = [0u8; 4096];

    let mut a_records: Vec<(String, Ipv4Addr)> = Vec::new();
    let mut host_hints: Vec<(String, String)> = Vec::new();

    while Instant::now() < deadline {
        if let Ok((len, _addr)) = socket.recv_from(&mut buf) {
            let parsed = parse_mdns_response(&buf[..len]);
            a_records.extend(parsed.a_records);
            host_hints.extend(parsed.host_hints);
        }
    }

    for (host_name, ip) in a_records {
        let ip_str = ip.to_string();
        let lower = host_name.to_ascii_lowercase();
        let hint_name = host_hints
            .iter()
            .find(|(target, _)| target.eq_ignore_ascii_case(&host_name))
            .map(|(_, label)| label.clone())
            .unwrap_or_default();

        if is_marantz_match(&hint_name, "", "", "", "", Some(&lower)) {
            let entry = out.entry(ip_str).or_default();
            entry.mdns_host = Some(host_name.trim_end_matches('.').to_string());
            if !hint_name.is_empty() {
                entry.name = hint_name;
            }
        }
    }

    out
}

/// Builds an RFC 6762 mDNS standard query packet (`QU` unicast-response bit set).
fn build_mdns_query(domain: &str, qtype: u16) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(64);
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ID
    pkt.extend_from_slice(&0u16.to_be_bytes()); // Flags (Standard query)
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT = 1
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ANCOUNT
    pkt.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ARCOUNT

    for label in domain.trim_end_matches('.').split('.') {
        let bytes = label.as_bytes();
        if bytes.is_empty() || bytes.len() > 63 {
            continue;
        }
        pkt.push(bytes.len() as u8);
        pkt.extend_from_slice(bytes);
    }
    pkt.push(0); // Root label
    pkt.extend_from_slice(&qtype.to_be_bytes());
    pkt.extend_from_slice(&0x8001u16.to_be_bytes()); // QU (unicast response) + IN class
    pkt
}

#[derive(Default)]
struct ParsedMdnsPacket {
    a_records: Vec<(String, Ipv4Addr)>,
    host_hints: Vec<(String, String)>,
}

/// Decodes bounded DNS/mDNS `A`, `PTR`, and `SRV` records while guarding against pointer-loop bombs.
fn parse_mdns_response(pkt: &[u8]) -> ParsedMdnsPacket {
    let mut out = ParsedMdnsPacket::default();
    if pkt.len() < 12 {
        return out;
    }

    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
    let ancount = u16::from_be_bytes([pkt[6], pkt[7]]) as usize;
    let nscount = u16::from_be_bytes([pkt[8], pkt[9]]) as usize;
    let arcount = u16::from_be_bytes([pkt[10], pkt[11]]) as usize;

    let mut offset = 12usize;
    for _ in 0..qdcount.min(32) {
        let Some((_, next)) = parse_dns_name(pkt, offset) else {
            return out;
        };
        if next + 4 > pkt.len() {
            return out;
        }
        offset = next + 4;
    }

    let total_rrs = ancount.saturating_add(nscount).saturating_add(arcount).min(128);
    for _ in 0..total_rrs {
        let Some((rr_name, after_name)) = parse_dns_name(pkt, offset) else {
            break;
        };
        if after_name + 10 > pkt.len() {
            break;
        }
        let rtype = u16::from_be_bytes([pkt[after_name], pkt[after_name + 1]]);
        let rdlength = u16::from_be_bytes([pkt[after_name + 8], pkt[after_name + 9]]) as usize;
        let rdata_start = after_name + 10;
        if rdata_start + rdlength > pkt.len() {
            break;
        }

        match rtype {
            // A record
            1 if rdlength == 4 => {
                let ip = Ipv4Addr::new(
                    pkt[rdata_start],
                    pkt[rdata_start + 1],
                    pkt[rdata_start + 2],
                    pkt[rdata_start + 3],
                );
                out.a_records.push((rr_name, ip));
            }
            // PTR record
            12 => {
                if let Some((target, _)) = parse_dns_name(pkt, rdata_start) {
                    let friendly = clean_service_instance(&target);
                    if !friendly.is_empty() {
                        out.host_hints.push((target, friendly));
                    }
                }
            }
            // SRV record: priority(2) + weight(2) + port(2) + target
            33 if rdlength > 6 => {
                if let Some((target, _)) = parse_dns_name(pkt, rdata_start + 6) {
                    let friendly = clean_service_instance(&rr_name);
                    if !friendly.is_empty() {
                        out.host_hints.push((target, friendly));
                    }
                }
            }
            _ => {}
        }

        offset = rdata_start + rdlength;
    }

    out
}

fn clean_service_instance(name: &str) -> String {
    let head = name.split("._").next().unwrap_or(name);
    // RAOP instances look like "0005CD3A1234@Marantz M-CR510"
    let stripped = match head.split_once('@') {
        Some((_, right)) => right,
        None => head,
    };
    stripped.trim().to_string()
}

/// Decodes an RFC 1035 label sequence with bounded pointer compression (`<= 16` jumps, `<= 64` labels).
fn parse_dns_name(pkt: &[u8], start: usize) -> Option<(String, usize)> {
    let mut labels: Vec<String> = Vec::new();
    let mut pos = start;
    let mut end_offset = None;
    let mut jumps = 0usize;

    while pos < pkt.len() && labels.len() < 64 {
        let len = pkt[pos];
        if len == 0 {
            if end_offset.is_none() {
                end_offset = Some(pos + 1);
            }
            break;
        }
        if (len & 0xC0) == 0xC0 {
            if pos + 1 >= pkt.len() || jumps >= 16 {
                return None;
            }
            let ptr = (((len & 0x3F) as usize) << 8) | (pkt[pos + 1] as usize);
            if ptr >= pkt.len() {
                return None;
            }
            if end_offset.is_none() {
                end_offset = Some(pos + 2);
            }
            pos = ptr;
            jumps += 1;
            continue;
        }
        let label_len = len as usize;
        pos += 1;
        if pos + label_len > pkt.len() {
            return None;
        }
        labels.push(String::from_utf8_lossy(&pkt[pos..pos + label_len]).to_string());
        pos += label_len;
    }

    end_offset.map(|end| (labels.join("."), end))
}

fn extract_header(resp: &str, name: &str) -> String {
    let target = format!("{}:", name.to_ascii_lowercase());
    for line in resp.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix(&target) {
            let offset = line.len() - rest.len();
            return line[offset..].trim().to_string();
        }
    }
    String::new()
}

/// Validates that an SSDP `LOCATION` URL is plain `http://`, CRLF-free, matches the UDP sender IP,
/// and targets a non-loopback RFC 1918 private or RFC 3927 link-local IPv4 address.
fn validate_upnp_location(url: &str, sender_ip: IpAddr) -> Option<(SocketAddr, String)> {
    let without_scheme = url.trim().strip_prefix("http://")?;
    let (host_port, path) = match without_scheme.find('/') {
        Some(idx) => (&without_scheme[..idx], &without_scheme[idx..]),
        None => (without_scheme, "/"),
    };
    if !path.starts_with('/')
        || path
            .chars()
            .any(|ch| (ch as u32) < 0x20 || (ch as u32) == 0x7F || ch.is_ascii_whitespace())
    {
        return None;
    }
    let addr: SocketAddr = host_port.parse().ok()?;
    if addr.ip() != sender_ip {
        return None;
    }
    match addr.ip() {
        IpAddr::V4(v4)
            if (v4.is_private() || v4.is_link_local())
                && !v4.is_loopback()
                && !v4.is_unspecified()
                && !v4.is_multicast()
                && !v4.is_broadcast() =>
        {
            Some((addr, path.to_string()))
        }
        _ => None,
    }
}

fn fetch_upnp_xml_info(url: &str, sender_ip: IpAddr) -> Option<(String, String, String)> {
    let (addr, path) = validate_upnp_location(url, sender_ip)?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(750)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(750)));
    let req = format!("GET {path} HTTP/1.0\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).ok()?;

    let mut raw = Vec::new();
    let _ = stream.take(MAX_UPNP_XML_BYTES).read_to_end(&mut raw);
    let body = String::from_utf8_lossy(&raw);
    let friendly = extract_xml_tag(&body, "friendlyName").unwrap_or_default();
    let model = extract_xml_tag(&body, "modelName").unwrap_or_default();
    let mfr = extract_xml_tag(&body, "manufacturer").unwrap_or_default();
    if friendly.is_empty() && model.is_empty() && mfr.is_empty() {
        None
    } else {
        Some((friendly, model, mfr))
    }
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_only_marantz_devices() {
        assert!(is_marantz_match(
            "",
            "",
            "",
            "",
            "",
            Some("Marantz-M-CR510.local")
        ));
        assert!(is_marantz_match(
            "Living Room",
            "M-CR510",
            "Marantz",
            "",
            "",
            None
        ));
        assert!(!is_marantz_match(
            "Synology DiskStation",
            "DS920+",
            "Synology",
            "Linux/3.10 UPnP/1.0",
            "http://192.0.2.20:5000/desc.xml",
            Some("DiskStation.local")
        ));
        assert!(!is_marantz_match(
            "Sonos One",
            "Sonos",
            "Sonos, Inc.",
            "",
            "",
            Some("SonosZP.local")
        ));
    }

    #[test]
    fn validates_upnp_location_against_ssrf_and_crlf() {
        let lan_sender = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50));
        let ok = validate_upnp_location("http://192.168.1.50:8080/description.xml", lan_sender);
        assert_eq!(
            ok.map(|(a, p)| (a.to_string(), p)),
            Some(("192.168.1.50:8080".to_string(), "/description.xml".to_string()))
        );

        // Reject sender IP mismatch
        assert!(validate_upnp_location("http://192.168.1.99:8080/description.xml", lan_sender).is_none());
        // Reject loopback even if sender spoofed or matched
        assert!(
            validate_upnp_location(
                "http://127.0.0.1:8080/description.xml",
                IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))
            )
            .is_none()
        );
        // Reject link-local metadata mismatch
        assert!(validate_upnp_location("http://169.254.169.254:80/latest/meta-data", lan_sender).is_none());
        // Reject public IPs
        assert!(
            validate_upnp_location(
                "http://192.0.2.10:80/desc.xml",
                IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))
            )
            .is_none()
        );
        // Reject CRLF / whitespace injection in path
        assert!(
            validate_upnp_location(
                "http://192.168.1.50:8080/desc.xml\r\nEvil: 1",
                lan_sender
            )
            .is_none()
        );
    }

    #[test]
    fn parses_mdns_a_and_srv_with_pointer_compression() {
        // Build a synthetic mDNS response with:
        // Answer 1: SRV for "0005CD3A1122@Marantz M-CR510._raop._tcp.local" -> "Marantz-M-CR510.local"
        // Answer 2: A for pointer to "Marantz-M-CR510.local" -> 192.0.2.10
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&0u16.to_be_bytes()); // ID
        pkt.extend_from_slice(&0x8400u16.to_be_bytes()); // Response + AA
        pkt.extend_from_slice(&0u16.to_be_bytes()); // QDCOUNT
        pkt.extend_from_slice(&2u16.to_be_bytes()); // ANCOUNT = 2
        pkt.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT
        pkt.extend_from_slice(&0u16.to_be_bytes()); // ARCOUNT

        // RR1 name: 0005CD3A1122@Marantz M-CR510._raop._tcp.local
        for lbl in ["0005CD3A1122@Marantz M-CR510", "_raop", "_tcp", "local"] {
            pkt.push(lbl.len() as u8);
            pkt.extend_from_slice(lbl.as_bytes());
        }
        pkt.push(0);
        pkt.extend_from_slice(&33u16.to_be_bytes()); // SRV
        pkt.extend_from_slice(&1u16.to_be_bytes()); // IN
        pkt.extend_from_slice(&120u32.to_be_bytes()); // TTL
        // Target offset starts at: current pkt.len() + 2 (rdlength) + 6 (prio/weight/port)
        let target_offset = pkt.len() + 2 + 6;
        let srv_rdlen = 6 + (1 + 15 + 1 + 5 + 1); // "Marantz-M-CR510" (15) + "local" (5)
        pkt.extend_from_slice(&(srv_rdlen as u16).to_be_bytes());
        pkt.extend_from_slice(&0u16.to_be_bytes());
        pkt.extend_from_slice(&0u16.to_be_bytes());
        pkt.extend_from_slice(&5000u16.to_be_bytes());
        pkt.push(15);
        pkt.extend_from_slice(b"Marantz-M-CR510");
        pkt.push(5);
        pkt.extend_from_slice(b"local");
        pkt.push(0);

        // RR2 name: pointer to target_offset ("Marantz-M-CR510.local")
        let ptr = 0xC000u16 | (target_offset as u16);
        pkt.extend_from_slice(&ptr.to_be_bytes());
        pkt.extend_from_slice(&1u16.to_be_bytes()); // A
        pkt.extend_from_slice(&1u16.to_be_bytes()); // IN
        pkt.extend_from_slice(&120u32.to_be_bytes()); // TTL
        pkt.extend_from_slice(&4u16.to_be_bytes()); // RDLENGTH = 4
        pkt.extend_from_slice(&[192, 0, 2, 10]);

        let parsed = parse_mdns_response(&pkt);
        assert_eq!(parsed.a_records.len(), 1);
        assert_eq!(parsed.a_records[0].0, "Marantz-M-CR510.local");
        assert_eq!(parsed.a_records[0].1, Ipv4Addr::new(192, 0, 2, 10));
        assert_eq!(parsed.host_hints.len(), 1);
        assert_eq!(parsed.host_hints[0].0, "Marantz-M-CR510.local");
        assert_eq!(parsed.host_hints[0].1, "Marantz M-CR510");
    }
}
