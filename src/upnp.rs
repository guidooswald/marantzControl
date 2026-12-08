//! Zero-dependency UPnP/DLNA `AVTransport:1` client on TCP port `8080` for streaming web radio.
//!
//! Pushes plain `http://` audio streams (resolved through any HTTP redirects) directly to the
//! Marantz M-CR510's embedded DLNA MediaRenderer (`/AVTransport/ctrl`) using `SetAVTransportURI`
//! and `Play`, and surfaces concise traffic logs for the Console drawer.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::http_api::HttpLogKind;

const UPNP_PORT: u16 = 8080;
const AV_TRANSPORT_PATH: &str = "/AVTransport/ctrl";
const AV_TRANSPORT_SVC: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
const IO_TIMEOUT: Duration = Duration::from_millis(3000);
const REDIRECT_PROBE_TIMEOUT: Duration = Duration::from_millis(2500);
const MAX_SOAP_RESPONSE_BYTES: usize = 65_536;
const MAX_REDIRECT_HOPS: usize = 5;

/// Escapes XML special characters (`&`, `<`, `>`, `"`, `'`) cleanly for SOAP and DIDL-Lite payloads.
pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Maps a Radio Browser codec string to an M-CR510 `GetProtocolInfo` Sink DLNA `protocolInfo` value.
pub fn protocol_info_for_codec(codec: &str) -> &'static str {
    match codec.trim().to_ascii_uppercase().as_str() {
        "MP3" => "http-get:*:audio/mpeg:*",
        "AAC" | "AAC+" | "MP4" | "M4A" => "http-get:*:audio/mp4:*",
        "FLAC" => "http-get:*:audio/flac:*",
        "WAV" => "http-get:*:audio/wav:*",
        "WMA" => "http-get:*:audio/x-ms-wma:*",
        _ => "http-get:*:audio/mpeg:*",
    }
}

/// Builds a DLNA-compatible `<DIDL-Lite>` metadata fragment describing a web radio stream.
pub fn build_didl_lite(
    title: &str,
    artist: &str,
    album: &str,
    stream_url: &str,
    protocol_info: &str,
) -> String {
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
         <item id=\"0\" parentID=\"-1\" restricted=\"1\">\
         <dc:title>{}</dc:title>\
         <upnp:artist>{}</upnp:artist>\
         <upnp:album>{}</upnp:album>\
         <upnp:class>object.item.audioItem.musicTrack</upnp:class>\
         <res protocolInfo=\"{}\">{}</res>\
         </item></DIDL-Lite>",
        xml_escape(title),
        xml_escape(artist),
        xml_escape(album),
        xml_escape(protocol_info),
        xml_escape(stream_url),
    )
}

/// Returns an explanatory format label if a stream `Content-Type` is rejected by the M-CR510 DLNA renderer.
pub fn unsupported_stream_content_type(ct: &str) -> Option<&'static str> {
    let media_type = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match media_type.as_str() {
        "audio/aac" | "audio/aacp" | "audio/x-aac" | "audio/vnd.dlna.adts" => {
            Some("raw ADTS AAC (`audio/aac`)")
        }
        "audio/ogg" | "application/ogg" | "audio/opus" => Some("Ogg/Opus (`audio/ogg`)"),
        "application/vnd.apple.mpegurl" | "application/x-mpegurl" => Some("HLS playlist (m3u8)"),
        _ => None,
    }
}

/// Result of resolving an `http://` or `https://` web radio URL for M-CR510 playback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamResolution {
    DirectHttp {
        url: String,
        downgraded_from_https: bool,
    },
    NeedsHttpsRelay {
        https_url: String,
        reason: String,
    },
}

/// Converts an `https://` URL on the default TLS port (`443` or omitted) into a plain `http://`
/// candidate so stations that still serve unencrypted audio can play directly on the M-CR510.
///
/// Explicit non-443 TLS ports (such as `:8443`) return `None` to go straight to the local relay.
pub fn http_downgrade_candidate(https_url: &str) -> Option<String> {
    let after_scheme = https_url.trim().strip_prefix("https://")?;
    let (authority, path) = match after_scheme.find('/') {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, "/"),
    };
    if authority.is_empty()
        || authority.chars().any(|c| c.is_ascii_whitespace() || (c as u32) < 0x20)
        || path.chars().any(|c| c.is_ascii_whitespace() || (c as u32) < 0x20)
    {
        return None;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let close = rest.find(']')?;
        let host = &authority[..=close + 1];
        let after = &rest[close + 1..];
        if after.is_empty() {
            return Some(format!("http://{authority}{path}"));
        }
        if after == ":443" {
            return Some(format!("http://{host}{path}"));
        }
        return None;
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        if port_str == "443" {
            return Some(format!("http://{host}{path}"));
        }
        if port_str.parse::<u16>().is_ok() {
            return None;
        }
    }
    Some(format!("http://{authority}{path}"))
}

fn is_non_audio_text_content_type(ct: &str) -> bool {
    let media_type = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    media_type.starts_with("text/")
        || media_type == "application/xhtml+xml"
        || media_type == "application/xml"
        || media_type == "application/json"
}

fn probe_http_downgrade_chain(http_url: &str) -> Result<Option<Vec<String>>, String> {
    let mut current = http_url.to_string();
    let mut hops = vec![current.clone()];
    for _ in 0..MAX_REDIRECT_HOPS {
        let Some((status, location, content_type)) = probe_http_redirect(&current) else {
            return Ok(None);
        };
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            if status != 200 {
                return Ok(None);
            }
            if let Some(ct) = content_type.as_deref() {
                if let Some(label) = unsupported_stream_content_type(ct) {
                    return Err(format!(
                        "This stream serves {label}, which the M-CR510 DLNA renderer cannot play (File Format Error). Try an MP3 or FLAC quality or another station."
                    ));
                }
                if is_non_audio_text_content_type(ct) {
                    return Ok(None);
                }
            }
            return Ok(Some(hops));
        }
        let Some(loc) = location else {
            return Ok(None);
        };
        let next = resolve_redirect_target(&current, &loc);
        if !next.starts_with("http://") || hops.contains(&next) {
            return Ok(None);
        }
        hops.push(next.clone());
        current = next;
    }
    Ok(None)
}

/// Resolves an `http://` or `https://` radio stream URL into either a clean direct `http://` target
/// or an instruction to bridge the stream through the local `HTTPS -> HTTP` relay.
pub fn resolve_stream_target(url: &str) -> Result<StreamResolution, String> {
    let current_trimmed = url.trim();
    if current_trimmed.chars().any(|c| c.is_ascii_whitespace() || (c as u32) < 0x20) {
        return Err("Invalid whitespace or control character in stream URL.".to_string());
    }

    if current_trimmed.starts_with("https://") {
        if let Some(http_url) = http_downgrade_candidate(current_trimmed)
            && let Some(hops) = probe_http_downgrade_chain(&http_url)?
        {
            return Ok(StreamResolution::DirectHttp {
                url: choose_best_hop_url(&hops),
                downgraded_from_https: true,
            });
        }
        return Ok(StreamResolution::NeedsHttpsRelay {
            https_url: current_trimmed.to_string(),
            reason: "Station requires HTTPS".to_string(),
        });
    }

    if !current_trimmed.starts_with("http://") {
        return Err("Only http:// and https:// audio streams are supported.".to_string());
    }

    let mut current = current_trimmed.to_string();
    let mut hops = vec![current.clone()];
    for _ in 0..MAX_REDIRECT_HOPS {
        let Some((status, location, content_type)) = probe_http_redirect(&current) else {
            break;
        };
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            if let Some(ct) = content_type.as_deref()
                && let Some(label) = unsupported_stream_content_type(ct)
            {
                return Err(format!(
                    "This stream serves {label}, which the M-CR510 DLNA renderer cannot play (File Format Error). Try an MP3 or FLAC quality or another station."
                ));
            }
            break;
        }
        let Some(loc) = location else {
            break;
        };
        let next = resolve_redirect_target(&current, &loc);
        if next.starts_with("https://") {
            return Ok(StreamResolution::NeedsHttpsRelay {
                https_url: next,
                reason: "Stream redirects to HTTPS".to_string(),
            });
        }
        if !next.starts_with("http://") || hops.contains(&next) {
            break;
        }
        hops.push(next.clone());
        current = next;
    }

    Ok(StreamResolution::DirectHttp {
        url: choose_best_hop_url(&hops),
        downgraded_from_https: false,
    })
}

fn resolve_redirect_target(base_url: &str, location: &str) -> String {
    let loc = location.trim();
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return loc.to_string();
    }
    if let Some(after_scheme) = base_url.strip_prefix("http://") {
        let authority = after_scheme.split('/').next().unwrap_or("");
        if let Some(rest) = loc.strip_prefix("//") {
            return format!("http://{rest}");
        }
        if loc.starts_with('/') {
            return format!("http://{authority}{loc}");
        }
        let path_part = after_scheme.find('/').map(|idx| &after_scheme[idx..]).unwrap_or("/");
        let dir = match path_part.rfind('/') {
            Some(pos) => &path_part[..=pos],
            None => "/",
        };
        return format!("http://{authority}{dir}{loc}");
    }
    loc.to_string()
}

fn parse_http_url_parts(url: &str) -> Option<(String, u16, String)> {
    let after_scheme = url.strip_prefix("http://")?;
    let (authority, path) = match after_scheme.find('/') {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, "/"),
    };
    if authority.is_empty() {
        return None;
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let close = rest.find(']')?;
        let h = &rest[..close];
        let after = &rest[close + 1..];
        let p = after
            .strip_prefix(':')
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(80);
        (format!("[{h}]"), p)
    } else if let Some((h, p_str)) = authority.rsplit_once(':') {
        if let Ok(p) = p_str.parse::<u16>() {
            (h.to_string(), p)
        } else {
            (authority.to_string(), 80)
        }
    } else {
        (authority.to_string(), 80)
    };
    if host.chars().any(|c| c.is_ascii_whitespace() || (c as u32) < 0x20)
        || path.chars().any(|c| c.is_ascii_whitespace() || (c as u32) < 0x20)
    {
        return None;
    }
    Some((host, port, path.to_string()))
}

fn probe_http_redirect(url: &str) -> Option<(u16, Option<String>, Option<String>)> {
    let (host, port, path) = parse_http_url_parts(url)?;
    let host_unbracketed = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = (host_unbracketed, port).to_socket_addrs().ok()?.collect();
    let addr = *addrs.first()?;

    let mut stream = TcpStream::connect_timeout(&addr, REDIRECT_PROBE_TIMEOUT).ok()?;
    let _ = stream.set_read_timeout(Some(REDIRECT_PROBE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(REDIRECT_PROBE_TIMEOUT));

    let req = format!(
        "GET {path} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: WinampMPEG/5.0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).ok()?;
    let _ = stream.flush();

    let mut head_bytes = Vec::with_capacity(2048);
    let mut buf = [0u8; 512];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                head_bytes.extend_from_slice(&buf[..n]);
                if head_bytes.windows(4).any(|w| w == b"\r\n\r\n")
                    || head_bytes.windows(2).any(|w| w == b"\n\n")
                    || head_bytes.len() >= 8192
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    if head_bytes.is_empty() {
        return None;
    }
    let head_text = String::from_utf8_lossy(&head_bytes);
    let header_block = head_text
        .split("\r\n\r\n")
        .next()
        .unwrap_or_else(|| head_text.split("\n\n").next().unwrap_or(head_text.as_ref()));
    let mut lines = header_block.lines();
    let status_line = lines.next()?.trim();
    let status = status_line.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    let mut location = None;
    let mut content_type = None;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let trimmed_name = name.trim();
            if trimmed_name.eq_ignore_ascii_case("location") {
                location = Some(val.trim().to_string());
            } else if trimmed_name.eq_ignore_ascii_case("content-type") {
                content_type = Some(val.trim().to_string());
            }
        }
    }
    Some((status, location, content_type))
}

fn validate_lan_host(host: &str) -> Result<&str, String> {
    let clean = host.trim();
    if clean.is_empty() {
        return Err("Receiver host is empty".to_string());
    }
    if clean
        .chars()
        .any(|c| (c as u32) < 0x20 || c as u32 == 0x7F || c.is_ascii_whitespace() || c == '/' || c == '\\')
    {
        return Err("Invalid character in receiver host".to_string());
    }
    Ok(clean)
}

fn send_soap_action(host: &str, action: &str, body_inner: &str) -> Result<(u16, String), String> {
    let clean_host = validate_lan_host(host)?;
    let target = format!("{clean_host}:{UPNP_PORT}");
    let addrs: Vec<SocketAddr> = target
        .to_socket_addrs()
        .map_err(|e| format!("UPnP address error: {e}"))?
        .collect();
    let addr = addrs
        .first()
        .copied()
        .ok_or_else(|| "No UPnP IP address resolved".to_string())?;

    let envelope = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:{action} xmlns:u=\"{AV_TRANSPORT_SVC}\">{body_inner}</u:{action}></s:Body></s:Envelope>"
    );
    let body_bytes = envelope.as_bytes();
    let header = format!(
        "POST {AV_TRANSPORT_PATH} HTTP/1.1\r\n\
         Host: {clean_host}:{UPNP_PORT}\r\n\
         Content-Type: text/xml; charset=\"utf-8\"\r\n\
         Content-Length: {}\r\n\
         SOAPAction: \"{AV_TRANSPORT_SVC}#{action}\"\r\n\
         Connection: close\r\n\r\n",
        body_bytes.len()
    );

    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| match e.kind() {
        ErrorKind::ConnectionRefused => {
            "UPnP port 8080 refused connection — verify receiver is powered on and on the same LAN."
                .to_string()
        }
        ErrorKind::TimedOut => {
            "UPnP port 8080 timed out — receiver did not respond.".to_string()
        }
        _ => format!("UPnP port 8080 connect: {e}"),
    })?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_nodelay(true);

    stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(body_bytes))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("UPnP write: {e}"))?;

    let mut raw = Vec::with_capacity(2048);
    let mut buf = [0u8; 2048];
    let mut timed_out = false;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > MAX_SOAP_RESPONSE_BYTES {
                    break;
                }
            }
            Err(ref e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                timed_out = true;
                break;
            }
            Err(e) => {
                if raw.is_empty() {
                    return Err(format!("UPnP read: {e}"));
                }
                break;
            }
        }
    }

    if raw.is_empty() {
        return Err(if timed_out {
            "UPnP port 8080 read timed out".to_string()
        } else {
            "Empty UPnP response on port 8080".to_string()
        });
    }

    parse_soap_http_response(&raw)
}

fn parse_soap_http_response(raw: &[u8]) -> Result<(u16, String), String> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = if let Some(idx) = text.find("\r\n\r\n") {
        (&text[..idx], &text[idx + 4..])
    } else if let Some(idx) = text.find("\n\n") {
        (&text[..idx], &text[idx + 2..])
    } else {
        (text.as_ref(), "")
    };
    let status_line = head.lines().next().unwrap_or_default().trim();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or_else(|| format!("Invalid UPnP HTTP status: {status_line:?}"))?;
    Ok((status, body.to_string()))
}

fn extract_soap_error(action: &str, code: u16, body: &str) -> String {
    let err_desc = extract_xml_tag(body, "errorDescription");
    let err_code = extract_xml_tag(body, "errorCode");
    match (err_code, err_desc) {
        (Some(c), Some(d)) => format!("UPnP {action} failed (HTTP {code}, code {c}: {d})"),
        (None, Some(d)) => format!("UPnP {action} failed (HTTP {code}: {d})"),
        (Some(c), None) => format!("UPnP {action} failed (HTTP {code}, code {c})"),
        (None, None) => format!("UPnP {action} failed with HTTP {code}"),
    }
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    let val = xml[start..start + end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

/// Chooses the cleanest `http://` URL from a validated redirect chain for the M-CR510 DLNA parser.
///
/// The M-CR510's BridgeCo SOAP XML parser fails to unescape `&amp;` inside `CurrentURI` /
/// `TrackMetaData` and sends literal `&amp;` in the HTTP GET (causing `HTTP 401` / `Server Error` on
/// tokenized CDN streams such as `rndfnk.com`). Selecting an intermediate un-tokenized hop without
/// `&` lets the receiver follow the final redirect directly with fresh tokens.
pub fn choose_best_hop_url(hops: &[String]) -> String {
    hops.iter()
        .enumerate()
        .max_by_key(|(idx, url)| {
            let lower = url.to_ascii_lowercase();
            let not_playlist =
                !lower.ends_with(".m3u") && !lower.ends_with(".m3u8") && !lower.ends_with(".pls");
            let no_amp = !url.contains('&');
            let no_token_param = !lower.contains("token=") && !lower.contains("sid=");
            (not_playlist, no_amp, no_token_param, *idx)
        })
        .map(|(_, url)| url.clone())
        .unwrap_or_default()
}

/// Snapshot of the M-CR510 DLNA `AVTransport` playback state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpnpTransportInfo {
    pub state: String,
    pub status: String,
}

/// Parses `<CurrentTransportState>` and `<CurrentTransportStatus>` from `GetTransportInfo` SOAP XML.
pub fn parse_transport_info_xml(body: &str) -> UpnpTransportInfo {
    UpnpTransportInfo {
        state: extract_xml_tag(body, "CurrentTransportState").unwrap_or_default(),
        status: extract_xml_tag(body, "CurrentTransportStatus").unwrap_or_default(),
    }
}

/// Queries UPnP `AVTransport:1#GetTransportInfo` on port `8080` to detect asynchronous stream errors.
pub fn get_transport_info(host: &str) -> Result<UpnpTransportInfo, String> {
    let (code, body) = send_soap_action(host, "GetTransportInfo", "<InstanceID>0</InstanceID>")?;
    if code != 200 {
        return Err(extract_soap_error("GetTransportInfo", code, &body));
    }
    Ok(parse_transport_info_xml(&body))
}

/// Pushes an already-resolved plain `http://` URL (direct or local relay) to the M-CR510
/// via UPnP `AVTransport` (`Stop` -> `SetAVTransportURI` -> `Play`).
pub fn push_resolved_radio_stream<F: FnMut(HttpLogKind, String)>(
    host: &str,
    title: &str,
    tags: &str,
    final_url: &str,
    codec: &str,
    mut on_log: F,
) -> Result<String, String> {
    let clean_title = if title.trim().is_empty() {
        "Web Radio"
    } else {
        title.trim()
    };
    let album_tags: String = tags
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(2)
        .collect::<Vec<_>>()
        .join(", ");
    let album = if album_tags.is_empty() {
        "Web Radio".to_string()
    } else {
        album_tags
    };

    let protocol_info = protocol_info_for_codec(codec);
    let didl = build_didl_lite(clean_title, clean_title, &album, final_url, protocol_info);

    // Best-effort Stop first so previous playback state resets cleanly.
    on_log(
        HttpLogKind::Tx,
        "UPnP POST :8080/AVTransport/ctrl (Stop)".to_string(),
    );
    match send_soap_action(host, "Stop", "<InstanceID>0</InstanceID>") {
        Ok((code, _)) => on_log(
            HttpLogKind::Rx,
            format!("UPnP HTTP {code} /AVTransport/ctrl (Stop)"),
        ),
        Err(e) => on_log(HttpLogKind::Sys, format!("UPnP Stop note: {e}")),
    }

    on_log(
        HttpLogKind::Tx,
        format!("UPnP SetAVTransportURI -> {final_url}"),
    );
    let set_body = format!(
        "<InstanceID>0</InstanceID><CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
        xml_escape(final_url),
        xml_escape(&didl),
    );
    match send_soap_action(host, "SetAVTransportURI", &set_body) {
        Ok((200, _)) => {
            on_log(
                HttpLogKind::Rx,
                "UPnP HTTP 200 SetAVTransportURI".to_string(),
            );
        }
        Ok((code, body)) => {
            let msg = extract_soap_error("SetAVTransportURI", code, &body);
            on_log(HttpLogKind::Sys, msg.clone());
            return Err(msg);
        }
        Err(e) => {
            on_log(HttpLogKind::Sys, format!("UPnP SetAVTransportURI failed: {e}"));
            return Err(e);
        }
    }

    on_log(
        HttpLogKind::Tx,
        "UPnP POST :8080/AVTransport/ctrl (Play)".to_string(),
    );
    match send_soap_action(host, "Play", "<InstanceID>0</InstanceID><Speed>1</Speed>") {
        Ok((200, _)) => {
            on_log(
                HttpLogKind::Rx,
                format!("UPnP HTTP 200 Play — {clean_title}"),
            );
            Ok(final_url.to_string())
        }
        Ok((code, body)) => {
            let msg = extract_soap_error("Play", code, &body);
            on_log(HttpLogKind::Sys, msg.clone());
            Err(msg)
        }
        Err(e) => {
            on_log(HttpLogKind::Sys, format!("UPnP Play failed: {e}"));
            Err(e)
        }
    }
}

/// Stops active UPnP `AVTransport` playback on port `8080`.
pub fn stop_playback<F: FnMut(HttpLogKind, String)>(
    host: &str,
    mut on_log: F,
) -> Result<(), String> {
    on_log(
        HttpLogKind::Tx,
        "UPnP POST :8080/AVTransport/ctrl (Stop)".to_string(),
    );
    match send_soap_action(host, "Stop", "<InstanceID>0</InstanceID>") {
        Ok((200, _)) => {
            on_log(
                HttpLogKind::Rx,
                "UPnP HTTP 200 /AVTransport/ctrl (Stop)".to_string(),
            );
            Ok(())
        }
        Ok((code, body)) => {
            let msg = extract_soap_error("Stop", code, &body);
            on_log(HttpLogKind::Sys, msg.clone());
            Err(msg)
        }
        Err(e) => {
            on_log(HttpLogKind::Sys, format!("UPnP Stop failed: {e}"));
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_xml_entities() {
        assert_eq!(
            xml_escape("Rock & 'Roll' <FM> \"101\""),
            "Rock &amp; &apos;Roll&apos; &lt;FM&gt; &quot;101&quot;"
        );
    }

    #[test]
    fn maps_protocol_info_for_mcr510_codecs() {
        assert_eq!(protocol_info_for_codec("MP3"), "http-get:*:audio/mpeg:*");
        assert_eq!(protocol_info_for_codec("aac+"), "http-get:*:audio/mp4:*");
        assert_eq!(protocol_info_for_codec("FLAC"), "http-get:*:audio/flac:*");
        assert_eq!(protocol_info_for_codec("WAV"), "http-get:*:audio/wav:*");
        assert_eq!(protocol_info_for_codec("WMA"), "http-get:*:audio/x-ms-wma:*");
        assert_eq!(protocol_info_for_codec("unknown"), "http-get:*:audio/mpeg:*");
    }

    #[test]
    fn builds_escaped_didl_lite_metadata() {
        let didl = build_didl_lite(
            "Jazz & Blues <Live>",
            "Station 'A'",
            "Jazz, Soul",
            "http://example.com/stream?a=1&b=2",
            protocol_info_for_codec("MP3"),
        );
        assert!(didl.contains("<dc:title>Jazz &amp; Blues &lt;Live&gt;</dc:title>"));
        assert!(didl.contains("<upnp:artist>Station &apos;A&apos;</upnp:artist>"));
        assert!(didl.contains("<res protocolInfo=\"http-get:*:audio/mpeg:*\">http://example.com/stream?a=1&amp;b=2</res>"));
    }

    #[test]
    fn builds_http_downgrade_candidates() {
        assert_eq!(
            http_downgrade_candidate("https://liveradio.swr.de/sw282p3/swr3/play.mp3").as_deref(),
            Some("http://liveradio.swr.de/sw282p3/swr3/play.mp3")
        );
        assert_eq!(
            http_downgrade_candidate("https://radio.example.com:443/live").as_deref(),
            Some("http://radio.example.com/live")
        );
        assert_eq!(
            http_downgrade_candidate("https://icecast.walmradio.com:8443/classic"),
            None
        );
        assert_eq!(
            http_downgrade_candidate("https://[2001:db8::1]:443/stream.mp3").as_deref(),
            Some("http://[2001:db8::1]/stream.mp3")
        );
        assert_eq!(
            http_downgrade_candidate("https://[2001:db8::1]:8443/stream.mp3"),
            None
        );
    }

    #[test]
    fn resolves_non_443_https_to_relay_and_rejects_ftp() {
        assert_eq!(
            resolve_stream_target("https://icecast.walmradio.com:8443/classic").unwrap(),
            StreamResolution::NeedsHttpsRelay {
                https_url: "https://icecast.walmradio.com:8443/classic".to_string(),
                reason: "Station requires HTTPS".to_string(),
            }
        );
        let err = resolve_stream_target("ftp://example.com/stream.mp3")
            .expect_err("non-http scheme must be rejected");
        assert!(err.contains("http://"));
    }

    #[test]
    fn picks_clean_hop_from_multi_hop_redirect_chain() {
        // Radio Eins 3-hop chain: expired d121 (&) -> clean dispatcher -> fresh f121 (&)
        let radio_eins_hops = vec![
            "http://d121.rndfnk.com/ard/rbb/radioeins/live/mp3/128/stream.mp3?cid=1&sid=old&token=old".to_string(),
            "http://dispatcher.rndfnk.com/rbb/radioeins/live/mp3/mid?cid=1".to_string(),
            "http://f121.rndfnk.com/ard/rbb/radioeins/live/mp3/128/stream.mp3?cid=1&sid=new&token=new".to_string(),
        ];
        assert_eq!(choose_best_hop_url(&radio_eins_hops), radio_eins_hops[1]);

        // B5 aktuell 2-hop chain: clean dispatcher -> tokenized f131 (&)
        let b5_hops = vec![
            "http://dispatcher.rndfnk.com/br/br24/live/mp3/mid".to_string(),
            "http://f131.rndfnk.com/ard/br/br24/live/mp3/128/stream.mp3?cid=1&sid=new&token=new".to_string(),
        ];
        assert_eq!(choose_best_hop_url(&b5_hops), b5_hops[0]);

        // Clean 2-hop chain prefers final target
        let clean_hops = vec![
            "http://direct.franceinter.fr/live/franceinter-midfi.mp3".to_string(),
            "http://icecast.radiofrance.fr/franceinter-midfi.mp3".to_string(),
        ];
        assert_eq!(choose_best_hop_url(&clean_hops), clean_hops[1]);

        // All-tokenized chain prefers newest final hop
        let all_tok = vec![
            "http://old.example.com/s?a=1&token=old".to_string(),
            "http://new.example.com/s?a=1&token=new".to_string(),
        ];
        assert_eq!(choose_best_hop_url(&all_tok), all_tok[1]);
    }

    #[test]
    fn parses_upnp_transport_info() {
        let playing_xml = r#"<u:GetTransportInfoResponse><CurrentTransportState>PLAYING</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus></u:GetTransportInfoResponse>"#;
        let p = parse_transport_info_xml(playing_xml);
        assert_eq!(p.state, "PLAYING");
        assert_eq!(p.status, "OK");

        let err_xml = r#"<u:GetTransportInfoResponse><CurrentTransportState>STOPPED</CurrentTransportState><CurrentTransportStatus>ERROR_OCCURRED</CurrentTransportStatus></u:GetTransportInfoResponse>"#;
        let e = parse_transport_info_xml(err_xml);
        assert_eq!(e.state, "STOPPED");
        assert_eq!(e.status, "ERROR_OCCURRED");
    }

    #[test]
    fn detects_unsupported_stream_content_types() {
        assert!(unsupported_stream_content_type("audio/aac").is_some());
        assert!(unsupported_stream_content_type("audio/aacp; charset=utf-8").is_some());
        assert!(unsupported_stream_content_type("audio/ogg").is_some());
        assert!(unsupported_stream_content_type("audio/mpeg").is_none());
        assert!(unsupported_stream_content_type("audio/flac").is_none());
    }

    #[test]
    fn resolves_relative_redirect_targets() {
        assert_eq!(
            resolve_redirect_target("http://radio.example.com:8000/live/stream", "/hd.mp3"),
            "http://radio.example.com:8000/hd.mp3"
        );
        assert_eq!(
            resolve_redirect_target("http://radio.example.com/dir/a.pls", "b.mp3"),
            "http://radio.example.com/dir/b.mp3"
        );
        assert_eq!(
            resolve_redirect_target("http://radio.example.com/stream", "https://cdn.example.com/live"),
            "https://cdn.example.com/live"
        );
    }
}
