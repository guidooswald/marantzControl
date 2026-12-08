//! Zero-dependency HTTP/1.0 XML client for the Marantz M-CR510 embedded GoAhead-Webs server.
//!
//! Why raw `HTTP/1.0` with `Connection: close`?
//! The M-CR510's legacy GoAhead-Webs daemon stalls keep-alive HTTP/1.1 clients on certain endpoints
//! and suppresses rich metadata (`Now Playing`, artist, stream info) over Telnet `NSE` frames while
//! streaming. Polling `/goform/formNetAudio_StatusXml.xml` and `/goform/AppCommand.xml` (`POST`)
//! keeps OSD metadata live, and `/goform/formiPhoneAppFavorite_Call.xml?XX` triggers reliable
//! Favorite preset playback.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::protocol::{NseLine, RepeatMode, ShuffleMode};

const HTTP_PORT: u16 = 80;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(700);
const READ_TIMEOUT: Duration = Duration::from_millis(1200);
const WRITE_TIMEOUT: Duration = Duration::from_millis(1200);

/// Direction tag passed to the optional HTTP request/response log callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpLogKind {
    Tx,
    Rx,
    Sys,
}

/// Parsed 9-line OSD table plus playback transport flags extracted from receiver XML endpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpOsdResult {
    pub lines: [NseLine; 9],
    pub play_status: Option<String>,
    pub repeat: Option<RepeatMode>,
    pub shuffle: Option<ShuffleMode>,
}

impl Default for HttpOsdResult {
    fn default() -> Self {
        Self {
            lines: std::array::from_fn(|_| NseLine::default()),
            play_status: None,
            repeat: None,
            shuffle: None,
        }
    }
}

/// Issues a bounded `HTTP/1.0 GET` to the receiver on port `80` after validating host and path tokens.
pub fn http10_get(host: &str, path: &str) -> Result<(u16, String), String> {
    let clean_host = host.trim();
    validate_http_token(clean_host, false)?;
    validate_http_token(path, true)?;
    let req = format!(
        "GET {path} HTTP/1.0\r\nHost: {clean_host}\r\nConnection: close\r\n\r\n"
    );
    send_http10(clean_host, req.as_bytes())
}

/// Issues a bounded `HTTP/1.0 POST` with a `text/xml` body to port `80`.
pub fn http10_post_xml(host: &str, path: &str, xml_body: &str) -> Result<(u16, String), String> {
    let clean_host = host.trim();
    validate_http_token(clean_host, false)?;
    validate_http_token(path, true)?;
    let body_bytes = xml_body.as_bytes();
    let hdr = format!(
        "POST {path} HTTP/1.0\r\nHost: {clean_host}\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    let mut payload = Vec::with_capacity(hdr.len() + body_bytes.len());
    payload.extend_from_slice(hdr.as_bytes());
    payload.extend_from_slice(body_bytes);
    send_http10(clean_host, &payload)
}

/// Rejects CR/LF, control characters, and whitespace in HTTP host/path arguments to prevent request smuggling.
fn validate_http_token(value: &str, allow_slash: bool) -> Result<(), String> {
    if value.is_empty() {
        return Err("Empty HTTP host or path".to_string());
    }
    if allow_slash && !value.starts_with('/') {
        return Err("HTTP path must start with '/'".to_string());
    }
    for ch in value.chars() {
        let b = ch as u32;
        if b < 0x20 || b == 0x7F || ch.is_ascii_whitespace() {
            return Err("Invalid control or whitespace character in HTTP request".to_string());
        }
        if !allow_slash && (ch == '/' || ch == '\\') {
            return Err("Invalid slash in HTTP host".to_string());
        }
    }
    Ok(())
}

/// Sends an `HTTP/1.0` request over a short-timeout TCP stream, capping responses at `256 KiB`.
fn send_http10(host: &str, request: &[u8]) -> Result<(u16, String), String> {
    let target = format!("{host}:{HTTP_PORT}");
    let addrs: Vec<SocketAddr> = target
        .to_socket_addrs()
        .map_err(|e| format!("HTTP address error: {e}"))?
        .collect();
    let addr = addrs
        .first()
        .copied()
        .ok_or_else(|| "No HTTP IP address resolved".to_string())?;

    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| {
        match e.kind() {
            ErrorKind::ConnectionRefused => "HTTP connect refused on port 80".to_string(),
            ErrorKind::TimedOut => "HTTP connect timed out on port 80".to_string(),
            _ => format!("HTTP connect: {e}"),
        }
    })?;
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let _ = stream.set_nodelay(true);

    stream
        .write_all(request)
        .map_err(|e| format!("HTTP write: {e}"))?;
    let _ = stream.flush();

    let mut raw = Vec::with_capacity(4096);
    let mut buf = [0u8; 2048];
    let mut timed_out = false;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > 262_144 {
                    break;
                }
            }
            Err(ref e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                timed_out = true;
                break;
            }
            Err(e) => {
                if raw.is_empty() {
                    return Err(format!("HTTP read: {e}"));
                }
                break;
            }
        }
    }

    if raw.is_empty() {
        return Err(if timed_out {
            "HTTP read timed out — receiver port 80 web server did not respond".to_string()
        } else {
            "Empty HTTP response — receiver closed port 80 without data".to_string()
        });
    }

    parse_http_response(&raw)
}

fn parse_http_response(raw: &[u8]) -> Result<(u16, String), String> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = if let Some(idx) = text.find("\r\n\r\n") {
        (&text[..idx], &text[idx + 4..])
    } else if let Some(idx) = text.find("\n\n") {
        (&text[..idx], &text[idx + 2..])
    } else {
        (text.as_ref(), "")
    };

    let status_line = head.lines().next().unwrap_or_default().trim();
    if status_line.is_empty() {
        return Err("Empty HTTP response from receiver".to_string());
    }
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("Invalid HTTP response status: {status_line:?}"))?;

    Ok((status, body.to_string()))
}

/// Formats a concise one-line Console summary of an [`HttpOsdResult`] capped at 140 characters.
pub fn format_osd_log_summary(osd: &HttpOsdResult) -> String {
    let joined: String = osd
        .lines
        .iter()
        .map(|l| l.text.trim())
        .filter(|t| !t.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" | ");
    let body = if joined.is_empty() {
        "(empty)".to_string()
    } else {
        joined
    };
    let full = match osd.play_status.as_deref() {
        Some(ps) => format!("[{ps}] {body}"),
        None => body,
    };
    if full.chars().count() > 140 {
        let mut s: String = full.chars().take(139).collect();
        s.push('…');
        s
    } else {
        full
    }
}

/// Fetches the receiver's live OSD state via `formNetAudio_StatusXml.xml`, optionally falling back to `AppCommand.xml`.
#[allow(dead_code)]
pub fn fetch_osd(host: &str) -> Result<HttpOsdResult, String> {
    fetch_osd_with_fallback(host, true)
}

/// Fetches live OSD state via `formNetAudio_StatusXml.xml`.
///
/// Only opens a second port-80 TCP connection (`AppCommand.xml`) when `allow_app_command_fallback` is `true`
/// and the primary endpoint succeeded with an empty body or `404`. Connect/read errors return immediately so a
/// struggling GoAhead-Webs daemon is never double-hit.
#[allow(dead_code)]
pub fn fetch_osd_with_fallback(
    host: &str,
    allow_app_command_fallback: bool,
) -> Result<HttpOsdResult, String> {
    fetch_osd_with_log(host, allow_app_command_fallback, |_, _| {})
}

/// Fetches live OSD state while emitting concise request/response/error log lines via `on_log`.
pub fn fetch_osd_with_log<F: FnMut(HttpLogKind, String)>(
    host: &str,
    allow_app_command_fallback: bool,
    mut on_log: F,
) -> Result<HttpOsdResult, String> {
    on_log(
        HttpLogKind::Tx,
        "HTTP GET /goform/formNetAudio_StatusXml.xml".to_string(),
    );
    match http10_get(host, "/goform/formNetAudio_StatusXml.xml") {
        Ok((200, body)) => {
            let mut parsed = parse_net_audio_status_xml(&body);
            on_log(
                HttpLogKind::Rx,
                format!(
                    "HTTP 200 /goform/formNetAudio_StatusXml.xml — {}",
                    format_osd_log_summary(&parsed)
                ),
            );
            if parsed.lines.iter().any(|l| !l.text.is_empty()) || !allow_app_command_fallback {
                return Ok(parsed);
            }
            if let Ok(app_osd) = fetch_app_command_net_audio_with_log(host, &mut on_log) {
                if app_osd.lines.iter().any(|l| !l.text.is_empty()) {
                    return Ok(app_osd);
                }
                parsed.play_status = app_osd.play_status;
                parsed.repeat = app_osd.repeat;
                parsed.shuffle = app_osd.shuffle;
            }
            Ok(parsed)
        }
        Ok((code, _)) => {
            on_log(
                HttpLogKind::Rx,
                format!("HTTP {code} /goform/formNetAudio_StatusXml.xml"),
            );
            if allow_app_command_fallback || code == 404 {
                fetch_app_command_net_audio_with_log(host, &mut on_log).map_err(|app_err| {
                    format!("HTTP {code} from formNetAudio_StatusXml.xml; {app_err}")
                })
            } else {
                Err(format!("HTTP {code} from formNetAudio_StatusXml.xml"))
            }
        }
        Err(e) => {
            on_log(
                HttpLogKind::Sys,
                format!("HTTP GET /goform/formNetAudio_StatusXml.xml failed: {e}"),
            );
            Err(e)
        }
    }
}

fn fetch_app_command_net_audio_with_log<F: FnMut(HttpLogKind, String)>(
    host: &str,
    on_log: &mut F,
) -> Result<HttpOsdResult, String> {
    // GoAhead-Webs requires CRLF line endings in AppCommand.xml bodies
    let xml = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<tx>\r\n <cmd id=\"1\">GetNetAudioStatus</cmd>\r\n</tx>";
    on_log(
        HttpLogKind::Tx,
        "HTTP POST /goform/AppCommand.xml (GetNetAudioStatus)".to_string(),
    );
    match http10_post_xml(host, "/goform/AppCommand.xml", xml) {
        Ok((200, body)) => {
            let parsed = parse_app_command_net_audio_xml(&body);
            on_log(
                HttpLogKind::Rx,
                format!(
                    "HTTP 200 /goform/AppCommand.xml — {}",
                    format_osd_log_summary(&parsed)
                ),
            );
            Ok(parsed)
        }
        Ok((code, _)) => {
            on_log(HttpLogKind::Rx, format!("HTTP {code} /goform/AppCommand.xml"));
            Err(format!("HTTP {code} from AppCommand.xml"))
        }
        Err(e) => {
            on_log(
                HttpLogKind::Sys,
                format!("HTTP POST /goform/AppCommand.xml failed: {e}"),
            );
            Err(e)
        }
    }
}

/// Recalls Favorite preset slot `1..=50` over HTTP (`formiPhoneAppFavorite_Call.xml`), which wakes Internet Radio reliably.
pub fn recall_favorite(host: &str, slot: u8) -> Result<String, String> {
    let clamped = slot.clamp(1, 50);
    let path = format!("/goform/formiPhoneAppFavorite_Call.xml?{clamped:02}");
    let (code, _body) = http10_get(host, &path)?;
    if code != 200 {
        return Err(format!("HTTP {code} for {path}"));
    }
    Ok(format!("HTTP {code} {path}"))
}

/// Parses `<item><chFlag>...<szLine>...</item>` returned by `/goform/formNetAudio_StatusXml.xml`.
pub fn parse_net_audio_status_xml(xml: &str) -> HttpOsdResult {
    let mut out = HttpOsdResult::default();
    let flags = extract_block(xml, "<chFlag>", "</chFlag>")
        .map(extract_value_tags)
        .unwrap_or_default();
    let sz_lines = extract_block(xml, "<szLine>", "</szLine>")
        .map(extract_value_tags)
        .unwrap_or_default();

    for (idx, line) in out.lines.iter_mut().enumerate() {
        let text = sz_lines
            .get(idx)
            .map(|s| decode_receiver_text(s).trim().to_string())
            .unwrap_or_default();
        let flag = flags
            .get(idx)
            .and_then(|f| f.trim().parse::<u32>().ok())
            .unwrap_or(0);
        *line = NseLine {
            text,
            is_cursor: (flag & 0x08) != 0,
            is_directory: (flag & 0x05) != 0,
            is_playable: (flag & 0x02) != 0,
            has_picture: (flag & 0x80) != 0,
        };
    }

    out
}

/// Parses `/goform/AppCommand.xml` (`GetNetAudioStatus`) responses covering both browse lists and playing screens.
pub fn parse_app_command_net_audio_xml(xml: &str) -> HttpOsdResult {
    let mut out = HttpOsdResult::default();
    let cmd_type = extract_simple_tag(xml, "type")
        .map(|s| decode_receiver_text(&s).trim().to_ascii_lowercase())
        .unwrap_or_default();

    if let Some(title) = extract_text_by_id(xml, "title") {
        out.lines[0].text = title;
    }

    for line_idx in 0..=6 {
        let id = format!("line{line_idx}");
        if let Some((text, flag)) = extract_text_with_flag(xml, &id) {
            let f = flag.as_deref().unwrap_or("");
            out.lines[line_idx + 1] = NseLine {
                text,
                is_cursor: f.contains('s') || f.contains('c'),
                is_directory: f.contains('d'),
                is_playable: f.contains('p') || f.contains('q'),
                has_picture: false,
            };
        }
    }

    if out.lines[1..=7].iter().all(|l| l.text.is_empty()) {
        if let Some(track) = extract_text_by_id(xml, "track")
            && !track.is_empty()
        {
            out.lines[1] = NseLine {
                text: track,
                is_cursor: true,
                is_playable: true,
                ..Default::default()
            };
        }
        if let Some(artist) = extract_text_by_id(xml, "artist")
            && !artist.is_empty()
        {
            out.lines[2].text = artist;
        }
        if let Some(album) = extract_text_by_id(xml, "album")
            && !album.is_empty()
        {
            out.lines[3].text = album;
        }
        if let Some(bitrate) = extract_text_by_id(xml, "bitrate")
            && !bitrate.is_empty()
        {
            out.lines[4].text = bitrate;
        }
    }

    if out.lines[8].text.is_empty() && cmd_type == "browse" {
        let pos = extract_simple_tag(xml, "listposition").unwrap_or_default();
        let max = extract_simple_tag(xml, "listmax").unwrap_or_default();
        let pos_t = pos.trim();
        let max_t = max.trim();
        if !pos_t.is_empty() && !max_t.is_empty() && max_t != "0" {
            out.lines[8].text = format!("[ {pos_t}/{max_t} ]");
        }
    }

    out.play_status = extract_simple_tag(xml, "playstatus")
        .map(|s| decode_receiver_text(&s).trim().to_string())
        .filter(|s| !s.is_empty());

    out.repeat = extract_simple_tag(xml, "repeat").and_then(|s| match s.trim().to_ascii_uppercase().as_str() {
        "ONE" | "1" => Some(RepeatMode::One),
        "ALL" => Some(RepeatMode::All),
        "OFF" => Some(RepeatMode::Off),
        _ => None,
    });

    out.shuffle = extract_simple_tag(xml, "shuffle").and_then(|s| match s.trim().to_ascii_uppercase().as_str() {
        "ON" | "ALL" => Some(ShuffleMode::On),
        "OFF" => Some(ShuffleMode::Off),
        _ => None,
    });

    out
}

fn extract_block<'a>(xml: &'a str, open_tag: &str, close_tag: &str) -> Option<&'a str> {
    let start = xml.find(open_tag)? + open_tag.len();
    let end_rel = xml[start..].find(close_tag)?;
    Some(&xml[start..start + end_rel])
}

fn extract_value_tags(block: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = block;
    while let Some(open_start) = rest.find("<value>") {
        let after_open = &rest[open_start + "<value>".len()..];
        let Some(close_rel) = after_open.find("</value>") else {
            break;
        };
        values.push(after_open[..close_rel].to_string());
        rest = &after_open[close_rel + "</value>".len()..];
    }
    values
}

fn extract_simple_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end_rel = xml[start..].find(&close)?;
    Some(xml[start..start + end_rel].to_string())
}

fn extract_text_by_id(xml: &str, id: &str) -> Option<String> {
    extract_text_with_flag(xml, id).map(|(txt, _)| txt)
}

fn extract_text_with_flag(xml: &str, id: &str) -> Option<(String, Option<String>)> {
    let needle_dq = format!("id=\"{id}\"");
    let needle_sq = format!("id='{id}'");
    let mut rest = xml;
    while let Some(pos) = rest.find("<text ") {
        let after = &rest[pos..];
        let Some(gt_pos) = after.find('>') else {
            break;
        };
        let open_tag = &after[..gt_pos];
        if open_tag.contains(&needle_dq) || open_tag.contains(&needle_sq) {
            let content_start = &after[gt_pos + 1..];
            let close_pos = content_start.find("</text>")?;
            let raw_text = &content_start[..close_pos];
            let flag = extract_attr(open_tag, "flag");
            return Some((decode_receiver_text(raw_text).trim().to_string(), flag));
        }
        rest = &after[gt_pos + 1..];
    }
    None
}

fn extract_attr(tag_head: &str, attr: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let pat = format!("{attr}={quote}");
        if let Some(start) = tag_head.find(&pat) {
            let after = &tag_head[start + pat.len()..];
            if let Some(end) = after.find(quote) {
                return Some(after[..end].to_string());
            }
        }
    }
    None
}

/// Normalizes receiver metadata by unescaping multi-pass XML/HTML entities and repairing UTF-8-as-Windows-1252 mojibake.
pub fn decode_receiver_text(input: &str) -> String {
    let unescaped = unescape_xml(input);
    repair_utf8_mojibake(&unescaped)
}

/// Repairs UTF-8 byte sequences that a station or firmware decoded as Latin-1 / Windows-1252 (e.g. `CÃ©lina` -> `Célina`).
fn repair_utf8_mojibake(input: &str) -> String {
    if input.is_ascii() {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut seg = String::new();
    for ch in input.chars() {
        if char_to_cp1252_byte(ch).is_some() {
            seg.push(ch);
        } else {
            flush_mojibake_segment(&mut seg, &mut out);
            out.push(ch);
        }
    }
    flush_mojibake_segment(&mut seg, &mut out);
    out
}

fn flush_mojibake_segment(seg: &mut String, out: &mut String) {
    if seg.is_empty() {
        return;
    }
    if !seg.is_ascii() {
        let mut bytes = Vec::with_capacity(seg.len());
        let mut all_mapped = true;
        for ch in seg.chars() {
            if let Some(b) = char_to_cp1252_byte(ch) {
                bytes.push(b);
            } else {
                all_mapped = false;
                break;
            }
        }
        if all_mapped
            && let Ok(decoded) = std::str::from_utf8(&bytes)
            && decoded.chars().count() < seg.chars().count()
        {
            out.push_str(decoded);
            seg.clear();
            return;
        }
    }
    out.push_str(seg);
    seg.clear();
}

fn char_to_cp1252_byte(ch: char) -> Option<u8> {
    let code = ch as u32;
    if code <= 0xFF {
        return Some(code as u8);
    }
    match ch {
        '€' => Some(0x80),
        '‚' => Some(0x82),
        'ƒ' => Some(0x83),
        '„' => Some(0x84),
        '…' => Some(0x85),
        '†' => Some(0x86),
        '‡' => Some(0x87),
        'ˆ' => Some(0x88),
        '‰' => Some(0x89),
        'Š' => Some(0x8A),
        '‹' => Some(0x8B),
        'Œ' => Some(0x8C),
        'Ž' => Some(0x8E),
        '‘' => Some(0x91),
        '’' => Some(0x92),
        '“' => Some(0x93),
        '”' => Some(0x94),
        '•' => Some(0x95),
        '–' => Some(0x96),
        '—' => Some(0x97),
        '˜' => Some(0x98),
        '™' => Some(0x99),
        'š' => Some(0x9A),
        '›' => Some(0x9B),
        'œ' => Some(0x9C),
        'ž' => Some(0x9E),
        'Ÿ' => Some(0x9F),
        _ => None,
    }
}

/// Iteratively unescapes XML and HTML entities (up to 3 passes for GoAhead double-escaped `&amp;apos;`).
pub fn unescape_xml(input: &str) -> String {
    let mut current = input.to_string();
    for _ in 0..3 {
        if !current.contains('&') {
            break;
        }
        let next = unescape_xml_once(&current);
        if next == current {
            break;
        }
        current = next;
    }
    current
}

fn unescape_xml_once(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        if let Some(semi) = after_amp.find(';')
            && semi <= 10
        {
            let entity = &after_amp[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "ndash" => Some('–'),
                "mdash" => Some('—'),
                "lsquo" => Some('‘'),
                "rsquo" => Some('’'),
                "ldquo" => Some('“'),
                "rdquo" => Some('”'),
                "hellip" => Some('…'),
                "copy" => Some('©'),
                "reg" => Some('®'),
                "deg" => Some('°'),
                "euro" => Some('€'),
                "auml" => Some('ä'),
                "Auml" => Some('Ä'),
                "ouml" => Some('ö'),
                "Ouml" => Some('Ö'),
                "uuml" => Some('ü'),
                "Uuml" => Some('Ü'),
                "szlig" => Some('ß'),
                "aacute" => Some('á'),
                "Aacute" => Some('Á'),
                "agrave" => Some('à'),
                "Agrave" => Some('À'),
                "acirc" => Some('â'),
                "Acirc" => Some('Â'),
                "eacute" => Some('é'),
                "Eacute" => Some('É'),
                "egrave" => Some('è'),
                "Egrave" => Some('È'),
                "ecirc" => Some('ê'),
                "Ecirc" => Some('Ê'),
                "iacute" => Some('í'),
                "Iacute" => Some('Í'),
                "igrave" => Some('ì'),
                "Igrave" => Some('Ì'),
                "icirc" => Some('î'),
                "Icirc" => Some('Î'),
                "oacute" => Some('ó'),
                "Oacute" => Some('Ó'),
                "ograve" => Some('ò'),
                "Ograve" => Some('Ò'),
                "ocirc" => Some('ô'),
                "Ocirc" => Some('Ô'),
                "uacute" => Some('ú'),
                "Uacute" => Some('Ú'),
                "ugrave" => Some('ù'),
                "Ugrave" => Some('Ù'),
                "ucirc" => Some('û'),
                "Ucirc" => Some('Û'),
                "ccedil" => Some('ç'),
                "Ccedil" => Some('Ç'),
                "ntilde" => Some('ñ'),
                "Ntilde" => Some('Ñ'),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_net_audio_status_browse_and_play_modes() {
        let browse_xml = r#"<?xml version="1.0" encoding="utf-8" ?>
<item>
<chFlag>
<value>0</value>
<value>12</value>
<value>0</value>
<value>0</value>
<value>0</value>
<value>0</value>
<value>0</value>
<value>0</value>
<value>0</value>
<value>0</value>
</chFlag>
<szLine>
<value>Radio Native</value>
<value>Search by Keyword</value>
<value></value>
<value></value>
<value></value>
<value></value>
<value></value>
<value></value>
<value>   [    1/1  ]</value>
<value></value>
</szLine>
</item>"#;

        let parsed = parse_net_audio_status_xml(browse_xml);
        assert_eq!(parsed.lines[0].text, "Radio Native");
        assert_eq!(parsed.lines[1].text, "Search by Keyword");
        assert!(parsed.lines[1].is_cursor);
        assert!(parsed.lines[1].is_directory);
        assert!(!parsed.lines[1].is_playable);
        assert_eq!(parsed.lines[8].text, "[    1/1  ]");

        let play_xml = r#"<?xml version="1.0" encoding="utf-8" ?>
<item>
<chFlag>
<value>0</value>
<value>10</value>
<value>0</value>
<value>0</value>
<value>0</value>
<value>0</value>
<value>0</value>
<value>0</value>
<value>0</value>
</chFlag>
        <szLine>
<value>Now Playing</value>
<value>Radio Paradise &amp; Friends</value>
<value>Artist - Knockin&amp;apos; on Heaven&amp;apos;s Door</value>
<value>MP3 320kbps</value>
<value></value>
<value>02:14</value>
<value></value>
<value></value>
<value></value>
</szLine>
</item>"#;

        let play = parse_net_audio_status_xml(play_xml);
        assert_eq!(play.lines[0].text, "Now Playing");
        assert_eq!(play.lines[1].text, "Radio Paradise & Friends");
        assert!(play.lines[1].is_cursor);
        assert!(play.lines[1].is_playable);
        assert_eq!(play.lines[2].text, "Artist - Knockin' on Heaven's Door");
        assert_eq!(play.lines[5].text, "02:14");
    }

    #[test]
    fn parses_app_command_net_audio_browse_and_play_modes() {
        let browse_xml = r#"<?xml version="1.0" encoding="utf-8" ?>
<rx>
<cmd>
<type>browse</type>
<text id="scridValue">102.1</text>
<text id="scrid">Internet Radio.1</text>
<text id="sourceicon">26</text>
<text id="title">Radio Native</text>
<text id="line0" flag="dsq">Search by Keyword</text>
<text id="line1"></text>
<text id="line2"></text>
<text id="line3"></text>
<text id="line4"></text>
<text id="line5"></text>
<text id="line6"></text>
<playstatus>Stop</playstatus>
<playcontents></playcontents>
<listmax>1</listmax>
<listposition>1</listposition>
<repeat>OFF</repeat>
<shuffle>OFF</shuffle>
</cmd>
</rx>"#;

        let browse = parse_app_command_net_audio_xml(browse_xml);
        assert_eq!(browse.lines[0].text, "Radio Native");
        assert_eq!(browse.lines[1].text, "Search by Keyword");
        assert!(browse.lines[1].is_cursor);
        assert!(browse.lines[1].is_directory);
        assert!(browse.lines[1].is_playable);
        assert_eq!(browse.lines[8].text, "[ 1/1 ]");
        assert_eq!(browse.play_status.as_deref(), Some("Stop"));
        assert_eq!(browse.repeat, Some(RepeatMode::Off));
        assert_eq!(browse.shuffle, Some(ShuffleMode::Off));

        let play_xml = r#"<?xml version="1.0" encoding="utf-8" ?>
<rx>
<cmd>
<type>play</type>
<text id="title">Now Playing</text>
<text id="line0" flag="sp">Jazz FM &apos;Live&apos;</text>
<text id="line1">Bill Evans Trio</text>
<text id="line2">03:42</text>
<playstatus>Play</playstatus>
<repeat>ALL</repeat>
<shuffle>ON</shuffle>
</cmd>
</rx>"#;

        let play = parse_app_command_net_audio_xml(play_xml);
        assert_eq!(play.lines[0].text, "Now Playing");
        assert_eq!(play.lines[1].text, "Jazz FM 'Live'");
        assert!(play.lines[1].is_cursor);
        assert!(play.lines[1].is_playable);
        assert_eq!(play.lines[2].text, "Bill Evans Trio");
        assert_eq!(play.lines[3].text, "03:42");
        assert_eq!(play.lines[8].text, "");
        assert_eq!(play.play_status.as_deref(), Some("Play"));
        assert_eq!(play.repeat, Some(RepeatMode::All));
        assert_eq!(play.shuffle, Some(ShuffleMode::On));
    }

    #[test]
    fn unescapes_xml_entities() {
        assert_eq!(
            unescape_xml("Rock &amp; Roll &lt;FM&gt; &quot;1&quot; &apos;A&apos; &#65;&#x21;"),
            "Rock & Roll <FM> \"1\" 'A' A!"
        );
        assert_eq!(
            unescape_xml("Artist - Knockin&amp;apos; on Heaven&amp;apos;s Door"),
            "Artist - Knockin' on Heaven's Door"
        );
        assert_eq!(
            unescape_xml("A &amp;amp; B &amp;quot;Live&amp;quot; &amp;#39;X&amp;#39;"),
            "A & B \"Live\" 'X'"
        );
        assert_eq!(
            unescape_xml("Gr&uuml;&szlig;e &auml;&ouml;&uuml; Caf&eacute;&nbsp;It&rsquo;s 20&deg; &euro;10 &copy;"),
            "Grüße äöü Café It’s 20° €10 ©"
        );
    }

    #[test]
    fn repairs_utf8_mojibake_and_rejects_http_crlf_injection() {
        assert_eq!(
            decode_receiver_text("C\u{00C3}\u{00A9}lina Ramsauer - Le grand 8"),
            "Célina Ramsauer - Le grand 8"
        );
        assert_eq!(
            decode_receiver_text("Gr\u{00C3}\u{00BC}\u{00C3}\u{009F}e &amp;apos;Live&amp;apos;"),
            "Grüße 'Live'"
        );
        assert_eq!(
            decode_receiver_text("It\u{00E2}\u{20AC}\u{2122}s Live"),
            "It’s Live"
        );
        assert_eq!(
            decode_receiver_text("Grüße äöü Café It’s €10"),
            "Grüße äöü Café It’s €10"
        );

        assert!(http10_get("192.0.2.1\r\nX-Injected: 1", "/test").is_err());
        assert!(http10_get("192.0.2.1", "/test\r\nEvil: 1").is_err());
        assert!(http10_get("192.0.2.1", "no-leading-slash").is_err());
    }

    #[test]
    fn formats_osd_log_summary_cleanly() {
        let empty = HttpOsdResult::default();
        assert_eq!(format_osd_log_summary(&empty), "(empty)");

        let mut osd = HttpOsdResult::default();
        osd.lines[0].text = "Now Playing".to_string();
        osd.lines[1].text = "Radio Paradise".to_string();
        osd.lines[2].text = "Bill Evans".to_string();
        osd.lines[3].text = "Ignored Fourth Line".to_string();
        osd.play_status = Some("Play".to_string());
        assert_eq!(
            format_osd_log_summary(&osd),
            "[Play] Now Playing | Radio Paradise | Bill Evans"
        );

        let mut long_osd = HttpOsdResult::default();
        long_osd.lines[0].text = "ÄÖÜé".repeat(45);
        let summary = format_osd_log_summary(&long_osd);
        assert_eq!(summary.chars().count(), 140);
        assert!(summary.ends_with('…'));
    }

    #[test]
    fn empty_http_response_produces_friendly_error() {
        let err = parse_http_response(b"").unwrap_err();
        assert_eq!(err, "Empty HTTP response from receiver");
    }

    #[test]
    fn parses_app_command_media_server_play_xml() {
        let media_xml = r#"<?xml version="1.0" encoding="utf-8" ?>
<rx>
<cmd>
<type>play</type>
<text id="scrid">MediaServer</text>
<text id="title">Now Playing</text>
<text id="track">Paul Brown - Better Late Than Never</text>
<text id="artist">101 SMOOTH JAZZ</text>
<text id="album"></text>
<text id="bitrate">128 kbps</text>
<playstatus>Play</playstatus>
<repeat>OFF</repeat>
<shuffle>OFF</shuffle>
</cmd>
</rx>"#;
        let parsed = parse_app_command_net_audio_xml(media_xml);
        assert_eq!(parsed.lines[0].text, "Now Playing");
        assert_eq!(parsed.lines[1].text, "Paul Brown - Better Late Than Never");
        assert!(parsed.lines[1].is_cursor);
        assert_eq!(parsed.lines[2].text, "101 SMOOTH JAZZ");
        assert_eq!(parsed.lines[4].text, "128 kbps");
        assert_eq!(parsed.play_status.as_deref(), Some("Play"));
    }
}
