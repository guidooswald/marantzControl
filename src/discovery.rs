use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct DiscoveredDevice {
    pub ip: String,
    pub name: String,
    pub model: String,
    pub is_marantz: bool,
}

pub fn scan_lan_async(
    egui_ctx: eframe::egui::Context,
) -> mpsc::Receiver<Vec<DiscoveredDevice>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let results = discover_ssdp_devices();
        let _ = tx.send(results);
        egui_ctx.request_repaint();
    });
    rx
}

fn discover_ssdp_devices() -> Vec<DiscoveredDevice> {
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return Vec::new();
    };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(250)));

    let targets = [
        "urn:schemas-upnp-org:device:MediaRenderer:1",
        "ssdp:all",
    ];
    for st in targets {
        let req = format!(
            "M-SEARCH * HTTP/1.1\r\n\
             HOST: 239.255.255.250:1900\r\n\
             MAN: \"ssdp:discover\"\r\n\
             MX: 2\r\n\
             ST: {st}\r\n\r\n"
        );
        let _ = socket.send_to(req.as_bytes(), "239.255.255.250:1900");
    }

    let deadline = Instant::now() + Duration::from_millis(2400);
    let mut found: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut buf = [0u8; 4096];

    while Instant::now() < deadline {
        match socket.recv_from(&mut buf) {
            Ok((len, addr)) => {
                let ip = addr.ip().to_string();
                let text = String::from_utf8_lossy(&buf[..len]);
                let location = extract_header(&text, "LOCATION");
                let server = extract_header(&text, "SERVER");
                let entry = found.entry(ip).or_insert_with(|| (String::new(), String::new()));
                if entry.0.is_empty() && !location.is_empty() {
                    entry.0 = location;
                }
                if entry.1.is_empty() && !server.is_empty() {
                    entry.1 = server;
                }
            }
            Err(_) => continue,
        }
    }

    let mut devices: Vec<DiscoveredDevice> = found
        .into_iter()
        .map(|(ip, (location, server))| {
            let mut name = String::new();
            let mut model = String::new();
            if !location.is_empty()
                && let Some((friendly, mdl)) = fetch_upnp_xml_info(&location)
            {
                name = friendly;
                model = mdl;
            }
            let combined = format!("{name} {model} {server} {location}").to_ascii_lowercase();
            let is_marantz = combined.contains("marantz")
                || combined.contains("m-cr")
                || combined.contains("cr510")
                || combined.contains("denon")
                || combined.contains("dm-");

            if name.is_empty() {
                name = if is_marantz {
                    "Marantz Network Receiver".to_string()
                } else {
                    "UPnP Device".to_string()
                };
            }
            if model.is_empty() && !server.is_empty() {
                model = server;
            }
            DiscoveredDevice {
                ip,
                name,
                model,
                is_marantz,
            }
        })
        .collect();

    devices.sort_by(|a, b| b.is_marantz.cmp(&a.is_marantz).then(a.ip.cmp(&b.ip)));
    devices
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

fn fetch_upnp_xml_info(url: &str) -> Option<(String, String)> {
    let without_scheme = url.strip_prefix("http://")?;
    let (host_port, path) = match without_scheme.find('/') {
        Some(idx) => (&without_scheme[..idx], &without_scheme[idx..]),
        None => (without_scheme, "/"),
    };
    let addr: SocketAddr = host_port.parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(750)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(750)));
    let req = format!("GET {path} HTTP/1.0\r\nHost: {host_port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).ok()?;

    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let body = String::from_utf8_lossy(&raw);
    let friendly = extract_xml_tag(&body, "friendlyName").unwrap_or_default();
    let model = extract_xml_tag(&body, "modelName").unwrap_or_default();
    if friendly.is_empty() && model.is_empty() {
        None
    } else {
        Some((friendly, model))
    }
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}
