//! Background networking & simulator worker communicating over TCP port `23` (Telnet) and port `80` (HTTP XML).
//!
//! Keeps all socket I/O off the UI thread, enforces strict manual connection semantics (never auto-dials
//! at startup or reconnects unprompted), spaces Telnet transmissions by `>= 100 ms` to avoid overwhelming
//! the M-CR510's embedded CPU, throttles/coalesces Port 80 HTTP OSD polling with background/minimized
//! pause and exponential failure backoff, coalesces rapid volume-knob drags, caps RX buffering at
//! `64 KiB`, and hosts an offline demo simulator for testing without hardware.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::http_api::{self, HttpLogKind};
use crate::protocol::{
    InputCodeMap, InputSource, PowerState, ReceiverState, format_favorite_recall,
    format_volume_command, initial_query_commands,
};

/// Defensive cap on unterminated Telnet RX data before dropping the socket (`64 KiB`).
const MAX_TELNET_RX_BUF: usize = 65_536;
/// Minimum interval between outbound Telnet frames to avoid stressing the M-CR510 CPU.
const MIN_TELNET_TX_SPACING: Duration = Duration::from_millis(100);
/// Minimum cooldown between any two automatic HTTP port-80 OSD requests.
const MIN_AUTO_OSD_GAP: Duration = Duration::from_millis(1200);
/// Coalescing window for merging nearby scheduled OSD refreshes into one request.
const OSD_COALESCE_WINDOW: Duration = Duration::from_millis(1000);
/// Minimum elapsed time since last HTTP poll before `RefreshOsdIfStale` will hit port 80.
const OSD_STALE_REFRESH_AGE: Duration = Duration::from_secs(5);
/// Hard cap on exponential HTTP OSD backoff interval during receiver network stalls.
const OSD_BACKOFF_MAX_SECS: u64 = 120;
/// Maximum power-of-two backoff shift (`2^3 = 8x`) applied on consecutive HTTP OSD failures.
const MAX_HTTP_OSD_BACKOFF_SHIFT: u32 = 3;

/// Window visibility state reported by the UI to throttle or pause background polling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowActivity {
    Focused,
    Background,
    Minimized,
}

/// Traffic direction tag attached to entries in the slide-out Console log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogDirection {
    Tx,
    Rx,
    Sys,
}

/// Timestamped wire/status message displayed in the Console preview and log drawer.
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: String,
    pub direction: LogDirection,
    pub text: String,
}

/// Asynchronous commands dispatched from the UI thread to the background worker.
#[derive(Debug, Clone)]
pub enum ClientAction {
    Connect {
        host: String,
        port: u16,
    },
    Disconnect,
    StartDemo,
    SendCommand(String),
    SetVolumeCoalesced(u8),
    QueryAll,
    RefreshOsd,
    RefreshOsdIfStale,
    RecallFavorite(u8),
    UpdateInputMap(InputCodeMap),
    SetWindowActivity(WindowActivity),
    SetOsdPollSecs(u64),
    PlayWebRadio {
        name: String,
        url: String,
        codec: String,
        bitrate: u32,
        tags: String,
    },
    StopWebRadio,
}

/// Events pushed from the background worker back to the UI thread (`egui::Context::request_repaint`).
#[derive(Debug, Clone)]
pub enum TelnetEvent {
    Connected(String),
    Disconnected(Option<String>),
    DemoMode(bool),
    StateUpdated(Box<ReceiverState>),
    Log(LogEntry),
    WebRadioStatus {
        playing_url: Option<String>,
        message: String,
        is_error: bool,
    },
}

/// Non-blocking handle held by [`crate::app::MarantzApp`] to talk to the background worker thread.
pub struct TelnetHandle {
    tx: Sender<ClientAction>,
    rx: Receiver<TelnetEvent>,
}

impl TelnetHandle {
    /// Spawns the dedicated networking/demo worker thread and returns its MPSC command/event handle.
    pub fn spawn(
        egui_ctx: eframe::egui::Context,
        initial_map: InputCodeMap,
        initial_osd_poll_secs: u64,
    ) -> Self {
        let (action_tx, action_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();

        thread::spawn(move || {
            worker_loop(
                action_rx,
                event_tx,
                egui_ctx,
                initial_map,
                initial_osd_poll_secs,
            );
        });

        Self {
            tx: action_tx,
            rx: event_rx,
        }
    }

    pub fn send(&self, action: ClientAction) {
        let _ = self.tx.send(action);
    }

    pub fn poll_events(&self) -> Vec<TelnetEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

struct WorkerConn {
    stream: TcpStream,
    rx_buf: Vec<u8>,
}

/// Tracks HTTP port-80 OSD health, one-time tip logging, and exponential failure backoff.
#[derive(Default)]
struct HttpOsdTracker {
    active: bool,
    initial_done: bool,
    failures: u32,
    hint_logged: bool,
}

impl HttpOsdTracker {
    fn reset(&mut self) {
        self.active = false;
        self.initial_done = false;
        self.failures = 0;
        self.hint_logged = false;
    }
}

/// Lightweight stateful M-CR510 protocol emulator used when `--demo` or Setup -> Demo is active.
struct DemoSim {
    cursor_idx: usize,
}

impl DemoSim {
    fn new() -> Self {
        Self { cursor_idx: 1 }
    }

    fn init_state(state: &mut ReceiverState) {
        state.power = PowerState::On;
        state.volume = 28.0;
        state.max_volume = 60.0;
        state.muted = false;
        state.input = Some(InputSource::InternetRadio);
        state.source_direct = false;
        state.dbb = true;
        state.bass_db = 2;
        state.treble_db = 1;
        state.balance = 0;
        state.dimmer = Some(crate::protocol::DimmerMode::Bright);
        state.illumination = Some(crate::protocol::IlluminationColor::White);
        state.sleep_minutes = None;
        state.clock_display = Some("15:35".to_string());
        let demo_presets = [
            "Classic FM London",
            "Jazz FM London",
            "BBC Radio 6 Music",
            "FIP Paris",
            "Radio Paradise FLAC",
            "SomaFM Groove Salad",
            "KEXP 90.3 FM",
            "Jazz24 Seattle",
        ];
        for (idx, station) in demo_presets.iter().enumerate() {
            state.favorites[idx] = Some((*station).to_string());
        }
        Self::populate_nse(state, 1);
    }

    fn populate_nse(state: &mut ReceiverState, cursor: usize) {
        let src_name = state
            .input
            .as_ref()
            .map(|s| s.label().to_string())
            .unwrap_or_else(|| "Internet Radio".to_string());

        let items: [&str; 8] = match state.input {
            Some(InputSource::MusicServer) => [
                "Synology NAS · FLAC 24/96",
                "Albums / Bill Evans - Waltz for Debby",
                "Albums / Miles Davis - Kind of Blue",
                "Albums / Nils Frahm - Spaces",
                "Now Playing: Blue in Green",
                "FLAC 96kHz / 24bit · 03:18",
                "Folder: Jazz Classics",
                "Folder: Hi-Res Masters",
            ],
            Some(InputSource::Favorites) => [
                "01 · BBC Radio 6 Music",
                "02 · FIP Paris",
                "03 · Radio Paradise FLAC",
                "04 · SomaFM Groove Salad",
                "05 · France Musique Classique",
                "06 · Jazz24 Seattle",
                "07 · KEXP 90.3 FM",
                "08 · ByteFM Hamburg",
            ],
            Some(InputSource::OpticalIn) => [
                "Toslink Optical Digital Input",
                "PCM 48.0 kHz Stereo Lock",
                "TV / Transport Signal Active",
                "",
                "",
                "",
                "",
                "",
            ],
            Some(InputSource::AnalogIn) => [
                "Rear Stereo RCA Line Input",
                "Analog Gain: Nominal 0 dB",
                "",
                "",
                "",
                "",
                "",
                "",
            ],
            _ => [
                "Now Playing: Radio Paradise",
                "Khruangbin & Leon Bridges - Texas Moon",
                "320 kbps AAC · 02:44",
                "04 · BBC Radio 6 Music",
                "05 · FIP Paris",
                "06 · SomaFM Groove Salad",
                "07 · Jazz FM London",
                "08 · KEXP 90.3",
            ],
        };

        let mut frames: Vec<Vec<u8>> = Vec::with_capacity(9);
        frames.push(format!("NSE0{src_name}").into_bytes());
        for (i, text) in items.iter().enumerate() {
            let line_idx = i + 1;
            let mut flag = if text.starts_with("Folder:") { 0x01u8 } else if !text.is_empty() { 0x02u8 } else { 0x00u8 };
            if line_idx == cursor && !text.is_empty() {
                flag |= 0x10;
            }
            let mut f = format!("NSE{line_idx}").into_bytes();
            f.push(flag);
            f.extend_from_slice(text.as_bytes());
            frames.push(f);
        }
        for frame in frames {
            state.apply_raw_frame(&frame);
        }
    }

    fn handle_command(&mut self, cmd: &str, state: &mut ReceiverState) -> Vec<Vec<u8>> {
        let mut responses: Vec<Vec<u8>> = Vec::new();
        let c = cmd.trim();

        match c {
            "PWON" => responses.push(b"PWON".to_vec()),
            "PWSTANDBY" => responses.push(b"PWSTANDBY".to_vec()),
            "PW?" => responses.push(
                match state.power {
                    PowerState::On => b"PWON".to_vec(),
                    _ => b"PWSTANDBY".to_vec(),
                },
            ),
            "MVUP" => {
                let next = ((state.volume.round() as u8).saturating_add(1)).min(state.max_volume as u8);
                responses.push(format!("MV{next:02}").into_bytes());
            }
            "MVDOWN" => {
                let next = (state.volume.round() as u8).saturating_sub(1);
                responses.push(format!("MV{next:02}").into_bytes());
            }
            "MV?" => {
                responses.push(format!("MV{:02}", state.volume.round() as u8).into_bytes());
                responses.push(format!("MVMAX {:02}", state.max_volume as u8).into_bytes());
            }
            "MUON" => responses.push(b"MUON".to_vec()),
            "MUOFF" => responses.push(b"MUOFF".to_vec()),
            "MU?" => responses.push(if state.muted { b"MUON".to_vec() } else { b"MUOFF".to_vec() }),
            "SI?" => {
                if let Some(src) = &state.input {
                    responses.push(src.to_wire_command(&state.input_map).into_bytes());
                }
            }
            "PSSDI ON" => responses.push(b"PSSDI ON".to_vec()),
            "PSSDI OFF" => responses.push(b"PSSDI OFF".to_vec()),
            "PSSDI ?" => responses.push(if state.source_direct { b"PSSDI ON".to_vec() } else { b"PSSDI OFF".to_vec() }),
            "PSSDB ON" => responses.push(b"PSSDB ON".to_vec()),
            "PSSDB OFF" => responses.push(b"PSSDB OFF".to_vec()),
            "PSSDB ?" => responses.push(if state.dbb { b"PSSDB ON".to_vec() } else { b"PSSDB OFF".to_vec() }),
            "DIM SEL" => {
                let next = match state.dimmer {
                    Some(crate::protocol::DimmerMode::Bright) => "DIM DIM",
                    Some(crate::protocol::DimmerMode::Dim) => "DIM DAR",
                    Some(crate::protocol::DimmerMode::Dark) => "DIM OFF",
                    _ => "DIM BRI",
                };
                responses.push(next.as_bytes().to_vec());
            }
            "TOON" => responses.push(b"TOON".to_vec()),
            "TOOFF" => responses.push(b"TOOFF".to_vec()),
            "TEON" => responses.push(b"TEON".to_vec()),
            "TEOFF" => responses.push(b"TEOFF".to_vec()),
            "NS90" => {
                self.cursor_idx = if self.cursor_idx <= 1 { 8 } else { self.cursor_idx - 1 };
                Self::populate_nse(state, self.cursor_idx);
            }
            "NS91" => {
                self.cursor_idx = if self.cursor_idx >= 8 { 1 } else { self.cursor_idx + 1 };
                Self::populate_nse(state, self.cursor_idx);
            }
            "NS9H" | "NS9I" | "NS9J" | "NS9K" | "NS9M" => {
                responses.push(c.as_bytes().to_vec());
            }
            "NSE" | "NSA" => {
                Self::populate_nse(state, self.cursor_idx);
            }
            "CLK?" => {
                responses.push(b"CLK1535".to_vec());
            }
            "FV ?" => {
                for (idx, fav) in state.favorites.iter().enumerate() {
                    if let Some(name) = fav {
                        responses.push(format!("FV{:02} 00 {name}", idx + 1).into_bytes());
                    } else {
                        responses.push(format!("FV{:02}", idx + 1).into_bytes());
                    }
                }
            }
            "FV MEM" => {
                if let Some(empty_idx) = state.favorites.iter().position(|f| f.is_none()) {
                    let station = if !state.nse_lines[1].text.is_empty() {
                        state.nse_lines[1].text.clone()
                    } else {
                        "Saved Station".to_string()
                    };
                    let msg = format!("FV{:02} 00 {station}", empty_idx + 1);
                    responses.push(msg.into_bytes());
                }
            }
            _ if c.starts_with("MV") && c[2..].chars().all(|ch| ch.is_ascii_digit()) => {
                responses.push(c.as_bytes().to_vec());
            }
            _ if c.starts_with("SI") => {
                responses.push(c.as_bytes().to_vec());
                state.apply_raw_frame(c.as_bytes());
                self.cursor_idx = 1;
                Self::populate_nse(state, self.cursor_idx);
            }
            _ if c.starts_with("PSBAS ")
                || c.starts_with("PSTRE ")
                || c.starts_with("PSBAL ")
                || c.starts_with("PSSP ")
                || c.starts_with("DIM ")
                || c.starts_with("IL ")
                || c.starts_with("SLP")
                || c.starts_with("TSONCE ")
                || c.starts_with("TSEVERY ") =>
            {
                if !c.ends_with('?') {
                    responses.push(c.as_bytes().to_vec());
                }
            }
            _ if c.starts_with("FVMEM ") => {
                if let Ok(slot) = c[6..].trim().parse::<usize>()
                    && (1..=50).contains(&slot)
                {
                    let station = if !state.nse_lines[1].text.is_empty() {
                        state.nse_lines[1].text.clone()
                    } else {
                        format!("Saved Preset {slot:02}")
                    };
                    responses.push(format!("FV{slot:02} 00 {station}").into_bytes());
                }
            }
            _ if c.starts_with("FVDEL ") => {
                if let Ok(slot) = c[6..].trim().parse::<usize>()
                    && (1..=50).contains(&slot)
                {
                    responses.push(format!("FV{slot:02}").into_bytes());
                }
            }
            _ if (c.starts_with("FV ") || (c.starts_with("FV") && c.len() == 4 && c[2..].chars().all(|ch| ch.is_ascii_digit()))) => {
                let slot_str = if let Some(s) = c.strip_prefix("FV ") { s.trim() } else { &c[2..] };
                if let Ok(slot) = slot_str.parse::<usize>()
                    && (1..=50).contains(&slot)
                {
                    let station = state.favorites[slot - 1]
                        .clone()
                        .unwrap_or_else(|| format!("Preset {slot:02}"));
                    responses.push(b"SIIRADIO".to_vec());
                    responses.push(b"NSE0Now Playing".to_vec());
                    responses.push(format!("NSE1\x12{station}").into_bytes());
                    responses.push(format!("NSE2\x02Favorite #{slot:02} · Internet Radio").into_bytes());
                }
            }
            _ => {}
        }

        for r in &responses {
            state.apply_raw_frame(r);
        }
        responses
    }
}

/// Single-threaded event loop driving command spacing, TCP CR-frame parsing, HTTP OSD sync, and Demo mode.
fn worker_loop(
    action_rx: Receiver<ClientAction>,
    event_tx: Sender<TelnetEvent>,
    egui_ctx: eframe::egui::Context,
    initial_map: InputCodeMap,
    initial_osd_poll_secs: u64,
) {
    let mut state = ReceiverState {
        input_map: initial_map,
        ..Default::default()
    };

    let mut conn: Option<WorkerConn> = None;
    let mut connected_host: Option<String> = None;
    let mut http_osd = HttpOsdTracker::default();
    let mut window_activity = WindowActivity::Focused;
    let mut osd_poll_secs = initial_osd_poll_secs;
    let mut demo: Option<DemoSim> = None;

    let mut tx_queue: VecDeque<String> = VecDeque::new();
    let mut last_tx_at = Instant::now() - MIN_TELNET_TX_SPACING;
    let mut pending_osd_refreshes: Vec<Instant> = Vec::new();
    let mut last_osd_poll = Instant::now() - MIN_AUTO_OSD_GAP;
    let mut pending_upnp_check: Option<(Instant, String)> = None;
    let mut upnp_error_station: Option<String> = None;
    let mut https_relay: Option<crate::relay::HttpsRelaySession> = None;
    let mut read_tmp = [0u8; 2048];

    loop {
        // 1. Drain pending UI actions
        while let Ok(action) = action_rx.try_recv() {
            match action {
                ClientAction::Connect { host, port } => {
                    demo = None;
                    let _ = event_tx.send(TelnetEvent::DemoMode(false));
                    conn = None;
                    connected_host = None;
                    http_osd.reset();
                    pending_osd_refreshes.clear();
                    pending_upnp_check = None;
                    upnp_error_station = None;
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    tx_queue.clear();

                    emit_log(&event_tx, &egui_ctx, LogDirection::Sys, format!("Connecting to {host}:{port}..."));
                    match connect_tcp(&host, port) {
                        Ok(stream) => {
                            conn = Some(WorkerConn {
                                stream,
                                rx_buf: Vec::with_capacity(1024),
                            });
                            connected_host = Some(host.trim().to_string());
                            let _ = event_tx.send(TelnetEvent::Connected(format!("{host}:{port}")));
                            emit_log(&event_tx, &egui_ctx, LogDirection::Sys, "TCP link established. Querying receiver state...");
                            for cmd in initial_query_commands() {
                                tx_queue.push_back(cmd);
                            }
                            schedule_osd_refresh(
                                &mut pending_osd_refreshes,
                                Instant::now() + Duration::from_millis(1200),
                            );
                        }
                        Err(e) => {
                            let _ = event_tx.send(TelnetEvent::Disconnected(Some(e.clone())));
                            emit_log(&event_tx, &egui_ctx, LogDirection::Sys, format!("Connection failed: {e}"));
                            if let Some(hint) = troubleshooting_hint(&e) {
                                emit_log(
                                    &event_tx,
                                    &egui_ctx,
                                    LogDirection::Sys,
                                    format!("Tip: {hint}"),
                                );
                            }
                        }
                    }
                }
                ClientAction::Disconnect => {
                    tx_queue.clear();
                    pending_osd_refreshes.clear();
                    pending_upnp_check = None;
                    upnp_error_station = None;
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    conn = None;
                    connected_host = None;
                    http_osd.reset();
                    if demo.take().is_some() {
                        let _ = event_tx.send(TelnetEvent::DemoMode(false));
                    }
                    let _ = event_tx.send(TelnetEvent::Disconnected(None));
                    emit_log(&event_tx, &egui_ctx, LogDirection::Sys, "Disconnected.");
                }
                ClientAction::StartDemo => {
                    conn = None;
                    connected_host = None;
                    http_osd.reset();
                    pending_osd_refreshes.clear();
                    pending_upnp_check = None;
                    upnp_error_station = None;
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    tx_queue.clear();
                    let sim = DemoSim::new();
                    DemoSim::init_state(&mut state);
                    demo = Some(sim);
                    let _ = event_tx.send(TelnetEvent::DemoMode(true));
                    let _ = event_tx.send(TelnetEvent::Connected("DEMO M-CR510".to_string()));
                    let _ = event_tx.send(TelnetEvent::StateUpdated(Box::new(state.clone())));
                    emit_log(&event_tx, &egui_ctx, LogDirection::Sys, "Demo simulator active (no hardware required).");
                }
                ClientAction::SendCommand(cmd) => {
                    let clean = cmd.trim();
                    if clean.contains(['\r', '\n']) {
                        emit_log(
                            &event_tx,
                            &egui_ctx,
                            LogDirection::Sys,
                            "Rejected multi-line Telnet command.",
                        );
                    } else if !clean.is_empty() {
                        if (clean.starts_with("SI") && clean != "SI?")
                            || (clean.starts_with("FV") && clean != "FV ?")
                            || clean == "PWSTANDBY"
                        {
                            pending_upnp_check = None;
                            upnp_error_station = None;
                            if let Some(r) = https_relay.take() {
                                r.stop();
                            }
                        }
                        tx_queue.push_back(clean.to_string());
                    }
                }
                ClientAction::SetVolumeCoalesced(vol) => {
                    let cmd = format_volume_command(vol);
                    // Replace any queued direct MVxx command so fast drags stay responsive
                    tx_queue.retain(|q| {
                        !(q.starts_with("MV")
                            && q.len() >= 4
                            && q[2..].chars().all(|c| c.is_ascii_digit()))
                    });
                    tx_queue.push_back(cmd);
                }
                ClientAction::QueryAll => {
                    for cmd in initial_query_commands() {
                        if !tx_queue.iter().any(|q| q == &cmd) {
                            tx_queue.push_back(cmd);
                        }
                    }
                    if conn.is_some() {
                        schedule_osd_refresh(
                            &mut pending_osd_refreshes,
                            Instant::now() + Duration::from_millis(1200),
                        );
                    }
                }
                ClientAction::RefreshOsd => {
                    if demo.is_some() {
                        if !tx_queue.iter().any(|q| q == "NSE") {
                            tx_queue.push_back("NSE".to_string());
                        }
                    } else if let Some(host) = connected_host.as_deref() {
                        sync_http_osd(
                            host,
                            &mut state,
                            &mut http_osd,
                            &mut tx_queue,
                            &event_tx,
                            &egui_ctx,
                            true,
                            true,
                            true,
                            upnp_error_station.as_deref(),
                        );
                        last_osd_poll = Instant::now();
                    }
                }
                ClientAction::RefreshOsdIfStale => {
                    if demo.is_none()
                        && conn.is_some()
                        && state.power == PowerState::On
                        && input_supports_http_osd(state.input.as_ref())
                        && tx_queue.is_empty()
                        && last_osd_poll.elapsed() >= OSD_STALE_REFRESH_AGE
                        && let Some(host) = connected_host.as_deref()
                    {
                        sync_http_osd(
                            host,
                            &mut state,
                            &mut http_osd,
                            &mut tx_queue,
                            &event_tx,
                            &egui_ctx,
                            false,
                            false,
                            false,
                            upnp_error_station.as_deref(),
                        );
                        last_osd_poll = Instant::now();
                    }
                }
                ClientAction::RecallFavorite(slot) => {
                    pending_upnp_check = None;
                    upnp_error_station = None;
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    let clamped = slot.clamp(1, 50);
                    if demo.is_some() {
                        tx_queue.push_back(format_favorite_recall(clamped));
                    } else if let Some(host) = connected_host.as_deref() {
                        emit_log(
                            &event_tx,
                            &egui_ctx,
                            LogDirection::Tx,
                            format!("HTTP GET /goform/formiPhoneAppFavorite_Call.xml?{clamped:02}"),
                        );
                        match http_api::recall_favorite(host, clamped) {
                            Ok(info) => {
                                emit_log(&event_tx, &egui_ctx, LogDirection::Rx, info);
                                http_osd.failures = 0;
                                http_osd.hint_logged = false;
                                if state.input.is_none() {
                                    state.input = Some(InputSource::InternetRadio);
                                    let _ = event_tx.send(TelnetEvent::StateUpdated(Box::new(state.clone())));
                                    egui_ctx.request_repaint();
                                }
                                let now = Instant::now();
                                last_osd_poll = now;
                                schedule_osd_refresh(
                                    &mut pending_osd_refreshes,
                                    now + Duration::from_millis(1500),
                                );
                                schedule_osd_refresh(
                                    &mut pending_osd_refreshes,
                                    now + Duration::from_millis(4500),
                                );
                            }
                            Err(e) => {
                                emit_log(
                                    &event_tx,
                                    &egui_ctx,
                                    LogDirection::Sys,
                                    format!("HTTP favorite recall failed ({e}); falling back to Telnet FV"),
                                );
                                tx_queue.push_back(format_favorite_recall(clamped));
                            }
                        }
                    }
                }
                ClientAction::UpdateInputMap(input_map) => {
                    state.input_map = input_map;
                }
                ClientAction::SetWindowActivity(new_activity) => {
                    let waking_from_min = window_activity == WindowActivity::Minimized
                        && new_activity == WindowActivity::Focused;
                    window_activity = new_activity;
                    if waking_from_min
                        && demo.is_none()
                        && conn.is_some()
                        && state.power == PowerState::On
                        && osd_poll_secs > 0
                        && input_supports_http_osd(state.input.as_ref())
                        && last_osd_poll.elapsed() >= Duration::from_secs(osd_poll_secs)
                    {
                        schedule_osd_refresh(
                            &mut pending_osd_refreshes,
                            Instant::now() + Duration::from_millis(300),
                        );
                    }
                }
                ClientAction::SetOsdPollSecs(secs) => {
                    osd_poll_secs = secs;
                }
                ClientAction::PlayWebRadio {
                    name,
                    url,
                    codec,
                    bitrate,
                    tags,
                } => {
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    pending_upnp_check = None;
                    let quality_desc = if bitrate > 0 {
                        format!("{codec} {bitrate} kbps")
                    } else {
                        codec.clone()
                    };
                    if demo.is_some() {
                        state.power = PowerState::On;
                        state.input = Some(InputSource::MusicServer);
                        let mut lines: [crate::protocol::NseLine; 9] =
                            std::array::from_fn(|_| crate::protocol::NseLine::default());
                        lines[0].text = "Now Playing (Web Radio)".to_string();
                        lines[1] = crate::protocol::NseLine {
                            text: name.clone(),
                            is_cursor: true,
                            is_playable: true,
                            ..Default::default()
                        };
                        lines[2].text = if tags.is_empty() {
                            quality_desc.clone()
                        } else {
                            format!("{quality_desc} · {tags}")
                        };
                        state.apply_osd_lines(lines);
                        emit_log(
                            &event_tx,
                            &egui_ctx,
                            LogDirection::Tx,
                            format!("UPnP SetAVTransportURI -> {url}"),
                        );
                        emit_log(
                            &event_tx,
                            &egui_ctx,
                            LogDirection::Rx,
                            format!("UPnP HTTP 200 Play — {name} ({quality_desc})"),
                        );
                        let scheme_note = if url.starts_with("https://") {
                            ", HTTPS via auto-downgrade/relay"
                        } else {
                            ""
                        };
                        let _ = event_tx.send(TelnetEvent::StateUpdated(Box::new(state.clone())));
                        let _ = event_tx.send(TelnetEvent::WebRadioStatus {
                            playing_url: Some(url),
                            message: format!("Playing {name} ({quality_desc}{scheme_note}) in Demo Mode"),
                            is_error: false,
                        });
                        egui_ctx.request_repaint();
                    } else if let Some(host) = connected_host.as_deref() {
                        if state.power == PowerState::Standby
                            && !tx_queue.iter().any(|q| q == "PWON")
                        {
                            tx_queue.push_back("PWON".to_string());
                        }
                        let resolution = crate::upnp::resolve_stream_target(&url);
                        let playback_res: Result<(String, Option<crate::relay::HttpsRelaySession>), String> =
                            match resolution {
                                Ok(crate::upnp::StreamResolution::DirectHttp {
                                    url: direct_url,
                                    downgraded_from_https,
                                }) => {
                                    if downgraded_from_https {
                                        emit_log(
                                            &event_tx,
                                            &egui_ctx,
                                            LogDirection::Sys,
                                            format!("Downgraded HTTPS stream to direct HTTP -> {direct_url}"),
                                        );
                                    }
                                    crate::upnp::push_resolved_radio_stream(
                                        host,
                                        &name,
                                        &tags,
                                        &direct_url,
                                        &codec,
                                        |kind, msg| {
                                            emit_log(&event_tx, &egui_ctx, http_log_to_telnet(kind), msg);
                                        },
                                    )
                                    .map(|_| {
                                        let status_msg = if downgraded_from_https {
                                            format!(
                                                "Playing {name} ({quality_desc}) on M-CR510 (direct HTTP)"
                                            )
                                        } else {
                                            format!("Playing {name} ({quality_desc}) on M-CR510")
                                        };
                                        (status_msg, None)
                                    })
                                }
                                Ok(crate::upnp::StreamResolution::NeedsHttpsRelay {
                                    https_url,
                                    reason,
                                }) => {
                                    emit_log(
                                        &event_tx,
                                        &egui_ctx,
                                        LogDirection::Sys,
                                        format!(
                                            "{reason} — starting local HTTPS → HTTP relay for {https_url}"
                                        ),
                                    );
                                    match crate::relay::HttpsRelaySession::start(
                                        host,
                                        &https_url,
                                        &codec,
                                        |kind, msg| {
                                            emit_log(
                                                &event_tx,
                                                &egui_ctx,
                                                http_log_to_telnet(kind),
                                                msg,
                                            );
                                        },
                                    ) {
                                        Ok(relay) => {
                                            let push_res = crate::upnp::push_resolved_radio_stream(
                                                host,
                                                &name,
                                                &tags,
                                                relay.relay_url(),
                                                relay.effective_codec(),
                                                |kind, msg| {
                                                    emit_log(
                                                        &event_tx,
                                                        &egui_ctx,
                                                        http_log_to_telnet(kind),
                                                        msg,
                                                    );
                                                },
                                            );
                                            match push_res {
                                                Ok(_) => Ok((
                                                    format!(
                                                        "Playing {name} ({quality_desc}) via local HTTPS relay (keep app open)"
                                                    ),
                                                    Some(relay),
                                                )),
                                                Err(e) => {
                                                    relay.stop();
                                                    Err(e)
                                                }
                                            }
                                        }
                                        Err(e) => Err(e),
                                    }
                                }
                                Err(e) => Err(e),
                            };

                        match playback_res {
                            Ok((status_msg, new_relay)) => {
                                https_relay = new_relay;
                                upnp_error_station = None;
                                if !tx_queue.iter().any(|q| q == "SI?") {
                                    tx_queue.push_back("SI?".to_string());
                                }
                                let now = Instant::now();
                                last_osd_poll = now;
                                pending_upnp_check =
                                    Some((now + Duration::from_millis(2800), name.clone()));
                                schedule_osd_refresh(
                                    &mut pending_osd_refreshes,
                                    now + Duration::from_millis(1500),
                                );
                                schedule_osd_refresh(
                                    &mut pending_osd_refreshes,
                                    now + Duration::from_millis(3500),
                                );
                                let _ = event_tx.send(TelnetEvent::WebRadioStatus {
                                    playing_url: Some(url),
                                    message: status_msg,
                                    is_error: false,
                                });
                                egui_ctx.request_repaint();
                            }
                            Err(e) => {
                                let _ = event_tx.send(TelnetEvent::WebRadioStatus {
                                    playing_url: None,
                                    message: e,
                                    is_error: true,
                                });
                                egui_ctx.request_repaint();
                            }
                        }
                    } else {
                        let _ = event_tx.send(TelnetEvent::WebRadioStatus {
                            playing_url: None,
                            message: "Connect to your M-CR510 first (or enable Demo Mode in Setup)."
                                .to_string(),
                            is_error: true,
                        });
                        egui_ctx.request_repaint();
                    }
                }
                ClientAction::StopWebRadio => {
                    pending_upnp_check = None;
                    upnp_error_station = None;
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    if demo.is_some() {
                        state.nse_lines[0].text = "Web Radio Stopped".to_string();
                        emit_log(
                            &event_tx,
                            &egui_ctx,
                            LogDirection::Tx,
                            "UPnP POST :8080/AVTransport/ctrl (Stop)".to_string(),
                        );
                        let _ = event_tx.send(TelnetEvent::StateUpdated(Box::new(state.clone())));
                        let _ = event_tx.send(TelnetEvent::WebRadioStatus {
                            playing_url: None,
                            message: "Web radio playback stopped (Demo Mode)".to_string(),
                            is_error: false,
                        });
                        egui_ctx.request_repaint();
                    } else if let Some(host) = connected_host.as_deref() {
                        match crate::upnp::stop_playback(host, |kind, msg| {
                            emit_log(&event_tx, &egui_ctx, http_log_to_telnet(kind), msg);
                        }) {
                            Ok(()) => {
                                schedule_osd_refresh(
                                    &mut pending_osd_refreshes,
                                    Instant::now() + Duration::from_millis(700),
                                );
                                let _ = event_tx.send(TelnetEvent::WebRadioStatus {
                                    playing_url: None,
                                    message: "Playback stopped".to_string(),
                                    is_error: false,
                                });
                                egui_ctx.request_repaint();
                            }
                            Err(e) => {
                                let _ = event_tx.send(TelnetEvent::WebRadioStatus {
                                    playing_url: None,
                                    message: e,
                                    is_error: true,
                                });
                                egui_ctx.request_repaint();
                            }
                        }
                    } else {
                        let _ = event_tx.send(TelnetEvent::WebRadioStatus {
                            playing_url: None,
                            message: "Not connected to M-CR510".to_string(),
                            is_error: true,
                        });
                        egui_ctx.request_repaint();
                    }
                }
            }
        }

        // 2. Process Demo simulator queue
        if let Some(sim) = demo.as_mut() {
            let mut changed = false;
            while let Some(cmd) = tx_queue.pop_front() {
                emit_log(&event_tx, &egui_ctx, LogDirection::Tx, cmd.clone());
                let replies = sim.handle_command(&cmd, &mut state);
                for r in replies {
                    let display = String::from_utf8_lossy(&r).to_string();
                    emit_log(&event_tx, &egui_ctx, LogDirection::Rx, display);
                }
                changed = true;
            }
            if changed {
                let _ = event_tx.send(TelnetEvent::StateUpdated(Box::new(state.clone())));
                egui_ctx.request_repaint();
            }
        }

        // 3. Schedule automatic HTTP OSD updates on live TCP link
        if conn.is_some() {
            let now = Instant::now();
            let ready_for_auto_osd = tx_queue.is_empty()
                && last_tx_at.elapsed() >= Duration::from_millis(350)
                && last_osd_poll.elapsed() >= MIN_AUTO_OSD_GAP;

            let mut due_osd = false;
            if ready_for_auto_osd {
                pending_osd_refreshes.retain(|when| {
                    if *when <= now {
                        due_osd = true;
                        false
                    } else {
                        true
                    }
                });
            }

            let periodic_interval =
                effective_osd_poll_interval(osd_poll_secs, window_activity, http_osd.failures);
            let periodic_due = periodic_interval.is_some_and(|interval| {
                state.power == PowerState::On
                    && input_supports_http_osd(state.input.as_ref())
                    && tx_queue.is_empty()
                    && last_tx_at.elapsed() >= Duration::from_millis(500)
                    && last_osd_poll.elapsed() >= interval
            });

            if (due_osd || periodic_due) && input_supports_http_osd(state.input.as_ref()) {
                if let Some(host) = connected_host.as_deref() {
                    let allow_fallback = !http_osd.initial_done;
                    sync_http_osd(
                        host,
                        &mut state,
                        &mut http_osd,
                        &mut tx_queue,
                        &event_tx,
                        &egui_ctx,
                        false,
                        allow_fallback,
                        due_osd,
                        upnp_error_station.as_deref(),
                    );
                } else if !tx_queue.iter().any(|q| q == "NSE") {
                    tx_queue.push_back("NSE".to_string());
                }
                last_osd_poll = now;
            }

            if let Some((check_at, station_name)) = pending_upnp_check.clone()
                && now >= check_at
            {
                pending_upnp_check = None;
                if let Some(host) = connected_host.as_deref()
                    && let Ok(info) = crate::upnp::get_transport_info(host)
                    && (info.status == "ERROR_OCCURRED"
                        || matches!(info.state.as_str(), "STOPPED" | "NO_MEDIA_PRESENT"))
                {
                    let relay_unreached =
                        https_relay.as_ref().is_some_and(|r| r.client_connections() == 0);
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    upnp_error_station = Some(station_name.clone());
                    let (oled_err, status_msg) = if relay_unreached {
                        emit_log(
                            &event_tx,
                            &egui_ctx,
                            LogDirection::Sys,
                            format!(
                                "M-CR510 could not reach local HTTPS relay for {station_name} — check Windows Defender Firewall (Private network)."
                            ),
                        );
                        (
                            "Relay Blocked".to_string(),
                            "M-CR510 could not reach the local HTTPS relay — allow marantz-cr510.exe on your Private network in Windows Firewall and try again.".to_string(),
                        )
                    } else {
                        emit_log(
                            &event_tx,
                            &egui_ctx,
                            LogDirection::Sys,
                            format!(
                                "M-CR510 playback error for {station_name} (state: {}, status: {})",
                                info.state, info.status
                            ),
                        );
                        (
                            "Server Error".to_string(),
                            format!(
                                "M-CR510 reported Server Error for {station_name} — try another quality or station."
                            ),
                        )
                    };
                    let mut err_lines: [crate::protocol::NseLine; 9] =
                        std::array::from_fn(|_| crate::protocol::NseLine::default());
                    err_lines[0].text = "Web Radio".to_string();
                    err_lines[1] = crate::protocol::NseLine {
                        text: oled_err,
                        is_cursor: true,
                        ..Default::default()
                    };
                    err_lines[2].text = station_name.clone();
                    state.apply_osd_lines(err_lines);
                    let _ = event_tx.send(TelnetEvent::StateUpdated(Box::new(state.clone())));
                    let _ = event_tx.send(TelnetEvent::WebRadioStatus {
                        playing_url: None,
                        message: status_msg,
                        is_error: true,
                    });
                    egui_ctx.request_repaint();
                }
            }
        } else {
            pending_osd_refreshes.clear();
            pending_upnp_check = None;
        }

        // 4. Send queued TX command respecting >= 100ms spacing
        if let Some(c) = conn.as_mut()
            && last_tx_at.elapsed() >= MIN_TELNET_TX_SPACING
            && let Some(cmd) = tx_queue.pop_front()
        {
            let wire = format!("{cmd}\r");
            match c.stream.write_all(wire.as_bytes()) {
                Ok(()) => {
                    let _ = c.stream.flush();
                    last_tx_at = Instant::now();
                    if cmd == "NSE" || cmd == "NSA" {
                        last_osd_poll = last_tx_at;
                    } else if let Some(delay) = osd_followup_delay(&cmd, &state.input_map) {
                        schedule_osd_refresh(&mut pending_osd_refreshes, last_tx_at + delay);
                    }
                    emit_log(&event_tx, &egui_ctx, LogDirection::Tx, cmd);
                }
                Err(e) => {
                    emit_log(&event_tx, &egui_ctx, LogDirection::Sys, format!("Write error: {e}"));
                    conn = None;
                    connected_host = None;
                    http_osd.reset();
                    pending_upnp_check = None;
                    upnp_error_station = None;
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    let _ = event_tx.send(TelnetEvent::Disconnected(Some(e.to_string())));
                }
            }
        }

        // 5. Read incoming CR-delimited frames from TCP socket
        if let Some(c) = conn.as_mut() {
            match c.stream.read(&mut read_tmp) {
                Ok(0) => {
                    emit_log(&event_tx, &egui_ctx, LogDirection::Sys, "Receiver closed Telnet connection.");
                    emit_log(
                        &event_tx,
                        &egui_ctx,
                        LogDirection::Sys,
                        "Tip: Only 1 Telnet session is supported; another app may have connected or the receiver entered low-power standby.",
                    );
                    conn = None;
                    connected_host = None;
                    http_osd.reset();
                    pending_upnp_check = None;
                    upnp_error_station = None;
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    let _ = event_tx.send(TelnetEvent::Disconnected(Some("Remote closed connection".to_string())));
                }
                Ok(n) => {
                    c.rx_buf.extend_from_slice(&read_tmp[..n]);
                    if c.rx_buf.len() > MAX_TELNET_RX_BUF {
                        emit_log(
                            &event_tx,
                            &egui_ctx,
                            LogDirection::Sys,
                            "Telnet RX buffer limit exceeded; disconnecting.",
                        );
                        conn = None;
                        connected_host = None;
                        http_osd.reset();
                        pending_upnp_check = None;
                        upnp_error_station = None;
                        if let Some(r) = https_relay.take() {
                            r.stop();
                        }
                        let _ = event_tx.send(TelnetEvent::Disconnected(Some(
                            "Telnet RX buffer limit exceeded".to_string(),
                        )));
                    } else {
                        let mut state_changed = false;
                        while let Some(pos) = c.rx_buf.iter().position(|&b| b == b'\r') {
                            let frame: Vec<u8> = c.rx_buf.drain(..=pos).collect();
                            let trimmed_len = frame.len().saturating_sub(1);
                            let payload = &frame[..trimmed_len];
                            if !payload.is_empty() {
                                if !(http_osd.active && is_blank_nse_or_nsa_frame(payload)) {
                                    state.apply_raw_frame(payload);
                                    state_changed = true;
                                }
                                let printable = format_rx_for_log(payload);
                                if !printable.is_empty() {
                                    emit_log(&event_tx, &egui_ctx, LogDirection::Rx, printable);
                                }
                            }
                        }
                        if state_changed {
                            let _ = event_tx.send(TelnetEvent::StateUpdated(Box::new(state.clone())));
                            egui_ctx.request_repaint();
                        }
                    }
                }
                Err(ref e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {}
                Err(e) => {
                    emit_log(&event_tx, &egui_ctx, LogDirection::Sys, format!("Read error: {e}"));
                    conn = None;
                    connected_host = None;
                    http_osd.reset();
                    pending_upnp_check = None;
                    upnp_error_station = None;
                    if let Some(r) = https_relay.take() {
                        r.stop();
                    }
                    let _ = event_tx.send(TelnetEvent::Disconnected(Some(e.to_string())));
                }
            }
        } else {
            thread::sleep(Duration::from_millis(25));
        }
    }
}

/// Concise troubleshooting advice shown in Setup and Console when a network or HTTP error occurs.
pub fn troubleshooting_hint(err: &str) -> Option<&'static str> {
    let low = err.to_ascii_lowercase();
    if low.contains("10061") || low.contains("refused") {
        Some(
            "M-CR510 allows only 1 Telnet client at a time. Close other controller apps; if port 23 is stuck, set Setup -> Network -> Network Control -> Off on the receiver, enter Standby for 15s, then power On (or AC power-cycle).",
        )
    } else if low.contains("port 80")
        || low.contains("http read timed out")
        || low.contains("empty http response")
        || low.contains("invalid http response")
    {
        Some(
            "Receiver HTTP port 80 is unresponsive (OLED updates paused). Reboot its web server without unplugging: on the M-CR510 set Setup -> Network -> Network Control -> Off, enter Standby for 15s, then turn On (or AC power-cycle). You can also set Setup -> OSD POLL to OFF.",
        )
    } else if low.contains("10060") || low.contains("timed out") || low.contains("timeout") {
        Some(
            "Check the receiver IP (use Setup -> Scan LAN), verify PC and M-CR510 are on the same LAN, and ensure Setup -> Network -> Network Control is set to Always On for standby wake.",
        )
    } else if low.contains("dns")
        || low.contains("resolve")
        || low.contains("11001")
        || low.contains("10051")
        || low.contains("unreachable")
        || low.contains("address")
    {
        Some(
            "Could not reach the receiver host. Verify the IP address in Setup or use Scan LAN to rediscover your M-CR510.",
        )
    } else if low.contains("remote closed") || low.contains("closed") {
        Some(
            "Only 1 Telnet session is supported at a time; another controller app may have connected or the receiver entered low-power standby.",
        )
    } else {
        None
    }
}

/// Polls the M-CR510's HTTP/1.0 XML endpoints to refresh OSD text and Repeat/Shuffle modes.
///
/// Once HTTP OSD succeeds (`http_osd.active = true`), blank Telnet `NSE` frames are ignored so
/// empty Telnet echoes cannot overwrite active radio metadata. Falls back to Telnet `NSE` on manual
/// refreshes or command follow-ups after repeated HTTP failures.
#[allow(clippy::too_many_arguments)]
fn http_log_to_telnet(kind: HttpLogKind) -> LogDirection {
    match kind {
        HttpLogKind::Tx => LogDirection::Tx,
        HttpLogKind::Rx => LogDirection::Rx,
        HttpLogKind::Sys => LogDirection::Sys,
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_http_osd(
    host: &str,
    state: &mut ReceiverState,
    http_osd: &mut HttpOsdTracker,
    tx_queue: &mut VecDeque<String>,
    event_tx: &Sender<TelnetEvent>,
    egui_ctx: &eframe::egui::Context,
    manual: bool,
    allow_fallback: bool,
    fallback_nse_on_err: bool,
    upnp_error_station: Option<&str>,
) -> bool {
    let res = http_api::fetch_osd_with_log(host, allow_fallback, |kind, msg| {
        emit_log(event_tx, egui_ctx, http_log_to_telnet(kind), msg);
    });
    match res {
        Ok(osd) => {
            http_osd.active = true;
            http_osd.initial_done = true;
            http_osd.failures = 0;
            http_osd.hint_logged = false;
            let empty_after_upnp_err = upnp_error_station.is_some()
                && osd.lines[0].text.eq_ignore_ascii_case("Media Server")
                && osd.lines[1].text.contains("empty");
            let lines_changed = !empty_after_upnp_err && state.nse_lines != osd.lines;
            let rpt_changed = osd.repeat.is_some_and(|r| r != state.repeat);
            let shf_changed = osd.shuffle.is_some_and(|s| s != state.shuffle);
            if !empty_after_upnp_err {
                state.apply_osd_lines(osd.lines);
            }
            if let Some(r) = osd.repeat {
                state.repeat = r;
            }
            if let Some(s) = osd.shuffle {
                state.shuffle = s;
            }
            if lines_changed || rpt_changed || shf_changed {
                let _ = event_tx.send(TelnetEvent::StateUpdated(Box::new(state.clone())));
                egui_ctx.request_repaint();
            }
            true
        }
        Err(_) => {
            http_osd.failures = http_osd.failures.saturating_add(1);
            if http_osd.failures >= 2 {
                http_osd.active = false;
            }
            if !http_osd.hint_logged || manual {
                if let Some(hint) = troubleshooting_hint("port 80") {
                    emit_log(
                        event_tx,
                        egui_ctx,
                        LogDirection::Sys,
                        format!("Tip: {hint}"),
                    );
                }
                http_osd.hint_logged = true;
            }
            if (manual || (fallback_nse_on_err && http_osd.failures >= 2))
                && !tx_queue.iter().any(|q| q == "NSE")
            {
                if manual {
                    emit_log(
                        event_tx,
                        egui_ctx,
                        LogDirection::Sys,
                        "Falling back to Telnet NSE",
                    );
                }
                tx_queue.push_back("NSE".to_string());
            }
            false
        }
    }
}

/// Detects empty/whitespace-only Telnet `NSE`/`NSA` frames so they don't clobber rich HTTP OSD text.
fn is_blank_nse_or_nsa_frame(payload: &[u8]) -> bool {
    let mut start = 0;
    while start < payload.len() && payload[start] == b'\n' {
        start += 1;
    }
    let slice = &payload[start..];
    if slice.len() < 4
        || (&slice[0..3] != b"NSE" && &slice[0..3] != b"NSA")
        || !slice[3].is_ascii_digit()
    {
        return false;
    }
    let rest = if slice.len() > 4 && slice[4] < 0x20 {
        &slice[5..]
    } else {
        &slice[4..]
    };
    let clean_len = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    rest[..clean_len]
        .iter()
        .all(|&b| b == b' ' || b == b'\t' || b == b'\r' || b == b'\n')
}

/// Opens a TCP connection to the receiver's Telnet port with short non-stalling read/write timeouts.
fn connect_tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let target = format!("{}:{port}", host.trim());
    let addrs: Vec<SocketAddr> = target
        .to_socket_addrs()
        .map_err(|e| format!("DNS/address error: {e}"))?
        .collect();
    let addr = addrs
        .first()
        .copied()
        .ok_or_else(|| "No IP address resolved".to_string())?;
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(4))
        .map_err(|e| format!("{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(35)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

fn format_rx_for_log(payload: &[u8]) -> String {
    let mut start = 0;
    while start < payload.len() && payload[start] == b'\n' {
        start += 1;
    }
    let slice = &payload[start..];
    if slice.len() >= 5
        && (&slice[0..3] == b"NSE" || &slice[0..3] == b"NSA")
        && slice[3].is_ascii_digit()
        && slice[4] < 0x20
    {
        let prefix = String::from_utf8_lossy(&slice[0..4]);
        let flag = slice[4];
        let text_slice = &slice[5..];
        let clean_len = text_slice
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(text_slice.len());
        let text = String::from_utf8_lossy(&text_slice[..clean_len]).trim_end().to_string();
        return format!("{prefix} [0x{flag:02X}] {text}");
    }
    String::from_utf8_lossy(slice).trim().to_string()
}

fn is_fv_recall_cmd(cmd: &str) -> bool {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix("FV ") {
        let r = rest.trim();
        return r.len() == 2 && r.as_bytes()[0].is_ascii_digit() && r.as_bytes()[1].is_ascii_digit();
    }
    c.len() == 4
        && c.starts_with("FV")
        && c.as_bytes()[2].is_ascii_digit()
        && c.as_bytes()[3].is_ascii_digit()
}

/// Returns `true` for sources that maintain an HTTP OSD screen (`Internet Radio`, `Music Server`, etc.).
fn input_supports_http_osd(input: Option<&InputSource>) -> bool {
    matches!(
        input,
        None | Some(InputSource::InternetRadio)
            | Some(InputSource::MusicServer)
            | Some(InputSource::Spotify)
            | Some(InputSource::AirPlay)
            | Some(InputSource::UsbFront)
            | Some(InputSource::UsbRear)
            | Some(InputSource::Favorites)
    )
}

/// Computes the periodic HTTP OSD poll interval based on user setting, window focus, and failure backoff.
fn effective_osd_poll_interval(
    base_secs: u64,
    activity: WindowActivity,
    consecutive_failures: u32,
) -> Option<Duration> {
    if base_secs == 0 {
        return None;
    }
    let base = match activity {
        WindowActivity::Focused => base_secs,
        WindowActivity::Background => base_secs.saturating_mul(3).max(30),
        WindowActivity::Minimized => return None,
    };
    let shift = consecutive_failures.min(MAX_HTTP_OSD_BACKOFF_SHIFT);
    let secs = base.saturating_mul(1u64 << shift).min(OSD_BACKOFF_MAX_SECS);
    Some(Duration::from_secs(secs))
}

/// Merges a scheduled OSD refresh within [`OSD_COALESCE_WINDOW`] and caps queued refreshes at 2.
fn schedule_osd_refresh(pending: &mut Vec<Instant>, when: Instant) {
    if let Some(existing) = pending.iter_mut().find(|&&mut t| {
        let diff = if t >= when {
            t.duration_since(when)
        } else {
            when.duration_since(t)
        };
        diff <= OSD_COALESCE_WINDOW
    }) {
        if when > *existing {
            *existing = when;
        }
        pending.sort();
        return;
    }
    pending.push(when);
    pending.sort();
    while pending.len() > 2 {
        pending.remove(1);
    }
}

/// Returns the single follow-up HTTP OSD delay after transmitting a navigation or source-switch command.
fn osd_followup_delay(cmd: &str, input_map: &InputCodeMap) -> Option<Duration> {
    let c = cmd.trim();
    if c.starts_with("SI") && c != "SI?" {
        let src = InputSource::from_wire_code(&c[2..], input_map);
        return if input_supports_http_osd(Some(&src)) {
            Some(Duration::from_millis(1200))
        } else {
            None
        };
    }
    if is_fv_recall_cmd(c) {
        return Some(Duration::from_millis(1500));
    }
    if matches!(
        c,
        "NS90"
            | "NS91"
            | "NS92"
            | "NS93"
            | "NS94"
            | "NS9A"
            | "NS9B"
            | "NS9C"
            | "NS9D"
            | "NS9E"
            | "NS9F"
            | "NS9G"
            | "NS9X"
            | "NS9Y"
    ) {
        Some(Duration::from_millis(650))
    } else {
        None
    }
}

fn emit_log(
    tx: &Sender<TelnetEvent>,
    ctx: &eframe::egui::Context,
    direction: LogDirection,
    text: impl Into<String>,
) {
    let entry = LogEntry {
        timestamp: current_hms(),
        direction,
        text: text.into(),
    };
    let _ = tx.send(TelnetEvent::Log(entry));
    ctx.request_repaint();
}

fn current_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let h = (secs / 3600) % 24;
    let m = (secs / 60) % 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn tcp_cr_framing_round_trip() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 256];
            let n = sock.read(&mut buf).expect("read cmd");
            let got = String::from_utf8_lossy(&buf[..n]).to_string();
            assert_eq!(got, "PW?\r");
            sock.write_all(b"PWON\rMV31\rSIIRADIO\r").expect("write replies");
            sock.flush().unwrap();
        });

        let mut client = connect_tcp("127.0.0.1", addr.port()).expect("connect");
        client.write_all(b"PW?\r").unwrap();
        client.flush().unwrap();

        let mut rx_buf = Vec::new();
        let mut tmp = [0u8; 64];
        let mut state = ReceiverState::default();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && state.input.is_none() {
            if let Ok(n) = client.read(&mut tmp) {
                if n == 0 {
                    break;
                }
                rx_buf.extend_from_slice(&tmp[..n]);
                while let Some(pos) = rx_buf.iter().position(|&b| b == b'\r') {
                    let frame: Vec<u8> = rx_buf.drain(..=pos).collect();
                    state.apply_raw_frame(&frame[..frame.len() - 1]);
                }
            }
        }

        server.join().unwrap();
        assert_eq!(state.power, PowerState::On);
        assert_eq!(state.volume, 31.0);
        assert_eq!(state.input, Some(InputSource::InternetRadio));
    }

    #[test]
    fn poll_interval_respects_off_minimized_background_and_backoff() {
        assert_eq!(
            effective_osd_poll_interval(0, WindowActivity::Focused, 0),
            None
        );
        assert_eq!(
            effective_osd_poll_interval(15, WindowActivity::Minimized, 0),
            None
        );
        assert_eq!(
            effective_osd_poll_interval(15, WindowActivity::Focused, 0),
            Some(Duration::from_secs(15))
        );
        assert_eq!(
            effective_osd_poll_interval(15, WindowActivity::Background, 0),
            Some(Duration::from_secs(45))
        );
        assert_eq!(
            effective_osd_poll_interval(5, WindowActivity::Background, 0),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            effective_osd_poll_interval(15, WindowActivity::Focused, 1),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            effective_osd_poll_interval(15, WindowActivity::Focused, 2),
            Some(Duration::from_secs(60))
        );
        assert_eq!(
            effective_osd_poll_interval(15, WindowActivity::Focused, 3),
            Some(Duration::from_secs(120))
        );
        assert_eq!(
            effective_osd_poll_interval(30, WindowActivity::Background, 2),
            Some(Duration::from_secs(120))
        );
    }

    #[test]
    fn coalesces_nearby_osd_refreshes_and_caps_at_two() {
        let base = Instant::now();
        let mut pending = Vec::new();
        schedule_osd_refresh(&mut pending, base + Duration::from_millis(400));
        schedule_osd_refresh(&mut pending, base + Duration::from_millis(800));
        schedule_osd_refresh(&mut pending, base + Duration::from_millis(1200));
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending[0].duration_since(base),
            Duration::from_millis(1200)
        );

        schedule_osd_refresh(&mut pending, base + Duration::from_millis(3000));
        schedule_osd_refresh(&mut pending, base + Duration::from_millis(5000));
        assert_eq!(pending.len(), 2);
        assert_eq!(
            pending[0].duration_since(base),
            Duration::from_millis(1200)
        );
        assert_eq!(
            pending[1].duration_since(base),
            Duration::from_millis(5000)
        );
    }

    #[test]
    fn skips_osd_followup_on_non_network_inputs() {
        let map = InputCodeMap::default();
        assert_eq!(osd_followup_delay("SI?", &map), None);
        assert_eq!(osd_followup_delay("SIDIGITALIN", &map), None);
        assert_eq!(osd_followup_delay("SIAUXD", &map), None);
        assert_eq!(osd_followup_delay("SIAUXA", &map), None);
        assert_eq!(osd_followup_delay("SIANALOGIN", &map), None);
        assert_eq!(
            osd_followup_delay("SIIRADIO", &map),
            Some(Duration::from_millis(1200))
        );
        assert_eq!(
            osd_followup_delay("FV 01", &map),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(
            osd_followup_delay("NS90", &map),
            Some(Duration::from_millis(650))
        );
        assert!(!input_supports_http_osd(Some(&InputSource::OpticalIn)));
        assert!(!input_supports_http_osd(Some(&InputSource::AnalogIn)));
        assert!(input_supports_http_osd(Some(&InputSource::InternetRadio)));
    }

    #[test]
    fn troubleshooting_hints_cover_common_failures() {
        let h_10061 = troubleshooting_hint("No connection could be made (os error 10061)").unwrap();
        assert!(h_10061.contains("Network Control"));
        assert!(h_10061.contains("1 Telnet client"));

        let h_http = troubleshooting_hint("HTTP read timed out — receiver port 80 web server did not respond").unwrap();
        assert!(h_http.contains("port 80"));
        assert!(h_http.contains("OSD POLL"));

        let h_10060 = troubleshooting_hint("A connection attempt failed (os error 10060)").unwrap();
        assert!(h_10060.contains("Scan LAN"));

        let h_dns = troubleshooting_hint("DNS/address error: failed to lookup address information").unwrap();
        assert!(h_dns.contains("IP address"));

        let h_closed = troubleshooting_hint("Remote closed connection").unwrap();
        assert!(h_closed.contains("1 Telnet session"));

        assert_eq!(troubleshooting_hint("some unrelated unexpected error"), None);
    }
}
