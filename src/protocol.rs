//! Marantz M-CR510 serial/Telnet wire protocol parser, state model, and command formatters.
//!
//! All Telnet commands and asynchronous status events on TCP port `23` are ASCII frames terminated
//! by `'\r'` (with optional `'\n'` noise on some responses). Exceptions are `NSE0..NSE8` /
//! `NSA0..NSA8` OSD lines, which can carry a leading BridgeCo binary attribute byte (`< 0x20`)
//! right after the line digit, followed by UTF-8 text.

use serde::{Deserialize, Serialize};

/// Mains/standby power state reported by `PWON` / `PWSTANDBY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerState {
    #[default]
    Unknown,
    On,
    Standby,
}

/// Logical receiver input sources supported by the M-CR510.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum InputSource {
    InternetRadio,
    MusicServer,
    Spotify,
    AirPlay,
    UsbFront,
    UsbRear,
    OpticalIn,
    AnalogIn,
    Favorites,
    Other(String),
}

impl InputSource {
    /// Returns the fixed 9-item input matrix displayed on the Sources tab.
    pub fn all_standard() -> &'static [InputSource] {
        &[
            InputSource::InternetRadio,
            InputSource::MusicServer,
            InputSource::Spotify,
            InputSource::AirPlay,
            InputSource::UsbFront,
            InputSource::UsbRear,
            InputSource::OpticalIn,
            InputSource::AnalogIn,
            InputSource::Favorites,
        ]
    }

    pub fn label(&self) -> &str {
        match self {
            InputSource::InternetRadio => "Internet Radio",
            InputSource::MusicServer => "Music Server",
            InputSource::Spotify => "Spotify",
            InputSource::AirPlay => "AirPlay",
            InputSource::UsbFront => "USB Front",
            InputSource::UsbRear => "USB Rear",
            InputSource::OpticalIn => "Optical In",
            InputSource::AnalogIn => "Analog In",
            InputSource::Favorites => "Favorites",
            InputSource::Other(s) => s.as_str(),
        }
    }

    pub fn sublabel(&self) -> &'static str {
        match self {
            InputSource::InternetRadio => "vTuner / Web",
            InputSource::MusicServer => "DLNA / UPnP",
            InputSource::Spotify => "Connect",
            InputSource::AirPlay => "Apple Audio",
            InputSource::UsbFront => "Front Panel",
            InputSource::UsbRear => "Rear Panel",
            InputSource::OpticalIn => "Toslink Digital",
            InputSource::AnalogIn => "RCA Stereo",
            InputSource::Favorites => "Saved Presets",
            InputSource::Other(_) => "Custom SI",
        }
    }

    /// Formats the `SI<CODE>` Telnet command using user-overridable aliases and strips CR/LF to prevent command injection.
    pub fn to_wire_command(&self, map: &InputCodeMap) -> String {
        let code = match self {
            InputSource::InternetRadio => &map.internet_radio,
            InputSource::MusicServer => &map.music_server,
            InputSource::Spotify => &map.spotify,
            InputSource::AirPlay => &map.airplay,
            InputSource::UsbFront => &map.usb_front,
            InputSource::UsbRear => &map.usb_rear,
            InputSource::OpticalIn => &map.optical_in,
            InputSource::AnalogIn => &map.analog_in,
            InputSource::Favorites => &map.favorites,
            InputSource::Other(s) => s,
        };
        let clean: String = code
            .trim()
            .chars()
            .filter(|&c| c != '\r' && c != '\n')
            .collect();
        format!("SI{clean}")
    }

    /// Parses a wire `SI...` suffix (matching both custom user aliases and known firmware synonyms).
    pub fn from_wire_code(raw: &str, map: &InputCodeMap) -> Self {
        let norm = raw.trim().to_ascii_uppercase();
        if norm == map.internet_radio.trim().to_ascii_uppercase()
            || matches!(norm.as_str(), "IRADIO" | "INTERNET RADIO" | "NET/USB")
        {
            return InputSource::InternetRadio;
        }
        if norm == map.music_server.trim().to_ascii_uppercase()
            || matches!(norm.as_str(), "SERVER" | "NET" | "MPLAY")
        {
            return InputSource::MusicServer;
        }
        if norm == map.spotify.trim().to_ascii_uppercase() || norm == "SPOTIFY" {
            return InputSource::Spotify;
        }
        if norm == map.airplay.trim().to_ascii_uppercase() || norm == "AIRPLAY" {
            return InputSource::AirPlay;
        }
        if norm == map.usb_front.trim().to_ascii_uppercase()
            || matches!(norm.as_str(), "USB" | "USB/IPOD" | "USBF" | "IPOD")
        {
            return InputSource::UsbFront;
        }
        if norm == map.usb_rear.trim().to_ascii_uppercase()
            || matches!(norm.as_str(), "USBR" | "USB2" | "USB REAR")
        {
            return InputSource::UsbRear;
        }
        if norm == map.optical_in.trim().to_ascii_uppercase()
            || matches!(
                norm.as_str(),
                "DIGITALIN" | "AUXD" | "OPTICALIN" | "OPT" | "OPTICAL" | "DIGITAL IN"
            )
        {
            return InputSource::OpticalIn;
        }
        if norm == map.analog_in.trim().to_ascii_uppercase()
            || matches!(
                norm.as_str(),
                "AUXA" | "ANALOGIN" | "ANALOG" | "AUX1" | "AUX" | "ANALOG IN"
            )
        {
            return InputSource::AnalogIn;
        }
        if norm == map.favorites.trim().to_ascii_uppercase() || norm == "FAVORITES" {
            return InputSource::Favorites;
        }
        InputSource::Other(raw.trim().to_string())
    }
}

/// User-configurable `SI` command parameters in case a regional M-CR510 firmware expects an alias.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputCodeMap {
    pub internet_radio: String,
    pub music_server: String,
    pub spotify: String,
    pub airplay: String,
    pub usb_front: String,
    pub usb_rear: String,
    pub optical_in: String,
    pub analog_in: String,
    pub favorites: String,
}

impl Default for InputCodeMap {
    fn default() -> Self {
        Self {
            internet_radio: "IRADIO".to_string(),
            music_server: "SERVER".to_string(),
            spotify: "SPOTIFY".to_string(),
            airplay: "AIRPLAY".to_string(),
            usb_front: "USB".to_string(),
            usb_rear: "USBR".to_string(),
            optical_in: "DIGITALIN".to_string(),
            analog_in: "AUXA".to_string(),
            favorites: "FAVORITES".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimmerMode {
    Bright,
    Dim,
    Dark,
    Off,
}

impl DimmerMode {
    pub fn all() -> &'static [DimmerMode] {
        &[
            DimmerMode::Bright,
            DimmerMode::Dim,
            DimmerMode::Dark,
            DimmerMode::Off,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            DimmerMode::Bright => "Bright",
            DimmerMode::Dim => "Dim",
            DimmerMode::Dark => "Dark",
            DimmerMode::Off => "Off",
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            DimmerMode::Bright => "DIM BRI",
            DimmerMode::Dim => "DIM DIM",
            DimmerMode::Dark => "DIM DAR",
            DimmerMode::Off => "DIM OFF",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IlluminationColor {
    White,
    Blue,
    Green,
    Orange,
    Off,
}

impl IlluminationColor {
    pub fn all() -> &'static [IlluminationColor] {
        &[
            IlluminationColor::White,
            IlluminationColor::Blue,
            IlluminationColor::Green,
            IlluminationColor::Orange,
            IlluminationColor::Off,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            IlluminationColor::White => "White",
            IlluminationColor::Blue => "Blue",
            IlluminationColor::Green => "Green",
            IlluminationColor::Orange => "Orange",
            IlluminationColor::Off => "Off",
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            IlluminationColor::White => "IL WHITE",
            IlluminationColor::Blue => "IL BLUE",
            IlluminationColor::Green => "IL GREEN",
            IlluminationColor::Orange => "IL ORANGE",
            IlluminationColor::Off => "IL OFF",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpeakerResponse {
    #[default]
    Off,
    Mode1,
    Mode2,
    Mode3,
    Mode4,
    Mode5,
}

impl SpeakerResponse {
    pub fn all() -> &'static [SpeakerResponse] {
        &[
            SpeakerResponse::Off,
            SpeakerResponse::Mode1,
            SpeakerResponse::Mode2,
            SpeakerResponse::Mode3,
            SpeakerResponse::Mode4,
            SpeakerResponse::Mode5,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            SpeakerResponse::Off => "Off",
            SpeakerResponse::Mode1 => "1",
            SpeakerResponse::Mode2 => "2",
            SpeakerResponse::Mode3 => "3",
            SpeakerResponse::Mode4 => "4",
            SpeakerResponse::Mode5 => "5",
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            SpeakerResponse::Off => "PSSP OFF",
            SpeakerResponse::Mode1 => "PSSP 1",
            SpeakerResponse::Mode2 => "PSSP 2",
            SpeakerResponse::Mode3 => "PSSP 3",
            SpeakerResponse::Mode4 => "PSSP 4",
            SpeakerResponse::Mode5 => "PSSP 5",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    One,
    All,
}

impl RepeatMode {
    pub fn label(self) -> &'static str {
        match self {
            RepeatMode::Off => "RPT OFF",
            RepeatMode::One => "RPT 1",
            RepeatMode::All => "RPT ALL",
        }
    }

    pub fn next(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::One,
            RepeatMode::One => RepeatMode::All,
            RepeatMode::All => RepeatMode::Off,
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            RepeatMode::Off => "NS9J",
            RepeatMode::One => "NS9H",
            RepeatMode::All => "NS9I",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShuffleMode {
    #[default]
    Off,
    On,
}

impl ShuffleMode {
    pub fn label(self) -> &'static str {
        match self {
            ShuffleMode::Off => "SHF OFF",
            ShuffleMode::On => "SHF ON",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            ShuffleMode::Off => ShuffleMode::On,
            ShuffleMode::On => ShuffleMode::Off,
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            ShuffleMode::Off => "NS9M",
            ShuffleMode::On => "NS9K",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavCommand {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Play,
    Pause,
    Stop,
    Next,
    Prev,
    FastForward,
    Rewind,
    PageUp,
    PageDown,
}

impl NavCommand {
    pub fn command(self) -> &'static str {
        match self {
            NavCommand::Up => "NS90",
            NavCommand::Down => "NS91",
            NavCommand::Left => "NS92",
            NavCommand::Right => "NS93",
            NavCommand::Enter => "NS94",
            NavCommand::Play => "NS9A",
            NavCommand::Pause => "NS9B",
            NavCommand::Stop => "NS9C",
            NavCommand::Next => "NS9D",
            NavCommand::Prev => "NS9E",
            NavCommand::FastForward => "NS9F",
            NavCommand::Rewind => "NS9G",
            NavCommand::PageUp => "NS9X",
            NavCommand::PageDown => "NS9Y",
        }
    }
}

/// Parsed line from an `NSE0..NSE8` / `NSA0..NSA8` Telnet frame or HTTP XML OSD snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NseLine {
    /// Decoded UTF-8 display text (XML/HTML entities and mojibake repaired).
    pub text: String,
    /// True when the receiver's active selection cursor rests on this line.
    pub is_cursor: bool,
    /// True for playable items (`*` prefix in the OSD browser).
    pub is_playable: bool,
    /// True for navigable folders (`+` prefix in the OSD browser).
    pub is_directory: bool,
    /// True when the BridgeCo Picture flag (`0x80`) is set on the item.
    pub has_picture: bool,
}

/// Alarm/schedule payload for M-CR510 `TSONCE` and `TSEVERY` timers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimerSchedule {
    pub enabled: bool,
    pub start_hour: u8,
    pub start_min: u8,
    pub stop_hour: u8,
    pub stop_min: u8,
    pub source_code: String,
    pub preset: u8,
}

impl Default for TimerSchedule {
    fn default() -> Self {
        Self {
            enabled: false,
            start_hour: 7,
            start_min: 0,
            stop_hour: 8,
            stop_min: 0,
            source_code: "FV".to_string(),
            preset: 1,
        }
    }
}

impl TimerSchedule {
    pub fn timer_sources() -> &'static [(&'static str, &'static str, bool)] {
        &[
            ("FV", "Favorites", true),
            ("IR", "Internet Radio", true),
            ("SR", "Music Server", false),
            ("US", "USB", false),
            ("DI", "Optical In", false),
            ("AU", "Analog In", false),
        ]
    }

    pub fn format_command(&self, prefix: &str) -> String {
        let needs_preset = matches!(self.source_code.as_str(), "FV" | "IR");
        if needs_preset {
            format!(
                "{} P{:02}{:02}-P{:02}{:02} {}{:02}",
                prefix,
                self.start_hour.min(23),
                self.start_min.min(59),
                self.stop_hour.min(23),
                self.stop_min.min(59),
                self.source_code,
                self.preset.clamp(1, 50)
            )
        } else {
            format!(
                "{} P{:02}{:02}-P{:02}{:02} {}",
                prefix,
                self.start_hour.min(23),
                self.start_min.min(59),
                self.stop_hour.min(23),
                self.stop_min.min(59),
                self.source_code
            )
        }
    }
}

/// Complete live snapshot of the M-CR510 state reconstructed from Telnet and HTTP telemetry.
#[derive(Debug, Clone)]
pub struct ReceiverState {
    pub power: PowerState,
    pub volume: f32,
    pub max_volume: f32,
    pub muted: bool,
    pub input: Option<InputSource>,
    pub source_direct: bool,
    pub dbb: bool,
    pub bass_db: i8,
    pub treble_db: i8,
    pub balance: i8,
    pub speaker_response: SpeakerResponse,
    pub dimmer: Option<DimmerMode>,
    pub illumination: Option<IlluminationColor>,
    pub sleep_minutes: Option<u16>,
    pub repeat: RepeatMode,
    pub shuffle: ShuffleMode,
    pub nse_lines: [NseLine; 9],
    pub favorites: Vec<Option<String>>,
    pub timer_once: TimerSchedule,
    pub timer_every: TimerSchedule,
    pub clock_display: Option<String>,
    pub last_raw_rx: String,
    pub input_map: InputCodeMap,
}

impl Default for ReceiverState {
    fn default() -> Self {
        Self {
            power: PowerState::Unknown,
            volume: 20.0,
            max_volume: 60.0,
            muted: false,
            input: None,
            source_direct: false,
            dbb: false,
            bass_db: 0,
            treble_db: 0,
            balance: 0,
            speaker_response: SpeakerResponse::Off,
            dimmer: None,
            illumination: None,
            sleep_minutes: None,
            repeat: RepeatMode::Off,
            shuffle: ShuffleMode::Off,
            nse_lines: std::array::from_fn(|_| NseLine::default()),
            favorites: vec![None; 50],
            timer_once: TimerSchedule::default(),
            timer_every: TimerSchedule::default(),
            clock_display: None,
            last_raw_rx: String::new(),
            input_map: InputCodeMap::default(),
        }
    }
}

impl ReceiverState {
    /// Returns `true` if at least one of the 9 OSD lines holds non-empty text.
    pub fn has_any_osd_text(&self) -> bool {
        self.nse_lines.iter().any(|l| !l.text.is_empty())
    }

    /// Replaces the current 9-line OSD table (typically from a cleaner HTTP XML poll).
    pub fn apply_osd_lines(&mut self, lines: [NseLine; 9]) {
        self.nse_lines = lines;
    }

    /// Parses one raw CR-delimited Telnet payload (`'\r'` already stripped) and updates receiver state.
    pub fn apply_raw_frame(&mut self, raw: &[u8]) {
        // Strip leading CR/LF bytes
        let mut start = 0;
        let mut end = raw.len();
        while start < end && matches!(raw[start], b'\r' | b'\n') {
            start += 1;
        }
        // Preserve byte 4 if it is a BridgeCo binary flag byte (0x0A) on NSE0..8 / NSA0..8
        let is_nse_prefix = end >= start + 4
            && (&raw[start..start + 3] == b"NSE" || &raw[start..start + 3] == b"NSA")
            && raw[start + 3].is_ascii_digit();
        while end > start
            && (raw[end - 1] == b'\r'
                || (raw[end - 1] == b'\n' && !(is_nse_prefix && end == start + 5)))
        {
            end -= 1;
        }
        let slice = &raw[start..end];
        if slice.is_empty() {
            return;
        }

        // Handle binary/text NSE0..NSE8 and NSA0..NSA8 before lossy string conversion
        if slice.len() >= 4
            && (&slice[0..3] == b"NSE" || &slice[0..3] == b"NSA")
            && slice[3].is_ascii_digit()
        {
            let idx = (slice[3] - b'0') as usize;
            if idx <= 8 {
                let line = parse_nse_line(idx, slice);
                self.last_raw_rx = format!("{}{}: {}", String::from_utf8_lossy(&slice[0..3]), idx, line.text);
                self.nse_lines[idx] = line;
                return;
            }
        }

        let msg = String::from_utf8_lossy(slice).trim().to_string();
        if msg.is_empty() {
            return;
        }
        self.last_raw_rx = msg.clone();

        // Power
        if msg == "PWON" {
            self.power = PowerState::On;
            return;
        }
        if msg == "PWSTANDBY" {
            self.power = PowerState::Standby;
            return;
        }

        // Volume & Max Volume
        if let Some(rest) = msg.strip_prefix("MVMAX ") {
            if let Some(v) = parse_volume_token(rest) {
                self.max_volume = v.max(10.0);
            }
            return;
        }
        if let Some(rest) = msg.strip_prefix("MV")
            && !rest.starts_with("MAX")
            && rest.chars().all(|c| c.is_ascii_digit())
            && !rest.is_empty()
        {
            if let Some(v) = parse_volume_token(rest) {
                self.volume = v.clamp(0.0, self.max_volume.max(60.0));
            }
            return;
        }

        // Mute
        if msg == "MUON" {
            self.muted = true;
            return;
        }
        if msg == "MUOFF" {
            self.muted = false;
            return;
        }

        // Input Source (skip internal SI... parameter replies if any weird prefix)
        if let Some(rest) = msg.strip_prefix("SI") {
            let src = InputSource::from_wire_code(rest, &self.input_map);
            self.input = Some(src);
            return;
        }

        // Parameter Sound (PS...)
        if let Some(rest) = msg.strip_prefix("PSSDI ") {
            match rest.trim() {
                "ON" => self.source_direct = true,
                "OFF" => self.source_direct = false,
                _ => {}
            }
            return;
        }
        if let Some(rest) = msg.strip_prefix("PSSDB ").or_else(|| msg.strip_prefix("PSDBB ")) {
            match rest.trim() {
                "ON" => self.dbb = true,
                "OFF" => self.dbb = false,
                _ => {}
            }
            return;
        }
        if let Some(rest) = msg.strip_prefix("PSBAS ") {
            if let Ok(raw_val) = rest.trim().parse::<i32>() {
                self.bass_db = (raw_val - 50).clamp(-10, 10) as i8;
            }
            return;
        }
        if let Some(rest) = msg.strip_prefix("PSTRE ") {
            if let Ok(raw_val) = rest.trim().parse::<i32>() {
                self.treble_db = (raw_val - 50).clamp(-10, 10) as i8;
            }
            return;
        }
        if let Some(rest) = msg.strip_prefix("PSBAL ") {
            if let Ok(raw_val) = rest.trim().parse::<i32>() {
                self.balance = (raw_val - 50).clamp(-6, 6) as i8;
            }
            return;
        }
        if let Some(rest) = msg.strip_prefix("PSSP ") {
            self.speaker_response = match rest.trim() {
                "OFF" => SpeakerResponse::Off,
                "1" | "01" => SpeakerResponse::Mode1,
                "2" | "02" => SpeakerResponse::Mode2,
                "3" | "03" => SpeakerResponse::Mode3,
                "4" | "04" => SpeakerResponse::Mode4,
                "5" | "05" => SpeakerResponse::Mode5,
                _ => self.speaker_response,
            };
            return;
        }

        // Dimmer
        if let Some(rest) = msg.strip_prefix("DIM ") {
            self.dimmer = match rest.trim() {
                "BRI" => Some(DimmerMode::Bright),
                "DIM" => Some(DimmerMode::Dim),
                "DAR" => Some(DimmerMode::Dark),
                "OFF" => Some(DimmerMode::Off),
                _ => self.dimmer,
            };
            return;
        }

        // Front Illumination
        if let Some(rest) = msg.strip_prefix("IL ") {
            self.illumination = match rest.trim().to_ascii_uppercase().as_str() {
                "WHITE" => Some(IlluminationColor::White),
                "BLUE" => Some(IlluminationColor::Blue),
                "GREEN" => Some(IlluminationColor::Green),
                "ORANGE" => Some(IlluminationColor::Orange),
                "OFF" => Some(IlluminationColor::Off),
                _ => self.illumination,
            };
            return;
        }

        // Sleep Timer
        if msg == "SLPOFF" || msg == "SLP OFF" {
            self.sleep_minutes = None;
            return;
        }
        if let Some(rest) = msg.strip_prefix("SLP")
            && let Ok(mins) = rest.trim().parse::<u16>()
        {
            self.sleep_minutes = if mins == 0 { None } else { Some(mins) };
            return;
        }

        // Repeat / Shuffle echoes if firmware sends NS9H..NS9M
        match msg.as_str() {
            "NS9H" => {
                self.repeat = RepeatMode::One;
                return;
            }
            "NS9I" => {
                self.repeat = RepeatMode::All;
                return;
            }
            "NS9J" => {
                self.repeat = RepeatMode::Off;
                return;
            }
            "NS9K" => {
                self.shuffle = ShuffleMode::On;
                return;
            }
            "NS9M" => {
                self.shuffle = ShuffleMode::Off;
                return;
            }
            _ => {}
        }

        // Favorites list responses: e.g. "FV01 00 Classic FM" or "FV18"
        if let Some(rest) = msg.strip_prefix("FV")
            && rest.len() >= 2
            && rest.as_bytes()[0].is_ascii_digit()
            && rest.as_bytes()[1].is_ascii_digit()
            && let Ok(slot) = rest[0..2].parse::<usize>()
            && (1..=50).contains(&slot)
        {
            let mut body = rest[2..].trim_start();
            if body.len() >= 3
                && body.as_bytes()[0].is_ascii_digit()
                && body.as_bytes()[1].is_ascii_digit()
                && body.as_bytes()[2] == b' '
            {
                body = &body[3..];
            }
            let decoded_name = crate::http_api::decode_receiver_text(body.trim());
            let name = decoded_name.trim();
            self.favorites[slot - 1] = if name.is_empty() {
                None
            } else {
                Some(name.to_string())
            };
            return;
        }

        // Timers: TOON/TOOFF (and "TOOFF OFF"), TEON/TEOFF, TSONCE ..., TSEVERY ...
        match msg.as_str() {
            "TOON" => {
                self.timer_once.enabled = true;
                return;
            }
            "TOOFF" => {
                self.timer_once.enabled = false;
                return;
            }
            "TEON" => {
                self.timer_every.enabled = true;
                return;
            }
            "TEOFF" => {
                self.timer_every.enabled = false;
                return;
            }
            _ => {}
        }
        if msg.starts_with("TOON ") || msg.starts_with("TOOFF ") {
            let mut parts = msg.split_whitespace();
            if let Some(first) = parts.next() {
                self.timer_once.enabled = first == "TOON";
            }
            if let Some(second) = parts.next() {
                if second == "ON" {
                    self.timer_every.enabled = true;
                } else if second == "OFF" {
                    self.timer_every.enabled = false;
                }
            }
            return;
        }

        if let Some(rest) = msg.strip_prefix("TSONCE ") {
            parse_timer_payload(rest, &mut self.timer_once);
            return;
        }
        if let Some(rest) = msg.strip_prefix("TSEVERY ") {
            parse_timer_payload(rest, &mut self.timer_every);
            return;
        }

        // Clock response (e.g. CLK1635)
        if let Some(rest) = msg.strip_prefix("CLK") {
            let trimmed = rest.trim();
            if trimmed.len() == 4 && trimmed.chars().all(|c| c.is_ascii_digit()) {
                self.clock_display = Some(format!("{}:{}", &trimmed[0..2], &trimmed[2..4]));
            } else if !trimmed.is_empty() && trimmed != "?" {
                self.clock_display = Some(trimmed.to_string());
            }
        }
    }
}

/// Parses Marantz volume integers: 2 digits = whole dB step (`34` -> `34.0`), 3 digits = half-step (`345` -> `34.5`).
fn parse_volume_token(token: &str) -> Option<f32> {
    let digits: String = token
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.len() == 2 {
        digits.parse::<u16>().ok().map(|v| v as f32)
    } else if digits.len() == 3 {
        digits.parse::<u16>().ok().map(|v| v as f32 / 10.0)
    } else if !digits.is_empty() {
        digits.parse::<u16>().ok().map(|v| v as f32)
    } else {
        None
    }
}

/// Decodes a single `NSE<d>` / `NSA<d>` BridgeCo frame including its optional `< 0x20` flag byte.
fn parse_nse_line(idx: usize, slice: &[u8]) -> NseLine {
    // Format: "NSE"/"NSA" + digit + [optional binary flag byte < 0x20] + UTF-8 text + optional \0 padding
    let (flag, text_bytes) = if slice.len() > 4 && slice[4] < 0x20 {
        (Some(slice[4]), &slice[5..])
    } else {
        (None, &slice[4..])
    };
    let _ = idx;

    let clean_len = text_bytes
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(text_bytes.len());
    let raw_text = String::from_utf8_lossy(&text_bytes[..clean_len]);
    let decoded = crate::http_api::decode_receiver_text(&raw_text);
    let text = if flag.is_some() {
        decoded.trim_end().to_string()
    } else {
        decoded.trim().to_string()
    };

    if let Some(f) = flag {
        NseLine {
            text,
            is_cursor: (f & 0x18) != 0,
            is_playable: (f & 0x02) != 0,
            is_directory: (f & 0x01) != 0,
            has_picture: (f & 0x80) != 0,
        }
    } else {
        NseLine {
            text,
            ..Default::default()
        }
    }
}

/// Parses `P0700-P0830 FV01` or `P0700-P0830 AU` schedule strings into `TimerSchedule`.
fn parse_timer_payload(rest: &str, target: &mut TimerSchedule) {
    // Expected: P0700-P0830 FV01 or P0700-P0830 AU
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if let Some(time_part) = parts.first()
        && let Some((start_s, stop_s)) = time_part.split_once('-')
    {
        let start_digits: String = start_s.chars().filter(|c| c.is_ascii_digit()).collect();
        let stop_digits: String = stop_s.chars().filter(|c| c.is_ascii_digit()).collect();
        if start_digits.len() == 4
            && let (Ok(sh), Ok(sm)) = (
                start_digits[0..2].parse::<u8>(),
                start_digits[2..4].parse::<u8>(),
            )
        {
            target.start_hour = sh.min(23);
            target.start_min = sm.min(59);
        }
        if stop_digits.len() == 4
            && let (Ok(eh), Ok(em)) = (
                stop_digits[0..2].parse::<u8>(),
                stop_digits[2..4].parse::<u8>(),
            )
        {
            target.stop_hour = eh.min(23);
            target.stop_min = em.min(59);
        }
    }
    if let Some(src_part) = parts.get(1) {
        let s = src_part.trim();
        if s.len() >= 2 {
            target.source_code = s[0..2].to_ascii_uppercase();
            if s.len() > 2
                && let Ok(p) = s[2..].parse::<u8>()
            {
                target.preset = p.clamp(1, 50);
            }
        }
    }
}

/// Formats absolute master volume (`MV00`..`MV98`).
pub fn format_volume_command(level: u8) -> String {
    format!("MV{:02}", level.min(98))
}

/// Encodes bipolar bass boost (`-10..=+10 dB`) onto the M-CR510 `40..=60` centered scale (`50 == 0 dB`).
pub fn format_bass_command(db: i8) -> String {
    let val = (50 + db.clamp(-10, 10) as i32) as u8;
    format!("PSBAS {:02}", val)
}

/// Encodes bipolar treble cut/boost (`-10..=+10 dB`) onto the `40..=60` centered scale.
pub fn format_treble_command(db: i8) -> String {
    let val = (50 + db.clamp(-10, 10) as i32) as u8;
    format!("PSTRE {:02}", val)
}

/// Encodes stereo balance (`-6..=+6`) onto the `44..=56` centered scale (`50 == center`).
pub fn format_balance_command(bal: i8) -> String {
    let val = (50 + bal.clamp(-6, 6) as i32) as u8;
    format!("PSBAL {:02}", val)
}

/// Formats `SLPOFF` or `SLP<MMM>` (`1..=120` minutes).
pub fn format_sleep_command(minutes: Option<u16>) -> String {
    match minutes {
        None | Some(0) => "SLPOFF".to_string(),
        Some(m) => format!("SLP{:03}", m.clamp(1, 120)),
    }
}

/// Formats Telnet fallback favorite recall (`FV 01`..`FV 50`).
pub fn format_favorite_recall(slot: u8) -> String {
    format!("FV {:02}", slot.clamp(1, 50))
}

/// Formats favorite slot overwrite (`FVMEM 01`..`FVMEM 50`).
pub fn format_favorite_store(slot: u8) -> String {
    format!("FVMEM {:02}", slot.clamp(1, 50))
}

/// Formats favorite slot deletion (`FVDEL 01`..`FVDEL 50`).
pub fn format_favorite_delete(slot: u8) -> String {
    format!("FVDEL {:02}", slot.clamp(1, 50))
}

/// Initial query burst dispatched upon connecting or clicking `Sync`.
///
/// Intentionally omits `CLK?` so connecting does not switch the M-CR510 front OLED to clock mode.
pub fn initial_query_commands() -> Vec<String> {
    vec![
        "PW?".to_string(),
        "MV?".to_string(),
        "MU?".to_string(),
        "SI?".to_string(),
        "NSE".to_string(),
        "PSSDI ?".to_string(),
        "PSSDB ?".to_string(),
        "PSBAS ?".to_string(),
        "PSTRE ?".to_string(),
        "PSBAL ?".to_string(),
        "DIM ?".to_string(),
        "SLP ?".to_string(),
        "TO?".to_string(),
        "FV ?".to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_power_volume_and_mute() {
        let mut s = ReceiverState::default();
        s.apply_raw_frame(b"PWON");
        assert_eq!(s.power, PowerState::On);

        s.apply_raw_frame(b"MVMAX 60");
        assert_eq!(s.max_volume, 60.0);

        s.apply_raw_frame(b"MV34");
        assert_eq!(s.volume, 34.0);

        s.apply_raw_frame(b"MV345");
        assert_eq!(s.volume, 34.5);

        s.apply_raw_frame(b"MUON");
        assert!(s.muted);

        s.apply_raw_frame(b"MUOFF");
        assert!(!s.muted);

        s.apply_raw_frame(b"PWSTANDBY");
        assert_eq!(s.power, PowerState::Standby);
    }

    #[test]
    fn parses_inputs_and_aliases() {
        let mut s = ReceiverState::default();
        s.apply_raw_frame(b"SIIRADIO");
        assert_eq!(s.input, Some(InputSource::InternetRadio));

        s.apply_raw_frame(b"SIDIGITALIN");
        assert_eq!(s.input, Some(InputSource::OpticalIn));

        s.apply_raw_frame(b"SIAUXD");
        assert_eq!(s.input, Some(InputSource::OpticalIn));

        s.apply_raw_frame(b"SIANALOGIN");
        assert_eq!(s.input, Some(InputSource::AnalogIn));

        s.apply_raw_frame(b"SIUSB/IPOD");
        assert_eq!(s.input, Some(InputSource::UsbFront));

        s.apply_raw_frame(b"SISERVER");
        assert_eq!(s.input, Some(InputSource::MusicServer));

        s.apply_raw_frame(b"SISPOTIFY");
        assert_eq!(s.input, Some(InputSource::Spotify));

        s.apply_raw_frame(b"SIAIRPLAY");
        assert_eq!(s.input, Some(InputSource::AirPlay));

        s.apply_raw_frame(b"SIFAVORITES");
        assert_eq!(s.input, Some(InputSource::Favorites));
    }

    #[test]
    fn parses_tone_dimmer_sleep_and_timers() {
        let mut s = ReceiverState::default();
        s.apply_raw_frame(b"PSSDI ON");
        assert!(s.source_direct);

        s.apply_raw_frame(b"PSSDB ON");
        assert!(s.dbb);

        s.apply_raw_frame(b"PSBAS 54");
        assert_eq!(s.bass_db, 4);

        s.apply_raw_frame(b"PSTRE 47");
        assert_eq!(s.treble_db, -3);

        s.apply_raw_frame(b"PSBAL 48");
        assert_eq!(s.balance, -2);

        s.apply_raw_frame(b"PSSP 3");
        assert_eq!(s.speaker_response, SpeakerResponse::Mode3);

        s.apply_raw_frame(b"DIM DAR");
        assert_eq!(s.dimmer, Some(DimmerMode::Dark));

        s.apply_raw_frame(b"SLP045");
        assert_eq!(s.sleep_minutes, Some(45));

        s.apply_raw_frame(b"SLPOFF");
        assert_eq!(s.sleep_minutes, None);

        s.apply_raw_frame(b"TOON");
        s.apply_raw_frame(b"TSONCE P0645-P0730 FV03");
        assert!(s.timer_once.enabled);
        assert_eq!(s.timer_once.start_hour, 6);
        assert_eq!(s.timer_once.start_min, 45);
        assert_eq!(s.timer_once.stop_hour, 7);
        assert_eq!(s.timer_once.stop_min, 30);
        assert_eq!(s.timer_once.source_code, "FV");
        assert_eq!(s.timer_once.preset, 3);
    }

    #[test]
    fn parses_nse_binary_flags_and_utf8_text() {
        let mut s = ReceiverState::default();
        s.apply_raw_frame(b"NSE0Internet Radio");
        assert_eq!(s.nse_lines[0].text, "Internet Radio");

        // Flag 0x12 = cursor (0x10) | playable (0x02)
        let mut frame = Vec::from(&b"NSE1"[..]);
        frame.push(0x12);
        frame.extend_from_slice("BBC Radio 6 Music\0\0\0".as_bytes());
        s.apply_raw_frame(&frame);

        assert_eq!(s.nse_lines[1].text, "BBC Radio 6 Music");
        assert!(s.nse_lines[1].is_cursor);
        assert!(s.nse_lines[1].is_playable);
        assert!(!s.nse_lines[1].is_directory);

        // Flag 0x01 = directory
        let mut dir_frame = Vec::from(&b"NSE2"[..]);
        dir_frame.push(0x01);
        dir_frame.extend_from_slice(b"Genres");
        s.apply_raw_frame(&dir_frame);

        assert_eq!(s.nse_lines[2].text, "Genres");
        assert!(!s.nse_lines[2].is_cursor);
        assert!(s.nse_lines[2].is_directory);
    }

    #[test]
    fn formats_commands_cleanly() {
        assert_eq!(format_volume_command(5), "MV05");
        assert_eq!(format_bass_command(-4), "PSBAS 46");
        assert_eq!(format_treble_command(6), "PSTRE 56");
        assert_eq!(format_balance_command(0), "PSBAL 50");
        assert_eq!(format_sleep_command(Some(30)), "SLP030");
        assert_eq!(format_sleep_command(None), "SLPOFF");
        assert_eq!(format_favorite_recall(7), "FV 07");
        assert_eq!(format_favorite_store(12), "FVMEM 12");
        assert_eq!(format_favorite_delete(3), "FVDEL 03");

        let t = TimerSchedule {
            enabled: true,
            start_hour: 7,
            start_min: 15,
            stop_hour: 8,
            stop_min: 0,
            source_code: "FV".to_string(),
            preset: 4,
        };
        assert_eq!(t.format_command("TSEVERY"), "TSEVERY P0715-P0800 FV04");
    }

    #[test]
    fn parses_real_mcr510_favorites_nse_sleep_to_clk() {
        let mut s = ReceiverState::default();
        s.apply_raw_frame(b"FV01 00 Classic FM");
        s.apply_raw_frame(b"FV06 00 Jazz FM 102.2");
        s.apply_raw_frame(b"FV18");
        assert_eq!(s.favorites[0].as_deref(), Some("Classic FM"));
        assert_eq!(s.favorites[5].as_deref(), Some("Jazz FM 102.2"));
        assert_eq!(s.favorites[17], None);

        s.apply_raw_frame(b"NSE0Now Playing");
        s.apply_raw_frame(b"NSE1 ");
        s.apply_raw_frame(b"NSE5   000:00       0%");
        assert_eq!(s.nse_lines[0].text, "Now Playing");
        assert_eq!(s.nse_lines[1].text, "");
        assert_eq!(s.nse_lines[5].text, "000:00       0%");

        // BridgeCo M-CR510 cursor bit 0x08 (0x0A = 0x08 | 0x02)
        s.apply_raw_frame(b"NSE1\x0ASearch by Keyword");
        assert_eq!(s.nse_lines[1].text, "Search by Keyword");
        assert!(s.nse_lines[1].is_cursor);
        assert!(s.nse_lines[1].is_playable);

        s.apply_raw_frame(b"NSA0Internet Radio                                                                                  ");
        assert_eq!(s.nse_lines[0].text, "Internet Radio");

        s.apply_raw_frame(b"SLP030");
        assert_eq!(s.sleep_minutes, Some(30));
        s.apply_raw_frame(b"SLP OFF");
        assert_eq!(s.sleep_minutes, None);

        s.apply_raw_frame(b"TOON OFF");
        assert!(s.timer_once.enabled);
        assert!(!s.timer_every.enabled);
        s.apply_raw_frame(b"TOOFF OFF");
        assert!(!s.timer_once.enabled);

        s.apply_raw_frame(b"CLK1635");
        assert_eq!(s.clock_display.as_deref(), Some("16:35"));
    }

    #[test]
    fn preserves_nse_0x0a_flag_and_tracks_osd_helpers() {
        let mut s = ReceiverState::default();
        assert!(!s.has_any_osd_text());

        // Trailing 0x0A at index 4 is the BridgeCo flag byte (cursor | playable), not LF framing
        s.apply_raw_frame(b"NSE1\x0A");
        assert!(s.nse_lines[1].is_cursor);
        assert!(s.nse_lines[1].is_playable);
        assert_eq!(s.nse_lines[1].text, "");
        assert!(!s.has_any_osd_text());

        let mut lines: [NseLine; 9] = std::array::from_fn(|_| NseLine::default());
        lines[0].text = "Internet Radio".to_string();
        lines[1] = NseLine {
            text: "Station Alpha".to_string(),
            is_cursor: true,
            is_playable: true,
            is_directory: false,
            has_picture: false,
        };
        s.apply_osd_lines(lines);
        assert!(s.has_any_osd_text());
        assert_eq!(s.nse_lines[0].text, "Internet Radio");
        assert_eq!(s.nse_lines[1].text, "Station Alpha");
    }

    #[test]
    fn decodes_xml_entities_in_nse_and_favorites() {
        let mut s = ReceiverState::default();
        let mut frame = Vec::from(&b"NSE1"[..]);
        frame.push(0x0A);
        frame.extend_from_slice(b"Artist - Rock &amp;apos;N&apos; Roll");
        s.apply_raw_frame(&frame);
        assert_eq!(s.nse_lines[1].text, "Artist - Rock 'N' Roll");

        s.apply_raw_frame(b"FV02 00 Jazz &amp;amp; Soul &apos;FM&apos;");
        assert_eq!(s.favorites[1].as_deref(), Some("Jazz & Soul 'FM'"));
    }
}
