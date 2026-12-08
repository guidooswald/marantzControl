//! Local LAN `HTTPS -> HTTP` audio stream relay using Windows `winhttp.dll`.
//!
//! The 2013 Marantz M-CR510 hardware cannot negotiate modern TLS 1.2/1.3 cipher suites, so
//! stations that require `https://` cannot be fetched by the receiver directly. When automatic
//! plain `http://` downgrade is unavailable, [`HttpsRelaySession`] binds an ephemeral HTTP server
//! strictly on the PC's LAN interface facing the M-CR510 and bridges the remote HTTPS audio feed
//! byte-for-byte over WinHTTP while playback is active.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::http_api::HttpLogKind;

const CLIENT_READ_TIMEOUT: Duration = Duration::from_secs(3);
const CLIENT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CLIENT_HEADER_BYTES: usize = 8192;
const STREAM_CHUNK_BYTES: usize = 8192;

static RELAY_SEQ: AtomicU64 = AtomicU64::new(1);

/// Parsed components of an `http://` or `https://` stream URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHttpUrl {
    pub is_https: bool,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

/// Parses an `http://` or `https://` URL into host, port, TLS flag, and path+query.
pub fn parse_http_url(url: &str) -> Result<ParsedHttpUrl, String> {
    let trimmed = url.trim();
    let (is_https, after_scheme) = if let Some(rest) = trimmed.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err("Relay supports only http:// and https:// URLs".to_string());
    };

    if trimmed
        .chars()
        .any(|c| c.is_ascii_whitespace() || (c as u32) < 0x20 || c as u32 == 0x7F)
    {
        return Err("Invalid whitespace or control character in URL".to_string());
    }

    let (authority, path_and_query) = match after_scheme.find('/') {
        Some(idx) => (&after_scheme[..idx], after_scheme[idx..].to_string()),
        None => (after_scheme, "/".to_string()),
    };
    if authority.is_empty() {
        return Err("Stream URL is missing host".to_string());
    }

    let default_port = if is_https { 443 } else { 80 };
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let close = rest
            .find(']')
            .ok_or_else(|| "Unclosed IPv6 host bracket in URL".to_string())?;
        let h = &rest[..close];
        if h.is_empty() {
            return Err("Empty IPv6 host in URL".to_string());
        }
        let after = &rest[close + 1..];
        let p = if after.is_empty() {
            default_port
        } else if let Some(port_str) = after.strip_prefix(':') {
            port_str
                .parse::<u16>()
                .map_err(|_| "Invalid port in stream URL".to_string())?
        } else {
            return Err("Invalid IPv6 authority in stream URL".to_string());
        };
        (h.to_string(), p)
    } else if let Some((h, port_str)) = authority.rsplit_once(':') {
        if let Ok(p) = port_str.parse::<u16>() {
            if h.is_empty() {
                return Err("Empty host in stream URL".to_string());
            }
            (h.to_string(), p)
        } else {
            (authority.to_string(), default_port)
        }
    } else {
        (authority.to_string(), default_port)
    };

    Ok(ParsedHttpUrl {
        is_https,
        host,
        port,
        path_and_query,
    })
}

/// Maps an upstream HTTP `Content-Type` header (or directory fallback codec) to an M-CR510 codec
/// label and relay URL extension.
pub fn codec_and_ext_for_content_type(
    ct: &str,
    fallback_codec: &str,
) -> (&'static str, &'static str) {
    let media_type = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match media_type.as_str() {
        "audio/flac" | "audio/x-flac" => ("FLAC", "flac"),
        "audio/wav" | "audio/x-wav" | "audio/wave" => ("WAV", "wav"),
        "audio/x-ms-wma" => ("WMA", "wma"),
        "audio/mpeg" | "audio/mp3" => ("MP3", "mp3"),
        _ => match fallback_codec.trim().to_ascii_uppercase().as_str() {
            "FLAC" => ("FLAC", "flac"),
            "WAV" => ("WAV", "wav"),
            "WMA" => ("WMA", "wma"),
            _ => ("MP3", "mp3"),
        },
    }
}

fn dlna_mime_for_stream(upstream_ct: &str, effective_codec: &str) -> String {
    let base = upstream_ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if matches!(
        base.as_str(),
        "audio/mpeg" | "audio/mp3" | "audio/flac" | "audio/x-flac" | "audio/wav" | "audio/x-wav" | "audio/x-ms-wma"
    ) {
        if base == "audio/mp3" {
            "audio/mpeg".to_string()
        } else {
            base
        }
    } else {
        match effective_codec {
            "FLAC" => "audio/flac".to_string(),
            "WAV" => "audio/wav".to_string(),
            "WMA" => "audio/x-ms-wma".to_string(),
            _ => "audio/mpeg".to_string(),
        }
    }
}

trait UpstreamReader: Send {
    fn content_type(&self) -> &str;
    fn icy_metaint(&self) -> Option<&str>;
    fn icy_name(&self) -> Option<&str>;
    fn icy_br(&self) -> Option<&str>;
    fn read_chunk(&mut self, buf: &mut [u8]) -> Result<usize, String>;
}

#[cfg(target_os = "windows")]
mod winhttp_stream {
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    use super::{UpstreamReader, parse_http_url};

    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
    const WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS: u32 = 2;
    const WINHTTP_QUERY_CONTENT_TYPE: u32 = 1;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_QUERY_CUSTOM: u32 = 65_535;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> *mut c_void;
        fn WinHttpSetTimeouts(
            h_internet: *mut c_void,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;
        fn WinHttpSetOption(
            h_internet: *mut c_void,
            dw_option: u32,
            lp_buffer: *mut c_void,
            dw_buffer_length: u32,
        ) -> i32;
        fn WinHttpConnect(
            h_session: *mut c_void,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> *mut c_void;
        fn WinHttpOpenRequest(
            h_connect: *mut c_void,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> *mut c_void;
        fn WinHttpSendRequest(
            h_request: *mut c_void,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *mut c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(h_request: *mut c_void, lp_reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            h_request: *mut c_void,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            h_request: *mut c_void,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: *mut c_void) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLastError() -> u32;
    }

    struct WinHttpHandle(*mut c_void);
    // SAFETY: WinHTTP HINTERNET handles are thread-safe to transfer to the streaming relay task thread.
    unsafe impl Send for WinHttpHandle {}

    impl Drop for WinHttpHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was created by a WinHTTP open call and has not been closed yet.
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn last_win_err(step: &str) -> String {
        // SAFETY: `GetLastError` reads thread-local Win32 error state with no pointer arguments.
        let code = unsafe { GetLastError() };
        format!("{step} failed (WinHTTP error {code})")
    }

    /// Queries an optional UTF-16 response header from an open WinHTTP request handle.
    unsafe fn query_header_string(req: *mut c_void, level: u32, custom_name: Option<&str>) -> Option<String> {
        let name_wide = custom_name.map(to_wide);
        let name_ptr = name_wide.as_ref().map_or(ptr::null(), |v| v.as_ptr());
        let mut buf = vec![0u16; 256];
        let mut byte_len = (buf.len() * std::mem::size_of::<u16>()) as u32;

        // SAFETY: `buf` is zero-initialized UTF-16 storage whose byte length is passed in `byte_len`.
        let mut ok = unsafe {
            WinHttpQueryHeaders(
                req,
                level,
                name_ptr,
                buf.as_mut_ptr().cast::<c_void>(),
                &raw mut byte_len,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            // SAFETY: `GetLastError` reads thread-local error code after failed `WinHttpQueryHeaders`.
            let err = unsafe { GetLastError() };
            if err == ERROR_INSUFFICIENT_BUFFER && byte_len > 0 && byte_len <= 16_384 {
                buf.resize((byte_len as usize).div_ceil(2) + 1, 0);
                let mut retry_len = (buf.len() * std::mem::size_of::<u16>()) as u32;
                // SAFETY: `buf` was resized to match the kernel-reported `byte_len`.
                ok = unsafe {
                    WinHttpQueryHeaders(
                        req,
                        level,
                        name_ptr,
                        buf.as_mut_ptr().cast::<c_void>(),
                        &raw mut retry_len,
                        ptr::null_mut(),
                    )
                };
                byte_len = retry_len;
            }
        }
        if ok == 0 {
            return None;
        }
        let u16_len = ((byte_len as usize) / std::mem::size_of::<u16>()).min(buf.len());
        let text = String::from_utf16_lossy(&buf[..u16_len])
            .trim_end_matches('\0')
            .trim()
            .to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    pub struct UpstreamStream {
        // Keep field drop order: `req` must drop before `conn`, which must drop before `session`.
        req: WinHttpHandle,
        _conn: WinHttpHandle,
        _session: WinHttpHandle,
        content_type: String,
        icy_metaint: Option<String>,
        icy_name: Option<String>,
        icy_br: Option<String>,
    }

    impl UpstreamStream {
        pub fn open(url: &str, request_icy_meta: bool) -> Result<Self, String> {
            let parsed = parse_http_url(url)?;
            let agent = to_wide("WinampMPEG/5.0");
            let host_w = to_wide(&parsed.host);
            let verb_w = to_wide("GET");
            let path_w = to_wide(&parsed.path_and_query);
            let req_headers = if request_icy_meta {
                "Accept: */*\r\nIcy-MetaData: 1\r\n"
            } else {
                "Accept: */*\r\n"
            };
            let headers_w = to_wide(req_headers);

            // SAFETY: All pointers passed to WinHTTP point to live null-terminated UTF-16 vectors
            // or stack scalars valid across each call, and handles are owned by `WinHttpHandle`.
            unsafe {
                let mut session_raw = WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    ptr::null(),
                    ptr::null(),
                    0,
                );
                if session_raw.is_null() {
                    session_raw = WinHttpOpen(
                        agent.as_ptr(),
                        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                        ptr::null(),
                        ptr::null(),
                        0,
                    );
                }
                if session_raw.is_null() {
                    return Err(last_win_err("WinHttpOpen"));
                }
                let session = WinHttpHandle(session_raw);
                let _ = WinHttpSetTimeouts(session.0, 5000, 6000, 5000, 12000);

                let conn_raw = WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0);
                if conn_raw.is_null() {
                    return Err(last_win_err("WinHttpConnect"));
                }
                let conn = WinHttpHandle(conn_raw);

                let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
                let req_raw = WinHttpOpenRequest(
                    conn.0,
                    verb_w.as_ptr(),
                    path_w.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    flags,
                );
                if req_raw.is_null() {
                    return Err(last_win_err("WinHttpOpenRequest"));
                }
                let req = WinHttpHandle(req_raw);

                // Allow HTTPS -> HTTP and HTTP -> HTTPS redirects transparently inside WinHTTP.
                let mut redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
                let _ = WinHttpSetOption(
                    req.0,
                    WINHTTP_OPTION_REDIRECT_POLICY,
                    (&raw mut redirect_policy).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                );

                let header_len = (headers_w.len().saturating_sub(1)) as u32;
                if WinHttpSendRequest(
                    req.0,
                    headers_w.as_ptr(),
                    header_len,
                    ptr::null_mut(),
                    0,
                    0,
                    0,
                ) == 0
                {
                    return Err(last_win_err("WinHttpSendRequest"));
                }
                if WinHttpReceiveResponse(req.0, ptr::null_mut()) == 0 {
                    return Err(last_win_err("WinHttpReceiveResponse"));
                }

                let mut status: u32 = 0;
                let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
                if WinHttpQueryHeaders(
                    req.0,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    ptr::null(),
                    (&raw mut status).cast::<c_void>(),
                    &raw mut status_len,
                    ptr::null_mut(),
                ) != 0
                    && status != 200
                {
                    return Err(format!("Upstream radio server returned HTTP {status}"));
                }

                let content_type =
                    query_header_string(req.0, WINHTTP_QUERY_CONTENT_TYPE, None).unwrap_or_default();
                if let Some(label) = crate::upnp::unsupported_stream_content_type(&content_type) {
                    return Err(format!(
                        "This stream serves {label}, which the M-CR510 DLNA renderer cannot play (File Format Error). Try an MP3 or FLAC quality or another station."
                    ));
                }

                let icy_metaint = query_header_string(req.0, WINHTTP_QUERY_CUSTOM, Some("icy-metaint"));
                let icy_name = query_header_string(req.0, WINHTTP_QUERY_CUSTOM, Some("icy-name"));
                let icy_br = query_header_string(req.0, WINHTTP_QUERY_CUSTOM, Some("icy-br"));

                Ok(Self {
                    req,
                    _conn: conn,
                    _session: session,
                    content_type,
                    icy_metaint,
                    icy_name,
                    icy_br,
                })
            }
        }
    }

    impl UpstreamReader for UpstreamStream {
        fn content_type(&self) -> &str {
            &self.content_type
        }

        fn icy_metaint(&self) -> Option<&str> {
            self.icy_metaint.as_deref()
        }

        fn icy_name(&self) -> Option<&str> {
            self.icy_name.as_deref()
        }

        fn icy_br(&self) -> Option<&str> {
            self.icy_br.as_deref()
        }

        fn read_chunk(&mut self, buf: &mut [u8]) -> Result<usize, String> {
            let mut read_bytes: u32 = 0;
            // SAFETY: `self.req.0` is an open WinHTTP response handle and `buf` provides `buf.len()` writable bytes.
            let ok = unsafe {
                WinHttpReadData(
                    self.req.0,
                    buf.as_mut_ptr().cast::<c_void>(),
                    buf.len().min(u32::MAX as usize) as u32,
                    &raw mut read_bytes,
                )
            };
            if ok == 0 {
                return Err(last_win_err("WinHttpReadData"));
            }
            Ok(read_bytes as usize)
        }
    }

    pub fn open_upstream(url: &str, request_icy_meta: bool) -> Result<Box<dyn UpstreamReader>, String> {
        Ok(Box::new(UpstreamStream::open(url, request_icy_meta)?))
    }
}

#[cfg(not(target_os = "windows"))]
mod winhttp_stream {
    use super::UpstreamReader;

    pub fn open_upstream(_url: &str, _request_icy_meta: bool) -> Result<Box<dyn UpstreamReader>, String> {
        Err("Local WinHTTP HTTPS relay is only supported on Windows".to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedClientRequest {
    method: String,
    path: String,
    wants_icy: bool,
}

fn parse_client_request(raw_headers: &str) -> Option<ParsedClientRequest> {
    let mut lines = raw_headers.lines();
    let req_line = lines.next()?.trim();
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_ascii_uppercase();
    let target = parts.next()?;
    let path = target.split('?').next().unwrap_or(target).to_string();

    let mut wants_icy = false;
    for line in lines {
        if let Some((name, val)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("icy-metadata")
            && val.trim() == "1"
        {
            wants_icy = true;
        }
    }

    Some(ParsedClientRequest {
        method,
        path,
        wants_icy,
    })
}

fn sanitize_header_value(val: &str) -> String {
    val.chars()
        .filter(|&c| !matches!(c, '\r' | '\n') && (c as u32) >= 0x20 && (c as u32) != 0x7F)
        .collect()
}

fn build_stream_response_headers(
    mime: &str,
    wants_icy: bool,
    icy_metaint: Option<&str>,
    icy_name: Option<&str>,
    icy_br: Option<&str>,
) -> String {
    let mut hdr = format!(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: {mime}\r\n\
         Accept-Ranges: none\r\n\
         Cache-Control: no-cache\r\n\
         transferMode.dlna.org: Streaming\r\n\
         contentFeatures.dlna.org: DLNA.ORG_OP=00;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000\r\n"
    );
    if wants_icy {
        if let Some(m) = icy_metaint.map(sanitize_header_value).filter(|s| !s.is_empty()) {
            hdr.push_str(&format!("icy-metaint: {m}\r\n"));
        }
        if let Some(n) = icy_name.map(sanitize_header_value).filter(|s| !s.is_empty()) {
            hdr.push_str(&format!("icy-name: {n}\r\n"));
        }
        if let Some(b) = icy_br.map(sanitize_header_value).filter(|s| !s.is_empty()) {
            hdr.push_str(&format!("icy-br: {b}\r\n"));
        }
    }
    hdr.push_str("Connection: close\r\n\r\n");
    hdr
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
    }
}

fn peer_allowed(peer_ip: IpAddr, receiver_ip: IpAddr) -> bool {
    let p = canonical_ip(peer_ip);
    let r = canonical_ip(receiver_ip);
    p == r || (r.is_loopback() && p.is_loopback())
}

fn determine_local_lan_ip(receiver_ip: IpAddr) -> Result<IpAddr, String> {
    let bind_addr = if receiver_ip.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let probe = UdpSocket::bind(bind_addr).map_err(|e| format!("LAN route probe bind: {e}"))?;
    probe
        .connect(SocketAddr::new(receiver_ip, 8080))
        .map_err(|e| format!("LAN route probe connect: {e}"))?;
    probe
        .local_addr()
        .map(|a| a.ip())
        .map_err(|e| format!("LAN route probe local_addr: {e}"))
}

fn read_client_headers(stream: &mut TcpStream) -> Option<String> {
    let mut req_bytes = Vec::with_capacity(1024);
    let mut buf = [0u8; 512];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                req_bytes.extend_from_slice(&buf[..n]);
                if req_bytes.windows(4).any(|w| w == b"\r\n\r\n")
                    || req_bytes.windows(2).any(|w| w == b"\n\n")
                    || req_bytes.len() >= MAX_CLIENT_HEADER_BYTES
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    if req_bytes.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&req_bytes).into_owned())
}

fn write_simple_http_status(stream: &mut TcpStream, status: &str) {
    let resp = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn serve_client_with_opener<F>(
    mut client: TcpStream,
    expected_path: &str,
    https_url: &str,
    default_mime: &str,
    stop_flag: &AtomicBool,
    open_fn: F,
) where
    F: FnOnce(&str, bool) -> Result<Box<dyn UpstreamReader>, String>,
{
    let _ = client.set_read_timeout(Some(CLIENT_READ_TIMEOUT));
    let _ = client.set_write_timeout(Some(CLIENT_WRITE_TIMEOUT));
    let _ = client.set_nodelay(true);

    let Some(raw_headers) = read_client_headers(&mut client) else {
        return;
    };
    let Some(req) = parse_client_request(&raw_headers) else {
        write_simple_http_status(&mut client, "400 Bad Request");
        return;
    };
    if req.path != expected_path {
        write_simple_http_status(&mut client, "404 Not Found");
        return;
    }

    match req.method.as_str() {
        "HEAD" => {
            let hdr = build_stream_response_headers(default_mime, req.wants_icy, None, None, None);
            let _ = client.write_all(hdr.as_bytes());
            let _ = client.flush();
        }
        "GET" => {
            let mut upstream = match open_fn(https_url, req.wants_icy) {
                Ok(u) => u,
                Err(_) => {
                    write_simple_http_status(&mut client, "502 Bad Gateway");
                    return;
                }
            };
            let (eff_codec, _) = codec_and_ext_for_content_type(upstream.content_type(), "");
            let mime = if upstream.content_type().is_empty() {
                default_mime.to_string()
            } else {
                dlna_mime_for_stream(upstream.content_type(), eff_codec)
            };
            let hdr = build_stream_response_headers(
                &mime,
                req.wants_icy,
                upstream.icy_metaint(),
                upstream.icy_name(),
                upstream.icy_br(),
            );
            if client.write_all(hdr.as_bytes()).is_err() {
                return;
            }
            let _ = client.flush();

            let mut buf = [0u8; STREAM_CHUNK_BYTES];
            while !stop_flag.load(Ordering::Relaxed) {
                match upstream.read_chunk(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if stop_flag.load(Ordering::Relaxed)
                            || client.write_all(&buf[..n]).is_err()
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        _ => {
            write_simple_http_status(&mut client, "405 Method Not Allowed");
        }
    }
}

/// Active local `HTTPS -> HTTP` relay bound strictly to the LAN IP facing the M-CR510.
///
/// Stopping or dropping the session shuts down the accept loop and terminates active streaming.
pub struct HttpsRelaySession {
    relay_url: String,
    effective_codec: String,
    stop_flag: Arc<AtomicBool>,
    client_connections: Arc<AtomicU32>,
}

impl HttpsRelaySession {
    /// Validates `https_url`, binds a LAN HTTP server facing `receiver_host`, and starts relaying.
    pub fn start<F: FnMut(HttpLogKind, String)>(
        receiver_host: &str,
        https_url: &str,
        fallback_codec: &str,
        mut on_log: F,
    ) -> Result<Self, String> {
        let receiver_ip = (receiver_host.trim(), 8080)
            .to_socket_addrs()
            .map_err(|e| format!("Receiver address lookup failed: {e}"))?
            .next()
            .map(|a| canonical_ip(a.ip()))
            .ok_or_else(|| "No IP address resolved for receiver".to_string())?;

        let local_ip = canonical_ip(determine_local_lan_ip(receiver_ip)?);

        // Pre-flight check upstream via WinHTTP so bad URLs / 404 / AAC fail before touching receiver.
        let probe = winhttp_stream::open_upstream(https_url, false)?;
        let upstream_ct = probe.content_type().to_string();
        let (eff_codec, ext) = codec_and_ext_for_content_type(&upstream_ct, fallback_codec);
        let default_mime = dlna_mime_for_stream(&upstream_ct, eff_codec);
        drop(probe);

        let listener = TcpListener::bind(SocketAddr::new(local_ip, 0))
            .map_err(|e| format!("Local HTTPS relay bind failed on {local_ip}: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Relay nonblocking setup failed: {e}"))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| format!("Relay local_addr failed: {e}"))?;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = RELAY_SEQ.fetch_add(1, Ordering::Relaxed);
        let expected_path = format!("/stream/{nanos}-{seq}.{ext}");
        let host_fmt = match local_addr.ip() {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => format!("[{v6}]"),
        };
        let relay_url = format!("http://{host_fmt}:{}{expected_path}", local_addr.port());

        on_log(
            HttpLogKind::Sys,
            format!("Local HTTPS relay listening at {relay_url} ({default_mime})"),
        );

        let stop_flag = Arc::new(AtomicBool::new(false));
        let client_connections = Arc::new(AtomicU32::new(0));
        Self::spawn_accept_loop(
            listener,
            receiver_ip,
            expected_path,
            https_url.to_string(),
            default_mime,
            Arc::clone(&stop_flag),
            Arc::clone(&client_connections),
            winhttp_stream::open_upstream,
        );

        Ok(Self {
            relay_url,
            effective_codec: eff_codec.to_string(),
            stop_flag,
            client_connections,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_accept_loop<F>(
        listener: TcpListener,
        receiver_ip: IpAddr,
        expected_path: String,
        https_url: String,
        default_mime: String,
        stop_flag: Arc<AtomicBool>,
        client_connections: Arc<AtomicU32>,
        open_fn: F,
    ) where
        F: Fn(&str, bool) -> Result<Box<dyn UpstreamReader>, String> + Copy + Send + Sync + 'static,
    {
        thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, peer)) => {
                        if !peer_allowed(peer.ip(), receiver_ip) {
                            write_simple_http_status(&mut stream, "403 Forbidden");
                            continue;
                        }
                        client_connections.fetch_add(1, Ordering::Relaxed);
                        let stop_clone = Arc::clone(&stop_flag);
                        let path_clone = expected_path.clone();
                        let url_clone = https_url.clone();
                        let mime_clone = default_mime.clone();
                        thread::spawn(move || {
                            serve_client_with_opener(
                                stream,
                                &path_clone,
                                &url_clone,
                                &mime_clone,
                                &stop_clone,
                                open_fn,
                            );
                        });
                    }
                    Err(ref e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(30));
                    }
                    Err(_) => {
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        });
    }

    pub fn relay_url(&self) -> &str {
        &self.relay_url
    }

    pub fn effective_codec(&self) -> &str {
        &self.effective_codec
    }

    pub fn client_connections(&self) -> u32 {
        self.client_connections.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

impl Drop for HttpsRelaySession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockUpstream {
        ct: String,
        chunks: Vec<Vec<u8>>,
        cursor: usize,
        icy_metaint: Option<String>,
    }

    impl UpstreamReader for MockUpstream {
        fn content_type(&self) -> &str {
            &self.ct
        }
        fn icy_metaint(&self) -> Option<&str> {
            self.icy_metaint.as_deref()
        }
        fn icy_name(&self) -> Option<&str> {
            Some("Mock Station")
        }
        fn icy_br(&self) -> Option<&str> {
            Some("320")
        }
        fn read_chunk(&mut self, buf: &mut [u8]) -> Result<usize, String> {
            if self.cursor >= self.chunks.len() {
                return Ok(0);
            }
            let src = &self.chunks[self.cursor];
            self.cursor += 1;
            let n = src.len().min(buf.len());
            buf[..n].copy_from_slice(&src[..n]);
            Ok(n)
        }
    }

    #[test]
    fn parses_http_and_https_urls() {
        let std_https = parse_http_url("https://liveradio.swr.de/sw282p3/swr3/play.mp3").unwrap();
        assert_eq!(
            std_https,
            ParsedHttpUrl {
                is_https: true,
                host: "liveradio.swr.de".into(),
                port: 443,
                path_and_query: "/sw282p3/swr3/play.mp3".into(),
            }
        );

        let custom = parse_http_url("https://icecast.walmradio.com:8443/classic?q=1").unwrap();
        assert_eq!(custom.port, 8443);
        assert_eq!(custom.path_and_query, "/classic?q=1");

        let v6 = parse_http_url("http://[::1]:8000/live").unwrap();
        assert!(!v6.is_https);
        assert_eq!(v6.host, "::1");
        assert_eq!(v6.port, 8000);

        assert!(parse_http_url("ftp://example.com/a.mp3").is_err());
        assert!(parse_http_url("https://bad host.com/live").is_err());
    }

    #[test]
    fn maps_content_types_to_codecs_and_extensions() {
        assert_eq!(
            codec_and_ext_for_content_type("audio/flac; charset=binary", "MP3"),
            ("FLAC", "flac")
        );
        assert_eq!(
            codec_and_ext_for_content_type("audio/mpeg", "FLAC"),
            ("MP3", "mp3")
        );
        assert_eq!(
            codec_and_ext_for_content_type("application/octet-stream", "WAV"),
            ("WAV", "wav")
        );
    }

    #[test]
    fn parses_client_requests_and_builds_response_headers() {
        let req = parse_client_request(
            "GET /stream/123.mp3?foo=bar HTTP/1.1\r\nHost: 127.0.0.1\r\nIcy-MetaData: 1\r\n\r\n",
        )
        .unwrap();
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/stream/123.mp3");
        assert!(req.wants_icy);

        let hdr_with_icy = build_stream_response_headers(
            "audio/mpeg",
            true,
            Some("16000"),
            Some("WALM Classic\r\nInjected"),
            Some("320"),
        );
        assert!(hdr_with_icy.contains("HTTP/1.1 200 OK"));
        assert!(hdr_with_icy.contains("icy-metaint: 16000\r\n"));
        assert!(hdr_with_icy.contains("icy-name: WALM ClassicInjected\r\n"));
        assert!(hdr_with_icy.contains("transferMode.dlna.org: Streaming"));

        let hdr_no_icy = build_stream_response_headers("audio/mpeg", false, Some("16000"), None, None);
        assert!(!hdr_no_icy.contains("icy-metaint"));
    }

    #[test]
    fn loopback_relay_serves_head_get_404_and_403() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let conns = Arc::new(AtomicU32::new(0));
        let path = "/stream/test-1.mp3".to_string();

        fn mock_open(_url: &str, wants_icy: bool) -> Result<Box<dyn UpstreamReader>, String> {
            Ok(Box::new(MockUpstream {
                ct: "audio/mpeg".to_string(),
                chunks: vec![b"MP3DATA-1".to_vec(), b"-MP3DATA-2".to_vec()],
                cursor: 0,
                icy_metaint: wants_icy.then(|| "8192".to_string()),
            }))
        }

        HttpsRelaySession::spawn_accept_loop(
            listener,
            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            path.clone(),
            "https://example.com:8443/classic".to_string(),
            "audio/mpeg".to_string(),
            Arc::clone(&stop),
            Arc::clone(&conns),
            mock_open,
        );

        // 1. HEAD returns 200 OK + DLNA headers with empty body
        let mut s1 = TcpStream::connect(addr).unwrap();
        s1.write_all(format!("HEAD {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
            .unwrap();
        let mut out1 = String::new();
        s1.read_to_string(&mut out1).unwrap();
        assert!(out1.starts_with("HTTP/1.1 200 OK"));
        assert!(out1.contains("Content-Type: audio/mpeg"));

        // 2. GET with Icy-MetaData: 1 relays payload + icy headers
        let mut s2 = TcpStream::connect(addr).unwrap();
        s2.write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nIcy-MetaData: 1\r\n\r\n").as_bytes(),
        )
        .unwrap();
        let mut out2 = String::new();
        s2.read_to_string(&mut out2).unwrap();
        assert!(out2.contains("icy-metaint: 8192\r\n"));
        assert!(out2.ends_with("MP3DATA-1-MP3DATA-2"));

        // 3. Wrong path returns 404 Not Found
        let mut s3 = TcpStream::connect(addr).unwrap();
        s3.write_all(b"GET /wrong.mp3 HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut out3 = String::new();
        s3.read_to_string(&mut out3).unwrap();
        assert!(out3.starts_with("HTTP/1.1 404 Not Found"));

        assert_eq!(conns.load(Ordering::Relaxed), 3);
        assert!(!peer_allowed(
            "192.168.1.99".parse().unwrap(),
            "192.168.1.10".parse().unwrap()
        ));
        assert!(peer_allowed(
            "::ffff:192.168.1.10".parse().unwrap(),
            "192.168.1.10".parse().unwrap()
        ));

        stop.store(true, Ordering::Relaxed);
    }

    #[test]
    #[ignore]
    fn live_https_downgrade_and_relay_on_mcr510() {
        let appdata = std::env::var("APPDATA").expect("APPDATA env");
        let cfg_path = std::path::PathBuf::from(appdata)
            .join("MarantzCR510")
            .join("config.json");
        let cfg_text = std::fs::read_to_string(cfg_path).expect("read config.json");
        let cfg_json: serde_json::Value = serde_json::from_str(&cfg_text).expect("parse config");
        let host = cfg_json["host"].as_str().expect("receiver host").to_string();

        // 1. Classic Vinyl HD (:8443) -> NeedsHttpsRelay -> Local HTTPS relay
        let walm = crate::upnp::resolve_stream_target("https://icecast.walmradio.com:8443/classic")
            .expect("resolve WALM");
        match walm {
            crate::upnp::StreamResolution::NeedsHttpsRelay { https_url, .. } => {
                let relay = HttpsRelaySession::start(&host, &https_url, "MP3", |_, _| {})
                    .expect("start local HTTPS relay");
                crate::upnp::push_resolved_radio_stream(
                    &host,
                    "Classic Vinyl HD",
                    "oldies, vinyl",
                    relay.relay_url(),
                    relay.effective_codec(),
                    |_, _| {},
                )
                .expect("push WALM relay URI");
                let mut info = crate::upnp::UpnpTransportInfo {
                    state: String::new(),
                    status: String::new(),
                };
                for sec in 1..=10 {
                    thread::sleep(Duration::from_secs(1));
                    info = crate::upnp::get_transport_info(&host).expect("GetTransportInfo WALM");
                    println!(
                        "RELAY_POLL t={sec}s state={} status={} client_connections={}",
                        info.state,
                        info.status,
                        relay.client_connections()
                    );
                    if info.state == "PLAYING" || info.status == "ERROR_OCCURRED" {
                        break;
                    }
                }
                let conns = relay.client_connections();
                relay.stop();
                assert!(
                    conns >= 1 && info.state == "PLAYING" && info.status == "OK",
                    "Relay failed: state={} status={} client_connections={}",
                    info.state,
                    info.status,
                    conns
                );
            }
            other => panic!("Expected NeedsHttpsRelay for :8443 WALM, got {other:?}"),
        }

        // 2. SWR3 HTTPS -> automatic direct HTTP downgrade -> DirectHttp
        let swr3 = crate::upnp::resolve_stream_target("https://liveradio.swr.de/sw282p3/swr3/play.mp3")
            .expect("resolve SWR3");
        match swr3 {
            crate::upnp::StreamResolution::DirectHttp {
                url,
                downgraded_from_https,
            } => {
                assert!(downgraded_from_https, "expected SWR3 HTTPS -> HTTP downgrade");
                println!("SWR3_DOWNGRADE_URL={url}");
                crate::upnp::push_resolved_radio_stream(&host, "SWR3", "pop, rock", &url, "MP3", |_, _| {})
                    .expect("push SWR3 direct HTTP");
                thread::sleep(Duration::from_secs(3));
                let info = crate::upnp::get_transport_info(&host).expect("GetTransportInfo SWR3");
                println!("SWR3_RESULT state={} status={}", info.state, info.status);
                assert_eq!(info.state, "PLAYING");
                assert_eq!(info.status, "OK");
            }
            other => panic!("Expected DirectHttp for SWR3, got {other:?}"),
        }
    }
}
