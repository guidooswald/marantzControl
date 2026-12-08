//! Top-level GUI state, event routing, and layout panels for Marantz M-CR510 Control.
//!
//! Organizes the compact headerless controller into a fixed 246 px Left Deck (`Power`, `Connect`,
//! scrolling `OLED`, rotary volume, transport, quick status), a tabbed Right Workspace (`SOURCES`,
//! `TONE & EQ`, `FAVORITES`, `TIMERS`, `Setup`), and a collapsible bottom Telnet/HTTP Console drawer.

use std::collections::VecDeque;
use std::sync::mpsc::Receiver;

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Key, Layout, Margin, RichText, Stroke, StrokeKind,
    Vec2,
};

use crate::LaunchOptions;
use crate::config::{AppConfig, ThemeKind};
use crate::discovery::{DiscoveredDevice, scan_lan_async};
use crate::protocol::{
    DimmerMode, IlluminationColor, InputCodeMap, InputSource, NavCommand, PowerState,
    ReceiverState, SpeakerResponse, TimerSchedule, format_balance_command, format_bass_command,
    format_favorite_delete, format_favorite_store, format_sleep_command, format_treble_command,
};
use crate::radio_browser::{
    CodecFilter, MinBitrateFilter, RadioSearchQuery, RadioSort, RadioStationGroup, SavedWebStation,
    StreamVariant, report_station_click_async, search_stations_async,
};
use crate::telnet::{
    ClientAction, LogDirection, LogEntry, TelnetEvent, TelnetHandle, WindowActivity,
};
use crate::theme::HardwarePalette;
use crate::widgets::{
    bipolar_fader, fit_text_to_width, hardware_source_button, hw_button, hw_button_mono,
    hw_swatch_button, hw_toggle_button, hw_toggle_button_resp, oled_display, rotary_volume_knob,
    section_heading, status_led, unipolar_fader,
};
use crate::{
    CONSOLE_DRAWER_HEIGHT, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, MIN_WINDOW_HEIGHT,
    RADIO_MIN_HEIGHT, RADIO_MIN_WIDTH, RADIO_WINDOW_HEIGHT, RADIO_WINDOW_WIDTH,
};

const GITHUB_REPO_URL: &str = "https://github.com/guidooswald/marantzControl";
const TROUBLESHOOTING_URL: &str =
    "https://github.com/guidooswald/marantzControl/blob/main/TROUBLESHOOTING.md";
const RADIO_BROWSER_URL: &str = "https://www.radio-browser.info/";

const RADIO_COUNTRIES: &[(&str, &str)] = &[
    ("", "All Countries"),
    ("CH", "CH · Switzerland"),
    ("DE", "DE · Germany"),
    ("AT", "AT · Austria"),
    ("GB", "GB · United Kingdom"),
    ("US", "US · United States"),
    ("FR", "FR · France"),
    ("NL", "NL · Netherlands"),
    ("IT", "IT · Italy"),
    ("ES", "ES · Spain"),
    ("CA", "CA · Canada"),
    ("AU", "AU · Australia"),
    ("JP", "JP · Japan"),
];

/// Primary tabs displayed across the top of the Right Workspace panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTab {
    SourcesBrowse,
    ToneAudio,
    Favorites,
    DisplayTimers,
}

impl WorkspaceTab {
    fn all() -> &'static [WorkspaceTab] {
        &[
            WorkspaceTab::SourcesBrowse,
            WorkspaceTab::ToneAudio,
            WorkspaceTab::Favorites,
            WorkspaceTab::DisplayTimers,
        ]
    }

    fn title(self) -> &'static str {
        match self {
            WorkspaceTab::SourcesBrowse => "SOURCES",
            WorkspaceTab::ToneAudio => "TONE & EQ",
            WorkspaceTab::Favorites => "FAVORITES",
            WorkspaceTab::DisplayTimers => "TIMERS",
        }
    }

    fn from_flag(s: &str) -> Option<Self> {
        match s {
            "sources" => Some(Self::SourcesBrowse),
            "tone" | "eq" => Some(Self::ToneAudio),
            "favorites" | "fav" => Some(Self::Favorites),
            "timers" | "display" => Some(Self::DisplayTimers),
            _ => None,
        }
    }
}

/// Root `eframe::App` state holding receiver telemetry, UI drafts, and backend worker handles.
pub struct MarantzApp {
    config: AppConfig,
    palette: HardwarePalette,
    telnet: TelnetHandle,
    state: ReceiverState,
    connected: bool,
    demo_mode: bool,
    link_label: String,
    last_error: Option<String>,

    host_input: String,
    port_input: String,
    active_tab: WorkspaceTab,
    persist_theme: bool,

    // Discovery & Setup modals
    show_setup: bool,
    show_discovery: bool,
    scanning_lan: bool,
    discovery_rx: Option<Receiver<Vec<DiscoveredDevice>>>,
    discovered: Vec<DiscoveredDevice>,

    // Favorites view state
    fav_save_mode: bool,
    fav_show_all: bool,
    fav_editing_slot: Option<u8>,
    fav_label_draft: String,

    // Web Radio Browser secondary window state
    show_radio_browser: bool,
    radio_screenshot_embedded: bool,
    radio_query: RadioSearchQuery,
    radio_results: Vec<RadioStationGroup>,
    radio_loading: bool,
    radio_loaded_once: bool,
    radio_error: Option<String>,
    radio_search_rx: Option<Receiver<Result<Vec<RadioStationGroup>, String>>>,
    radio_selected_id: Option<String>,
    radio_selected_variant: usize,
    radio_show_saved_only: bool,
    radio_playing_url: Option<String>,
    radio_status_msg: Option<(String, bool)>,

    // Display & Timers view state
    custom_sleep_mins: u16,
    once_draft: TimerSchedule,
    every_draft: TimerSchedule,

    // Slide-out Console drawer
    console_open: bool,
    logs: VecDeque<LogEntry>,
    raw_cmd_input: String,
    log_auto_scroll: bool,
    play_pause_toggle: bool,

    // Tracks which finish was last pushed to Win32 DWM titlebar attributes
    applied_titlebar_theme: Option<ThemeKind>,
    // Tracks window focus/minimized state so background polling throttles or pauses
    last_window_activity: WindowActivity,

    // Optional automated screenshot capture
    screenshot_path: Option<String>,
    screenshot_frames: u32,
    screenshot_requested: bool,
}

impl MarantzApp {
    /// Loads saved preferences, configures fonts/palette/titlebar chrome, and spawns the background worker.
    pub fn new(cc: &eframe::CreationContext<'_>, opts: LaunchOptions) -> Self {
        let mut config = AppConfig::load();
        let active_theme = opts.theme_override.unwrap_or(config.theme);
        if let Some(t) = opts.theme_override {
            config.theme = t;
        }
        let palette = HardwarePalette::from_kind(active_theme);
        palette.apply_to_ctx(&cc.egui_ctx);
        crate::win_chrome::apply_window_theme(cc, &palette);

        let telnet = TelnetHandle::spawn(
            cc.egui_ctx.clone(),
            config.input_overrides.clone(),
            config.osd_poll_secs,
        );
        let host_input = config.host.clone();
        let port_input = config.port.to_string();

        let state = ReceiverState {
            input_map: config.input_overrides.clone(),
            ..Default::default()
        };

        if opts.demo {
            telnet.send(ClientAction::StartDemo);
        }

        let tab_flag = opts.tab_override.as_deref();
        let active_tab = tab_flag
            .and_then(WorkspaceTab::from_flag)
            .unwrap_or(WorkspaceTab::SourcesBrowse);
        let console_open = tab_flag == Some("console");
        let show_setup = tab_flag == Some("setup");
        let show_radio_browser = tab_flag == Some("radio");
        let radio_screenshot_embedded = show_radio_browser && opts.screenshot_path.is_some();

        Self {
            config,
            palette,
            telnet,
            state,
            connected: false,
            demo_mode: false,
            link_label: "Disconnected".to_string(),
            last_error: None,
            host_input,
            port_input,
            active_tab,
            persist_theme: opts.theme_override.is_none(),
            show_setup,
            show_discovery: false,
            scanning_lan: false,
            discovery_rx: None,
            discovered: Vec::new(),
            fav_save_mode: false,
            fav_show_all: false,
            fav_editing_slot: None,
            fav_label_draft: String::new(),
            show_radio_browser,
            radio_screenshot_embedded,
            radio_query: RadioSearchQuery::default(),
            radio_results: Vec::new(),
            radio_loading: false,
            radio_loaded_once: false,
            radio_error: None,
            radio_search_rx: None,
            radio_selected_id: None,
            radio_selected_variant: 0,
            radio_show_saved_only: false,
            radio_playing_url: None,
            radio_status_msg: None,
            custom_sleep_mins: 30,
            once_draft: TimerSchedule::default(),
            every_draft: TimerSchedule::default(),
            console_open,
            logs: VecDeque::with_capacity(400),
            raw_cmd_input: String::new(),
            log_auto_scroll: true,
            play_pause_toggle: false,
            applied_titlebar_theme: None,
            last_window_activity: WindowActivity::Focused,
            screenshot_path: opts.screenshot_path,
            screenshot_frames: 0,
            screenshot_requested: false,
        }
    }

    /// Drains asynchronous connection, state, and log events sent by the background worker thread.
    fn poll_backend(&mut self) {
        for ev in self.telnet.poll_events() {
            match ev {
                TelnetEvent::Connected(label) => {
                    self.connected = true;
                    self.link_label = label;
                    self.last_error = None;
                }
                TelnetEvent::Disconnected(err) => {
                    self.connected = false;
                    self.demo_mode = false;
                    self.link_label = "Disconnected".to_string();
                    self.last_error = err;
                }
                TelnetEvent::DemoMode(active) => {
                    self.demo_mode = active;
                }
                TelnetEvent::StateUpdated(new_state) => {
                    let prev_once = self.state.timer_once.clone();
                    let prev_every = self.state.timer_every.clone();
                    self.state = *new_state;
                    if self.state.timer_once != prev_once {
                        self.once_draft = self.state.timer_once.clone();
                    }
                    if self.state.timer_every != prev_every {
                        self.every_draft = self.state.timer_every.clone();
                    }
                }
                TelnetEvent::Log(entry) => {
                    if self.logs.len() >= 500 {
                        self.logs.pop_front();
                    }
                    self.logs.push_back(entry);
                }
                TelnetEvent::WebRadioStatus {
                    playing_url,
                    message,
                    is_error,
                } => {
                    self.radio_playing_url = playing_url;
                    self.radio_status_msg = Some((message, is_error));
                }
            }
        }

        if let Some(rx) = &self.discovery_rx
            && let Ok(list) = rx.try_recv()
        {
            self.discovered = list;
            self.scanning_lan = false;
            self.discovery_rx = None;
        }

        if let Some(rx) = &self.radio_search_rx
            && let Ok(res) = rx.try_recv()
        {
            self.radio_loading = false;
            self.radio_search_rx = None;
            match res {
                Ok(groups) => {
                    self.radio_error = None;
                    if let Some(first) = groups.first() {
                        let keep_existing = self
                            .radio_selected_id
                            .as_ref()
                            .is_some_and(|id| groups.iter().any(|g| &g.id == id));
                        if !keep_existing {
                            self.radio_selected_id = Some(first.id.clone());
                        }
                    } else {
                        self.radio_selected_id = None;
                    }
                    // Always reset quality selection to index 0 (best quality).
                    self.radio_selected_variant = 0;
                    self.radio_results = groups;
                }
                Err(e) => {
                    self.radio_error = Some(e);
                }
            }
        }
    }

    fn open_radio_browser(&mut self, ctx: &egui::Context) {
        self.show_radio_browser = true;
        if !self.radio_loaded_once && !self.radio_loading {
            self.start_radio_search(ctx);
        }
    }

    fn start_radio_search(&mut self, ctx: &egui::Context) {
        self.radio_show_saved_only = false;
        self.radio_loading = true;
        self.radio_loaded_once = true;
        self.radio_error = None;
        self.radio_search_rx = Some(search_stations_async(
            ctx.clone(),
            self.radio_query.clone(),
            self.demo_mode,
        ));
    }

    fn play_station_variant(&mut self, group: &RadioStationGroup, variant_idx: usize) {
        if group.variants.is_empty() {
            return;
        }
        let idx = variant_idx.min(group.variants.len() - 1);
        let variant = &group.variants[idx];
        self.radio_status_msg = Some((
            format!("Starting {} ({})...", group.name, variant.quality_label()),
            false,
        ));
        if !self.demo_mode {
            report_station_click_async(variant.stationuuid.clone());
        }
        self.telnet.send(ClientAction::PlayWebRadio {
            name: group.name.clone(),
            url: variant.url.clone(),
            codec: variant.codec.clone(),
            bitrate: variant.bitrate,
            tags: group.joined_tags(),
        });
    }

    fn is_url_bookmarked(&self, url: &str) -> bool {
        self.config.web_radio_bookmarks.iter().any(|b| b.url == url)
    }

    fn toggle_web_bookmark(&mut self, group: &RadioStationGroup, variant: &StreamVariant) {
        if let Some(pos) = self
            .config
            .web_radio_bookmarks
            .iter()
            .position(|b| b.url == variant.url)
        {
            self.config.web_radio_bookmarks.remove(pos);
        } else {
            self.config
                .web_radio_bookmarks
                .push(SavedWebStation::from_group(group, variant));
        }
        self.config.save();
    }

    fn send_cmd(&self, cmd: impl Into<String>) {
        self.telnet.send(ClientAction::SendCommand(cmd.into()));
    }

    fn trigger_connect(&mut self) {
        let host = self.host_input.trim().to_string();
        if host.is_empty() {
            self.last_error = Some("Enter receiver IP address or hostname".to_string());
            self.show_setup = true;
            return;
        }
        let port = self.port_input.trim().parse::<u16>().unwrap_or(23);
        self.config.host = host.clone();
        self.config.port = port;
        self.config.push_recent_host(&host);
        self.config.save();

        self.telnet.send(ClientAction::Connect { host, port });
    }

    /// Toggles the bottom Console drawer and grows/shrinks the native viewport height symmetrically.
    fn toggle_console(&mut self, ctx: &egui::Context) {
        self.console_open = !self.console_open;
        let cur = ctx
            .input(|i| i.viewport().inner_rect.map(|r| r.size()))
            .unwrap_or_else(|| Vec2::new(DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT));
        let next_h = if self.console_open {
            cur.y + CONSOLE_DRAWER_HEIGHT
        } else {
            (cur.y - CONSOLE_DRAWER_HEIGHT).max(MIN_WINDOW_HEIGHT)
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(cur.x, next_h)));
        ctx.request_repaint();
    }

    /// Handles global keyboard shortcuts (`F12`/`Ctrl+`` console toggle; `+`/`-`/`M`/`Space` when not typing).
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let wants_text = ctx.wants_keyboard_input();
        let mut toggle_drawer = false;
        ctx.input(|i| {
            if i.key_pressed(Key::F12)
                || (!wants_text && i.modifiers.ctrl && i.key_pressed(Key::Backtick))
            {
                toggle_drawer = true;
            }
            if !self.connected || wants_text {
                return;
            }
            if i.key_pressed(Key::ArrowUp)
                || i.key_pressed(Key::Plus)
                || i.key_pressed(Key::Equals)
            {
                self.send_cmd("MVUP");
            }
            if i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::Minus) {
                self.send_cmd("MVDOWN");
            }
            if i.key_pressed(Key::M) {
                if self.state.muted {
                    self.send_cmd("MUOFF");
                } else {
                    self.send_cmd("MUON");
                }
            }
            if i.key_pressed(Key::Space) {
                self.play_pause_toggle = !self.play_pause_toggle;
                if self.play_pause_toggle {
                    self.send_cmd(NavCommand::Pause.command());
                } else {
                    self.send_cmd(NavCommand::Play.command());
                }
            }
        });
        if toggle_drawer {
            self.toggle_console(ctx);
        }
    }

    /// Renders the Left Deck: Power/Connect buttons, scrolling OLED display, rotary knob, transport, and quick status.
    fn render_left_deck(&mut self, ui: &mut egui::Ui) {
        self.palette.panel_frame().show(ui, |ui| {
            ui.set_min_width(230.0);

            ui.columns(2, |cols| {
                let is_on = self.state.power == PowerState::On;
                let pwr_label = match self.state.power {
                    PowerState::On => "POWER ON",
                    PowerState::Standby => "STANDBY",
                    PowerState::Unknown => "POWER",
                };
                let pwr_led = if is_on {
                    self.palette.led_green
                } else {
                    self.palette.led_amber
                };
                if hw_toggle_button_resp(
                    &mut cols[0],
                    &self.palette,
                    pwr_label,
                    is_on,
                    pwr_led,
                    0.0,
                    26.0,
                    self.connected,
                )
                .on_hover_text("Toggle receiver power (PWON / PWSTANDBY)")
                .clicked()
                    && self.connected
                {
                    if is_on {
                        self.send_cmd("PWSTANDBY");
                    } else {
                        self.send_cmd("PWON");
                    }
                }

                let live_connected = self.connected && !self.demo_mode;
                let conn_label = if live_connected {
                    "Disconnect"
                } else {
                    "Connect"
                };
                let conn_led = if live_connected {
                    self.palette.led_green
                } else if self.demo_mode {
                    self.palette.accent_amber
                } else {
                    self.palette.led_red
                };
                let conn_active = live_connected || self.demo_mode || self.last_error.is_some();
                let conn_tip = if live_connected {
                    format!(
                        "Connected to {}:{} — click to disconnect",
                        self.host_input, self.port_input
                    )
                } else if self.demo_mode {
                    format!(
                        "Demo mode active — click to connect to {}:{}",
                        self.host_input, self.port_input
                    )
                } else {
                    format!(
                        "Connect to {}:{} (change IP/Port in Setup)",
                        self.host_input, self.port_input
                    )
                };
                if hw_toggle_button_resp(
                    &mut cols[1],
                    &self.palette,
                    conn_label,
                    conn_active,
                    conn_led,
                    0.0,
                    26.0,
                    true,
                )
                .on_hover_text(conn_tip)
                .clicked()
                {
                    if live_connected {
                        self.telnet.send(ClientAction::Disconnect);
                    } else {
                        self.trigger_connect();
                    }
                }
            });

            ui.add_space(6.0);
            oled_display(ui, &self.palette, &self.state, self.connected, self.demo_mode);

            ui.add_space(4.0);
            section_heading(ui, &self.palette, "MASTER VOLUME");
            ui.add_space(2.0);

            ui.vertical_centered(|ui| {
                if let Some(new_vol) = rotary_volume_knob(
                    ui,
                    &self.palette,
                    self.state.volume,
                    self.state.max_volume,
                    self.config.volume_soft_limit,
                    self.state.muted,
                    self.connected,
                ) {
                    let clamped = new_vol.min(self.state.max_volume as u8);
                    self.state.volume = clamped as f32;
                    self.telnet.send(ClientAction::SetVolumeCoalesced(clamped));
                }
            });

            ui.add_space(2.0);
            ui.columns(3, |cols| {
                if hw_button_mono(
                    &mut cols[0],
                    &self.palette,
                    "VOL -",
                    0.0,
                    24.0,
                    false,
                    self.connected,
                )
                .clicked()
                {
                    self.send_cmd("MVDOWN");
                }
                if hw_toggle_button(
                    &mut cols[1],
                    &self.palette,
                    "MUTE",
                    self.state.muted,
                    self.palette.led_red,
                    0.0,
                    24.0,
                    self.connected,
                ) {
                    if self.state.muted {
                        self.send_cmd("MUOFF");
                    } else {
                        self.send_cmd("MUON");
                    }
                }
                if hw_button_mono(
                    &mut cols[2],
                    &self.palette,
                    "VOL +",
                    0.0,
                    24.0,
                    false,
                    self.connected,
                )
                .clicked()
                {
                    self.send_cmd("MVUP");
                }
            });

            ui.add_space(4.0);
            section_heading(ui, &self.palette, "TRANSPORT");
            ui.add_space(2.0);

            ui.columns(5, |cols| {
                let btns = [
                    ("|<<", NavCommand::Prev, "Previous Track"),
                    (">", NavCommand::Play, "Play"),
                    ("||", NavCommand::Pause, "Pause"),
                    ("[]", NavCommand::Stop, "Stop"),
                    (">>|", NavCommand::Next, "Next Track"),
                ];
                for (i, (glyph, nav, tip)) in btns.iter().enumerate() {
                    if hw_button_mono(
                        &mut cols[i],
                        &self.palette,
                        glyph,
                        0.0,
                        24.0,
                        false,
                        self.connected,
                    )
                    .on_hover_text(*tip)
                    .clicked()
                    {
                        self.send_cmd(nav.command());
                    }
                }
            });

            ui.add_space(3.0);
            ui.columns(2, |cols| {
                if hw_button_mono(
                    &mut cols[0],
                    &self.palette,
                    self.state.repeat.label(),
                    0.0,
                    24.0,
                    self.state.repeat != crate::protocol::RepeatMode::Off,
                    self.connected,
                )
                .clicked()
                {
                    let next = self.state.repeat.next();
                    self.state.repeat = next;
                    self.send_cmd(next.command());
                }
                if hw_button_mono(
                    &mut cols[1],
                    &self.palette,
                    self.state.shuffle.label(),
                    0.0,
                    24.0,
                    self.state.shuffle == crate::protocol::ShuffleMode::On,
                    self.connected,
                )
                .clicked()
                {
                    let next = self.state.shuffle.toggle();
                    self.state.shuffle = next;
                    self.send_cmd(next.command());
                }
            });

            ui.add_space(4.0);
            section_heading(ui, &self.palette, "QUICK STATUS");
            ui.add_space(2.0);
            self.palette.well_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    let dim_txt = self.state.dimmer.map(|d| d.label()).unwrap_or("—");
                    if hw_button_mono(
                        ui,
                        &self.palette,
                        &format!("Dim: {dim_txt}"),
                        80.0,
                        22.0,
                        false,
                        self.connected,
                    )
                    .clicked()
                    {
                        self.send_cmd("DIM SEL");
                    }

                    let clock_txt = self.state.clock_display.as_deref().unwrap_or("Clock");
                    if hw_button_mono(
                        ui,
                        &self.palette,
                        clock_txt,
                        50.0,
                        22.0,
                        false,
                        self.connected,
                    )
                    .on_hover_text("Query receiver clock (CLK?)")
                    .clicked()
                    {
                        self.send_cmd("CLK?");
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let slp = match self.state.sleep_minutes {
                            Some(m) => format!("Slp {m}m"),
                            None => "Slp Off".to_string(),
                        };
                        ui.label(
                            RichText::new(slp)
                                .size(10.0)
                                .monospace()
                                .color(self.palette.text_secondary),
                        );
                    });
                });
            });
        });
    }

    /// Renders the Right Workspace: tab bar (`SOURCES`, `TONE & EQ`, `FAVORITES`, `TIMERS`) + `Setup` and active tab body.
    fn render_right_workspace(&mut self, ui: &mut egui::Ui) {
        self.palette.panel_frame().show(ui, |ui| {
            // Equal-width workspace tab bar (4 main tabs) + Setup button
            let tabs = WorkspaceTab::all();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let setup_w = 64.0_f32;
                let tabs_total_w = (ui.available_width() - setup_w - 5.0).max(200.0);
                let tab_w = ((tabs_total_w - 5.0 * (tabs.len() as f32 - 1.0)) / tabs.len() as f32)
                    .max(50.0);
                for &tab in tabs {
                    let active = self.active_tab == tab;
                    if hw_button(
                        ui,
                        &self.palette,
                        tab.title(),
                        tab_w,
                        26.0,
                        active,
                        true,
                    )
                    .clicked()
                    {
                        let switched = self.active_tab != tab;
                        self.active_tab = tab;
                        if switched && tab == WorkspaceTab::SourcesBrowse && self.connected {
                            self.telnet.send(ClientAction::RefreshOsdIfStale);
                        }
                    }
                }
                if hw_button(
                    ui,
                    &self.palette,
                    "Setup",
                    setup_w,
                    26.0,
                    self.show_setup || self.demo_mode,
                    true,
                )
                .on_hover_text("Receiver IP/Port, Scan LAN, Sync, Finish, Demo & Preferences")
                .clicked()
                {
                    self.show_setup = !self.show_setup;
                }
            });

            ui.add_space(3.0);
            let sep_rect = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [
                    egui::Pos2::new(sep_rect.left(), sep_rect.top()),
                    egui::Pos2::new(sep_rect.right(), sep_rect.top()),
                ],
                Stroke::new(1.0_f32, self.palette.border_hairline),
            );
            ui.add_space(4.0);

            egui::ScrollArea::vertical().show(ui, |ui| match self.active_tab {
                WorkspaceTab::SourcesBrowse => self.tab_sources_and_browse(ui),
                WorkspaceTab::ToneAudio => self.tab_tone_and_audio(ui),
                WorkspaceTab::Favorites => self.tab_favorites(ui),
                WorkspaceTab::DisplayTimers => self.tab_display_and_timers(ui),
            });
        });
    }

    fn tab_sources_and_browse(&mut self, ui: &mut egui::Ui) {
        section_heading(ui, &self.palette, "INPUT SOURCE MATRIX");
        ui.add_space(3.0);

        let sources = InputSource::all_standard();
        for row in sources.chunks(3) {
            ui.columns(3, |cols| {
                for (idx, src) in row.iter().enumerate() {
                    let active = self.state.input.as_ref() == Some(src);
                    let resp = hardware_source_button(
                        &mut cols[idx],
                        &self.palette,
                        src.label(),
                        src.sublabel(),
                        active,
                        self.connected,
                    );
                    if resp.clicked() && self.connected {
                        let cmd = src.to_wire_command(&self.config.input_overrides);
                        self.send_cmd(cmd);
                    }
                }
            });
            ui.add_space(2.0);
        }

        ui.add_space(4.0);
        section_heading(ui, &self.palette, "NETWORK / USB / RADIO BROWSER");
        ui.add_space(3.0);

        ui.columns(2, |cols| {
            // Left: 9-line OSD list inside recessed OLED well
            egui::Frame::new()
                .fill(self.palette.oled_bg)
                .stroke(Stroke::new(1.0_f32, self.palette.oled_border))
                .corner_radius(CornerRadius::same(3))
                .inner_margin(Margin::same(5))
                .show(&mut cols[0], |ui| {
                    let header = if !self.state.has_any_osd_text() {
                        "No OSD lines loaded (SYNC OSD)".to_string()
                    } else if !self.state.nse_lines[0].text.is_empty() {
                        self.state.nse_lines[0].text.clone()
                    } else {
                        self.state
                            .input
                            .as_ref()
                            .map(|s| s.label().to_string())
                            .unwrap_or_else(|| "OSD".to_string())
                    };
                    ui.label(
                        RichText::new(header)
                            .monospace()
                            .size(10.5)
                            .color(self.palette.accent_brass),
                    );
                    ui.add_space(2.0);

                    let cursor_idx = self
                        .state
                        .nse_lines
                        .iter()
                        .enumerate()
                        .skip(1)
                        .find(|(_, l)| l.is_cursor)
                        .map(|(i, _)| i);

                    let row_font = FontId::monospace(10.5);
                    for idx in 1..=8 {
                        let line = &self.state.nse_lines[idx];
                        let prefix = if line.is_cursor {
                            ">"
                        } else if line.is_directory {
                            "+"
                        } else if line.is_playable {
                            "*"
                        } else {
                            " "
                        };
                        let display_text = if line.text.is_empty() {
                            format!("{idx}. —")
                        } else {
                            format!("{prefix} {}", line.text)
                        };
                        let (row_rect, resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 17.5),
                            egui::Sense::click(),
                        );
                        let p = ui.painter_at(row_rect);
                        if line.is_cursor {
                            p.rect(
                                row_rect,
                                CornerRadius::same(2),
                                self.palette.accent_brass.gamma_multiply(0.22),
                                Stroke::new(1.0_f32, self.palette.accent_brass.gamma_multiply(0.65)),
                                StrokeKind::Inside,
                            );
                        } else if resp.hovered() && !line.text.is_empty() {
                            p.rect_filled(
                                row_rect,
                                CornerRadius::same(2),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                            );
                        }
                        let fitted = fit_text_to_width(
                            &p,
                            &display_text,
                            &row_font,
                            row_rect.width() - 10.0,
                        );
                        p.text(
                            egui::Pos2::new(row_rect.left() + 5.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            fitted,
                            row_font.clone(),
                            if line.is_cursor {
                                self.palette.oled_text
                            } else if line.text.is_empty() {
                                self.palette.oled_dim.gamma_multiply(0.5)
                            } else {
                                self.palette.oled_dim
                            },
                        );

                        if resp.clicked() && self.connected && !line.text.is_empty() {
                            if let Some(cur) = cursor_idx {
                                if idx > cur {
                                    for _ in 0..(idx - cur) {
                                        self.send_cmd(NavCommand::Down.command());
                                    }
                                } else if idx < cur {
                                    for _ in 0..(cur - idx) {
                                        self.send_cmd(NavCommand::Up.command());
                                    }
                                }
                                self.send_cmd(NavCommand::Enter.command());
                            } else {
                                self.send_cmd(NavCommand::Enter.command());
                            }
                        }
                    }
                });

            // Right: Uniform D-Pad + Page navigation
            self.palette.well_frame().show(&mut cols[1], |ui| {
                ui.label(
                    RichText::new("CURSOR & MENU NAVIGATION")
                        .size(10.0)
                        .color(self.palette.text_secondary)
                        .strong(),
                );
                ui.add_space(3.0);

                ui.columns(3, |d| {
                    d[0].label("");
                    if hw_button(&mut d[1], &self.palette, "UP", 0.0, 24.0, false, self.connected)
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Up.command());
                    }
                    d[2].label("");
                });
                ui.add_space(2.0);
                ui.columns(3, |d| {
                    if hw_button(&mut d[0], &self.palette, "BACK", 0.0, 24.0, false, self.connected)
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Left.command());
                    }
                    if hw_button(&mut d[1], &self.palette, "ENTER", 0.0, 24.0, true, self.connected)
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Enter.command());
                    }
                    if hw_button(&mut d[2], &self.palette, "RIGHT", 0.0, 24.0, false, self.connected)
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Right.command());
                    }
                });
                ui.add_space(2.0);
                ui.columns(3, |d| {
                    d[0].label("");
                    if hw_button(&mut d[1], &self.palette, "DOWN", 0.0, 24.0, false, self.connected)
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Down.command());
                    }
                    d[2].label("");
                });

                ui.add_space(4.0);
                ui.columns(3, |p| {
                    if hw_button(&mut p[0], &self.palette, "PG UP", 0.0, 24.0, false, self.connected)
                        .clicked()
                    {
                        self.send_cmd(NavCommand::PageUp.command());
                    }
                    if hw_button(&mut p[1], &self.palette, "PG DN", 0.0, 24.0, false, self.connected)
                        .clicked()
                    {
                        self.send_cmd(NavCommand::PageDown.command());
                    }
                    if hw_button(&mut p[2], &self.palette, "SYNC OSD", 0.0, 24.0, false, self.connected)
                        .on_hover_text("Refresh OSD lines")
                        .clicked()
                    {
                        self.telnet.send(ClientAction::RefreshOsd);
                    }
                });

                ui.add_space(3.0);
                ui.columns(2, |s| {
                    if hw_button_mono(
                        &mut s[0],
                        &self.palette,
                        "<< REW",
                        0.0,
                        24.0,
                        false,
                        self.connected,
                    )
                    .clicked()
                    {
                        self.send_cmd(NavCommand::Rewind.command());
                    }
                    if hw_button_mono(
                        &mut s[1],
                        &self.palette,
                        "FWD >>",
                        0.0,
                        24.0,
                        false,
                        self.connected,
                    )
                    .clicked()
                    {
                        self.send_cmd(NavCommand::FastForward.command());
                    }
                });

                ui.add_space(3.0);
                ui.columns(2, |b| {
                    if hw_button(
                        &mut b[0],
                        &self.palette,
                        "FAV CALL",
                        0.0,
                        24.0,
                        false,
                        true,
                    )
                    .on_hover_text("Open hardware Favorite presets (FV ?)")
                    .clicked()
                    {
                        self.active_tab = WorkspaceTab::Favorites;
                        if self.connected {
                            self.send_cmd("FV ?");
                        }
                    }
                    if hw_button(
                        &mut b[1],
                        &self.palette,
                        "WEB RADIO",
                        0.0,
                        24.0,
                        self.show_radio_browser,
                        true,
                    )
                    .on_hover_text("Open Internet Radio Browser window (Radio Browser)")
                    .clicked()
                    {
                        let ctx = b[1].ctx().clone();
                        self.open_radio_browser(&ctx);
                    }
                });
            });
        });
    }

    fn tab_tone_and_audio(&mut self, ui: &mut egui::Ui) {
        section_heading(ui, &self.palette, "SIGNAL PATH & BASS ENHANCEMENT");
        ui.add_space(4.0);

        ui.columns(2, |cols| {
            if hw_toggle_button(
                &mut cols[0],
                &self.palette,
                "SOURCE DIRECT",
                self.state.source_direct,
                self.palette.accent_amber,
                0.0,
                28.0,
                self.connected,
            ) {
                let next = !self.state.source_direct;
                self.state.source_direct = next;
                self.send_cmd(if next { "PSSDI ON" } else { "PSSDI OFF" });
            }

            let dbb_enabled = self.connected && !self.state.source_direct;
            if hw_toggle_button(
                &mut cols[1],
                &self.palette,
                "DYNAMIC BASS (DBB)",
                self.state.dbb,
                self.palette.accent_brass,
                0.0,
                28.0,
                dbb_enabled,
            ) {
                let next = !self.state.dbb;
                self.state.dbb = next;
                self.send_cmd(if next { "PSSDB ON" } else { "PSSDB OFF" });
            }
        });

        if self.state.source_direct {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Source Direct active: Bass, Treble, and DBB circuits are bypassed.")
                    .size(10.5)
                    .color(self.palette.accent_amber),
            );
        }

        ui.add_space(10.0);
        section_heading(ui, &self.palette, "TONE & BALANCE CONTOUR");
        ui.add_space(4.0);

        let tone_enabled = self.connected && !self.state.source_direct;
        self.palette.well_frame().show(ui, |ui| {
            let bass_txt = format!("{:+} dB", self.state.bass_db);
            if let Some(new_bass) = bipolar_fader(
                ui,
                &self.palette,
                "BASS",
                self.state.bass_db,
                -10,
                10,
                &bass_txt,
                tone_enabled,
            ) {
                self.state.bass_db = new_bass;
                self.send_cmd(format_bass_command(new_bass));
            }

            ui.add_space(3.0);
            let treb_txt = format!("{:+} dB", self.state.treble_db);
            if let Some(new_treb) = bipolar_fader(
                ui,
                &self.palette,
                "TREBLE",
                self.state.treble_db,
                -10,
                10,
                &treb_txt,
                tone_enabled,
            ) {
                self.state.treble_db = new_treb;
                self.send_cmd(format_treble_command(new_treb));
            }

            ui.add_space(3.0);
            let bal_txt = if self.state.balance == 0 {
                "CTR".to_string()
            } else if self.state.balance < 0 {
                format!("L {}", -self.state.balance)
            } else {
                format!("R {}", self.state.balance)
            };
            if let Some(new_bal) = bipolar_fader(
                ui,
                &self.palette,
                "BALANCE",
                self.state.balance,
                -6,
                6,
                &bal_txt,
                self.connected,
            ) {
                self.state.balance = new_bal;
                self.send_cmd(format_balance_command(new_bal));
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Double-click any fader to zero. Scroll wheel steps by 1.")
                        .size(10.0)
                        .color(self.palette.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if hw_button(
                        ui,
                        &self.palette,
                        "Reset All Flat",
                        116.0,
                        28.0,
                        false,
                        self.connected,
                    )
                    .clicked()
                    {
                        self.state.bass_db = 0;
                        self.state.treble_db = 0;
                        self.state.balance = 0;
                        self.state.dbb = false;
                        self.send_cmd("PSBAS 50");
                        self.send_cmd("PSTRE 50");
                        self.send_cmd("PSBAL 50");
                        self.send_cmd("PSSDB OFF");
                    }
                });
            });
        });

        ui.add_space(10.0);
        section_heading(ui, &self.palette, "SPEAKER RESPONSE OPTIMIZATION");
        ui.add_space(4.0);

        let modes = SpeakerResponse::all();
        ui.columns(modes.len(), |cols| {
            for (i, mode) in modes.iter().enumerate() {
                let active = self.state.speaker_response == *mode;
                if hw_button_mono(
                    &mut cols[i],
                    &self.palette,
                    mode.label(),
                    0.0,
                    28.0,
                    active,
                    self.connected,
                )
                .clicked()
                {
                    self.state.speaker_response = *mode;
                    self.send_cmd(mode.command());
                }
            }
        });
    }

    fn tab_favorites(&mut self, ui: &mut egui::Ui) {
        let filled_count = self.state.favorites.iter().filter(|f| f.is_some()).count();
        section_heading(
            ui,
            &self.palette,
            &format!("FAVORITE PRESETS · CALL / STORE ({filled_count} SAVED ON UNIT)"),
        );
        ui.add_space(4.0);

        ui.columns(5, |cols| {
            if hw_button(
                &mut cols[0],
                &self.palette,
                "Refresh",
                0.0,
                28.0,
                false,
                self.connected,
            )
            .on_hover_text("Load saved preset names from the M-CR510 (FV ?)")
            .clicked()
            {
                self.send_cmd("FV ?");
            }
            if hw_button(
                &mut cols[1],
                &self.palette,
                "Add Current",
                0.0,
                28.0,
                false,
                self.connected,
            )
            .on_hover_text("Add currently playing station to Favorites (FV MEM)")
            .clicked()
            {
                self.send_cmd("FV MEM");
                self.send_cmd("FV ?");
            }
            if hw_toggle_button_resp(
                &mut cols[2],
                &self.palette,
                if self.fav_save_mode {
                    "Store"
                } else {
                    "Recall"
                },
                self.fav_save_mode,
                self.palette.accent_amber,
                0.0,
                28.0,
                true,
            )
            .on_hover_text("Toggle preset click mode: Recall (play) vs Store (overwrite)")
            .clicked()
            {
                self.fav_save_mode = !self.fav_save_mode;
            }
            if hw_button(
                &mut cols[3],
                &self.palette,
                if self.fav_show_all {
                    "Show Filled"
                } else {
                    "Show All"
                },
                0.0,
                28.0,
                self.fav_show_all,
                true,
            )
            .on_hover_text("Toggle between populated slots and all 01–50 slots")
            .clicked()
            {
                self.fav_show_all = !self.fav_show_all;
            }
            if hw_button(
                &mut cols[4],
                &self.palette,
                "Web Radio",
                0.0,
                28.0,
                self.show_radio_browser,
                true,
            )
            .on_hover_text("Browse thousands of free Internet Radio stations and stream to your M-CR510")
            .clicked()
            {
                let ctx = cols[4].ctx().clone();
                self.open_radio_browser(&ctx);
            }
        });

        ui.add_space(6.0);
        if let Some(slot) = self.fav_editing_slot {
            self.palette.well_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Label {slot:02}:"))
                            .monospace()
                            .size(11.5),
                    );
                    ui.add_sized(
                        [150.0, 24.0],
                        egui::TextEdit::singleline(&mut self.fav_label_draft),
                    );
                    if hw_button(ui, &self.palette, "Save", 68.0, 26.0, true, true).clicked() {
                        let clean = self.fav_label_draft.trim().to_string();
                        if clean.is_empty() {
                            self.config.favorite_labels.remove(&slot);
                        } else {
                            self.config.favorite_labels.insert(slot, clean);
                        }
                        self.config.save();
                        self.fav_editing_slot = None;
                    }
                    if hw_button(
                        ui,
                        &self.palette,
                        "Delete Slot",
                        84.0,
                        26.0,
                        false,
                        self.connected,
                    )
                    .on_hover_text("Remove preset from receiver memory (FVDEL)")
                    .clicked()
                    {
                        self.send_cmd(format_favorite_delete(slot));
                        self.send_cmd("FV ?");
                        self.fav_editing_slot = None;
                    }
                    if hw_button(ui, &self.palette, "Cancel", 68.0, 26.0, false, true).clicked() {
                        self.fav_editing_slot = None;
                    }
                });
            });
            ui.add_space(4.0);
        }

        let slots: Vec<u8> = if self.fav_show_all {
            (1..=50).collect()
        } else {
            let populated: Vec<u8> = (1u8..=50)
                .filter(|&slot| {
                    self.state.favorites[(slot - 1) as usize].is_some()
                        || self.config.favorite_labels.contains_key(&slot)
                })
                .collect();
            if populated.is_empty() {
                (1..=12).collect()
            } else {
                populated
            }
        };

        for chunk in slots.chunks(2) {
            ui.columns(2, |cols| {
                for (i, &slot) in chunk.iter().enumerate() {
                    let display_name = self
                        .config
                        .favorite_labels
                        .get(&slot)
                        .cloned()
                        .or_else(|| self.state.favorites[(slot - 1) as usize].clone())
                        .unwrap_or_else(|| "Empty".to_string());
                    let caption = format!("{slot:02} · {display_name}");
                    let resp = hw_button_mono(
                        &mut cols[i],
                        &self.palette,
                        &caption,
                        0.0,
                        28.0,
                        self.fav_save_mode,
                        self.connected,
                    )
                    .on_hover_text("Left-click: Recall Favorite / Store · Right-click: Rename or Delete");

                    if resp.clicked() {
                        if self.fav_save_mode {
                            self.send_cmd(format_favorite_store(slot));
                            self.send_cmd("FV ?");
                            self.fav_save_mode = false;
                        } else {
                            self.telnet.send(ClientAction::RecallFavorite(slot));
                        }
                    }
                    if resp.secondary_clicked() {
                        self.fav_editing_slot = Some(slot);
                        self.fav_label_draft = self
                            .config
                            .favorite_labels
                            .get(&slot)
                            .cloned()
                            .unwrap_or_default();
                    }
                }
            });
            ui.add_space(3.0);
        }
    }

    fn tab_display_and_timers(&mut self, ui: &mut egui::Ui) {
        section_heading(ui, &self.palette, "FRONT OLED DIMMER & PANEL ILLUMINATION");
        ui.add_space(4.0);

        self.palette.well_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(102.0, 26.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(
                            RichText::new("OLED Dimmer:")
                                .size(11.5)
                                .color(self.palette.text_secondary),
                        );
                    },
                );
                ui.columns(5, |cols| {
                    let modes = DimmerMode::all();
                    for (i, &mode) in modes.iter().enumerate() {
                        let active = self.state.dimmer == Some(mode);
                        if hw_button(
                            &mut cols[i],
                            &self.palette,
                            mode.label(),
                            0.0,
                            26.0,
                            active,
                            self.connected,
                        )
                        .clicked()
                        {
                            self.state.dimmer = Some(mode);
                            self.send_cmd(mode.command());
                        }
                    }
                    if hw_button(
                        &mut cols[4],
                        &self.palette,
                        "Cycle",
                        0.0,
                        26.0,
                        false,
                        self.connected,
                    )
                    .clicked()
                    {
                        self.send_cmd("DIM SEL");
                    }
                });
            });

            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(102.0, 26.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(
                            RichText::new("Illumination:")
                                .size(11.5)
                                .color(self.palette.text_secondary),
                        );
                    },
                );
                ui.columns(5, |cols| {
                    for (i, &col) in IlluminationColor::all().iter().enumerate() {
                        let active = self.state.illumination == Some(col);
                        let swatch = match col {
                            IlluminationColor::White => Color32::from_rgb(0xEC, 0xEF, 0xF2),
                            IlluminationColor::Blue => Color32::from_rgb(0x4E, 0x89, 0xC8),
                            IlluminationColor::Green => Color32::from_rgb(0x5A, 0xA8, 0x6E),
                            IlluminationColor::Orange => Color32::from_rgb(0xE0, 0x8A, 0x2E),
                            IlluminationColor::Off => Color32::from_rgb(0x48, 0x45, 0x40),
                        };
                        if hw_swatch_button(
                            &mut cols[i],
                            &self.palette,
                            col.label(),
                            swatch,
                            active,
                            0.0,
                            26.0,
                            self.connected,
                        )
                        .clicked()
                        {
                            self.state.illumination = Some(col);
                            self.send_cmd(col.command());
                        }
                    }
                });
            });
        });

        ui.add_space(8.0);
        section_heading(ui, &self.palette, "SLEEP TIMER");
        ui.add_space(4.0);

        self.palette.well_frame().show(ui, |ui| {
            ui.columns(7, |cols| {
                if hw_button_mono(
                    &mut cols[0],
                    &self.palette,
                    "Off",
                    0.0,
                    26.0,
                    self.state.sleep_minutes.is_none(),
                    self.connected,
                )
                .clicked()
                {
                    self.state.sleep_minutes = None;
                    self.send_cmd(format_sleep_command(None));
                }

                for (idx, mins) in [10u16, 20, 30, 45, 60, 90].into_iter().enumerate() {
                    let active = self.state.sleep_minutes == Some(mins);
                    if hw_button_mono(
                        &mut cols[idx + 1],
                        &self.palette,
                        &format!("{mins}m"),
                        0.0,
                        26.0,
                        active,
                        self.connected,
                    )
                    .clicked()
                    {
                        self.state.sleep_minutes = Some(mins);
                        self.send_cmd(format_sleep_command(Some(mins)));
                    }
                }
            });

            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Custom duration:")
                        .size(11.5)
                        .color(self.palette.text_secondary),
                );
                ui.add(
                    egui::DragValue::new(&mut self.custom_sleep_mins)
                        .range(1..=120)
                        .suffix(" min"),
                );
                if hw_button(
                    ui,
                    &self.palette,
                    "Set Custom",
                    96.0,
                    26.0,
                    false,
                    self.connected,
                )
                .clicked()
                {
                    self.state.sleep_minutes = Some(self.custom_sleep_mins);
                    self.send_cmd(format_sleep_command(Some(self.custom_sleep_mins)));
                }
            });
        });

        ui.add_space(8.0);
        section_heading(ui, &self.palette, "ALARM & SCHEDULE TIMERS");
        ui.add_space(4.0);

        ui.columns(2, |cols| {
            self.render_timer_card(&mut cols[0], true);
            self.render_timer_card(&mut cols[1], false);
        });
    }

    fn render_timer_card(&mut self, ui: &mut egui::Ui, is_once: bool) {
        let title = if is_once {
            "ONCE TIMER"
        } else {
            "EVERYDAY TIMER"
        };
        let on_cmd = if is_once { "TOON" } else { "TEON" };
        let off_cmd = if is_once { "TOOFF" } else { "TEOFF" };
        let prefix = if is_once { "TSONCE" } else { "TSEVERY" };
        let id_salt = if is_once { "once_src" } else { "every_src" };

        let mut draft = if is_once {
            self.once_draft.clone()
        } else {
            self.every_draft.clone()
        };

        let mut pending_cmd: Option<String> = None;

        self.palette.well_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(title)
                        .size(11.0)
                        .strong()
                        .color(self.palette.accent_brass),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if hw_toggle_button(
                        ui,
                        &self.palette,
                        if draft.enabled { "ENABLED" } else { "DISABLED" },
                        draft.enabled,
                        self.palette.led_green,
                        96.0,
                        24.0,
                        self.connected,
                    ) {
                        draft.enabled = !draft.enabled;
                        pending_cmd =
                            Some(if draft.enabled { on_cmd } else { off_cmd }.to_string());
                    }
                });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Start:").size(11.0));
                ui.add(egui::DragValue::new(&mut draft.start_hour).range(0..=23).prefix("H "));
                ui.add(egui::DragValue::new(&mut draft.start_min).range(0..=59).prefix("M "));
                ui.add_space(4.0);
                ui.label(RichText::new("Stop:").size(11.0));
                ui.add(egui::DragValue::new(&mut draft.stop_hour).range(0..=23).prefix("H "));
                ui.add(egui::DragValue::new(&mut draft.stop_min).range(0..=59).prefix("M "));
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Source:").size(11.0));
                let current_label = TimerSchedule::timer_sources()
                    .iter()
                    .find(|(c, _, _)| *c == draft.source_code)
                    .map(|(_, l, _)| *l)
                    .unwrap_or("Favorites");
                egui::ComboBox::from_id_salt(id_salt)
                    .width(96.0)
                    .selected_text(current_label)
                    .show_ui(ui, |ui| {
                        for (code, label, _) in TimerSchedule::timer_sources() {
                            if ui
                                .selectable_label(draft.source_code == *code, *label)
                                .clicked()
                            {
                                draft.source_code = (*code).to_string();
                            }
                        }
                    });

                if matches!(draft.source_code.as_str(), "FV" | "IR") {
                    ui.label(RichText::new("Ch:").size(11.0));
                    ui.add(egui::DragValue::new(&mut draft.preset).range(1..=50));
                }
            });

            ui.add_space(5.0);
            let preview = draft.format_command(prefix);
            if hw_button(
                ui,
                &self.palette,
                "Apply Schedule",
                0.0,
                26.0,
                false,
                self.connected,
            )
            .clicked()
            {
                pending_cmd = Some(preview.clone());
            }
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!("Wire: {preview}"))
                    .monospace()
                    .size(10.0)
                    .color(self.palette.text_muted),
            );
        });

        if is_once {
            self.once_draft = draft;
        } else {
            self.every_draft = draft;
        }

        if let Some(cmd) = pending_cmd {
            self.send_cmd(cmd);
        }
    }

    /// Renders the persistent bottom status bar (`^ CONSOLE`, log/error preview, version, link badge) and expandable log drawer.
    fn render_console_drawer(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("console_drawer")
            .frame(
                egui::Frame::new()
                    .fill(self.palette.deck_panel)
                    .stroke(Stroke::new(1.0_f32, self.palette.border_hairline))
                    .inner_margin(Margin::symmetric(10, 4)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let toggle_lbl = if self.console_open {
                        "v CONSOLE"
                    } else {
                        "^ CONSOLE"
                    };
                    if hw_button_mono(
                        ui,
                        &self.palette,
                        toggle_lbl,
                        92.0,
                        22.0,
                        self.console_open,
                        true,
                    )
                    .on_hover_text("Toggle live Telnet/HTTP console (F12 or Ctrl+`)")
                    .clicked()
                    {
                        self.toggle_console(ctx);
                    }

                    ui.add_space(4.0);
                    let preview_w = (ui.available_width() - 165.0).max(40.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(preview_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            if !self.connected
                                && let Some(err) = &self.last_error
                            {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("LINK NOTICE: {err}"))
                                            .monospace()
                                            .size(10.5)
                                            .color(self.palette.led_red),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(err);
                            } else if let Some(last) = self.logs.back() {
                                let arrow = match last.direction {
                                    LogDirection::Tx => "TX",
                                    LogDirection::Rx => "RX",
                                    LogDirection::Sys => "SYS",
                                };
                                let preview = format!("[{}] {}: {}", last.timestamp, arrow, last.text);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(preview)
                                            .monospace()
                                            .size(10.5)
                                            .color(self.palette.text_muted),
                                    )
                                    .truncate(),
                                );
                            } else {
                                ui.label(
                                    RichText::new("Ready — click ^ CONSOLE or press F12")
                                        .monospace()
                                        .size(10.5)
                                        .color(self.palette.text_muted),
                                );
                            }
                        },
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let badge = if self.demo_mode {
                            "DEMO"
                        } else if self.connected {
                            "LINKED"
                        } else {
                            "DISCONNECTED"
                        };
                        let badge_col = if self.demo_mode {
                            self.palette.accent_amber
                        } else if self.connected {
                            self.palette.led_green
                        } else {
                            self.palette.text_muted
                        };
                        ui.label(
                            RichText::new(badge)
                                .monospace()
                                .size(10.0)
                                .strong()
                                .color(badge_col),
                        );
                        ui.label(
                            RichText::new("·")
                                .monospace()
                                .size(10.0)
                                .color(self.palette.text_muted),
                        );
                        ui.label(
                            RichText::new(format!("v{}", env!("APP_VERSION_SHORT")))
                                .monospace()
                                .size(10.0)
                                .color(self.palette.text_muted),
                        )
                        .on_hover_text(format!("Marantz M-CR510 Control v{}", env!("APP_VERSION_FULL")));
                    });
                });

                if self.console_open {
                    ui.add_space(4.0);
                    let sep_rect = ui.available_rect_before_wrap();
                    ui.painter().line_segment(
                        [
                            egui::Pos2::new(sep_rect.left(), sep_rect.top()),
                            egui::Pos2::new(sep_rect.right(), sep_rect.top()),
                        ],
                        Stroke::new(1.0_f32, self.palette.border_subtle),
                    );
                    ui.add_space(5.0);

                    ui.horizontal(|ui| {
                        let enter_hit = ui
                            .add_sized(
                                [205.0, 26.0],
                                egui::TextEdit::singleline(&mut self.raw_cmd_input)
                                    .hint_text("Raw cmd (e.g. PW?, MV25)")
                                    .font(FontId::monospace(11.5)),
                            )
                            .lost_focus()
                            && ui.input(|i| i.key_pressed(Key::Enter));

                        if (hw_button(
                            ui,
                            &self.palette,
                            "Send",
                            58.0,
                            26.0,
                            false,
                            self.connected,
                        )
                        .clicked()
                            || enter_hit)
                            && !self.raw_cmd_input.trim().is_empty()
                        {
                            let cmd = self.raw_cmd_input.trim().to_string();
                            self.send_cmd(cmd);
                            self.raw_cmd_input.clear();
                        }

                        if hw_button(ui, &self.palette, "Clear", 58.0, 26.0, false, true).clicked()
                        {
                            self.logs.clear();
                        }
                        ui.checkbox(&mut self.log_auto_scroll, "Auto-scroll");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("v{}", env!("APP_VERSION_SHORT")))
                                    .size(10.0)
                                    .monospace()
                                    .color(self.palette.text_muted),
                            )
                            .on_hover_text(format!("v{}", env!("APP_VERSION_FULL")));
                            ui.label(
                                RichText::new("·")
                                    .size(10.0)
                                    .color(self.palette.text_muted),
                            );
                            if ui
                                .link(
                                    RichText::new("Troubleshooting ↗")
                                        .size(10.5)
                                        .color(self.palette.accent_brass),
                                )
                                .on_hover_text(TROUBLESHOOTING_URL)
                                .clicked()
                            {
                                crate::win_chrome::open_https_url(TROUBLESHOOTING_URL);
                            }
                            ui.label(
                                RichText::new("·")
                                    .size(10.0)
                                    .color(self.palette.text_muted),
                            );
                            if ui
                                .link(
                                    RichText::new("GitHub ↗")
                                        .size(10.5)
                                        .color(self.palette.accent_brass),
                                )
                                .on_hover_text(GITHUB_REPO_URL)
                                .clicked()
                            {
                                crate::win_chrome::open_https_url(GITHUB_REPO_URL);
                            }
                        });
                    });

                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(self.palette.oled_bg)
                        .stroke(Stroke::new(1.0_f32, self.palette.oled_border))
                        .corner_radius(CornerRadius::same(3))
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("telnet_log_scroll")
                                .max_height(138.0)
                                .min_scrolled_height(138.0)
                                .stick_to_bottom(self.log_auto_scroll)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    for entry in &self.logs {
                                        let (arrow, col) = match entry.direction {
                                            LogDirection::Tx => ("TX ->", self.palette.accent_brass),
                                            LogDirection::Rx => ("RX <-", self.palette.oled_text),
                                            LogDirection::Sys => ("SYS *", self.palette.accent_amber),
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "[{}] {}  {}",
                                                entry.timestamp, arrow, entry.text
                                            ))
                                            .monospace()
                                            .size(11.0)
                                            .color(col),
                                        );
                                    }
                                });
                        });
                }
            });
    }

    /// Renders the floating Setup & Preferences modal (IP/Port connection, Scan LAN, Finish, Demo, Soft Limit, `SI` aliases).
    fn render_setup_window(&mut self, ctx: &egui::Context) {
        if !self.show_setup {
            return;
        }
        let mut open = self.show_setup;
        egui::Window::new("Setup & Preferences")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(470.0)
            .show(ctx, |ui| {
                section_heading(ui, &self.palette, "RECEIVER CONNECTION");
                ui.add_space(4.0);
                self.palette.well_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let (led_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(12.0), egui::Sense::hover());
                        let led_col = if self.connected {
                            if self.demo_mode {
                                self.palette.accent_amber
                            } else {
                                self.palette.led_green
                            }
                        } else {
                            self.palette.led_red
                        };
                        status_led(
                            ui.painter(),
                            led_rect.center(),
                            3.8,
                            led_col,
                            self.connected || self.last_error.is_some(),
                        );

                        let host_resp = ui.add_sized(
                            [150.0, 26.0],
                            egui::TextEdit::singleline(&mut self.host_input)
                                .hint_text("192.168.1.50")
                                .font(FontId::monospace(13.0))
                                .horizontal_align(Align::Center)
                                .vertical_align(Align::Center),
                        );

                        if !self.config.recent_hosts.is_empty() {
                            egui::ComboBox::from_id_salt("recent_hosts_combo")
                                .width(18.0)
                                .height(26.0)
                                .selected_text("")
                                .show_ui(ui, |ui| {
                                    for h in self.config.recent_hosts.clone() {
                                        if ui.selectable_label(self.host_input == h, &h).clicked() {
                                            self.host_input = h;
                                        }
                                    }
                                });
                        }

                        ui.label(
                            RichText::new(":")
                                .monospace()
                                .size(13.0)
                                .strong()
                                .color(self.palette.text_muted),
                        );
                        let port_resp = ui.add_sized(
                            [42.0, 26.0],
                            egui::TextEdit::singleline(&mut self.port_input)
                                .font(FontId::monospace(13.0))
                                .horizontal_align(Align::Center)
                                .vertical_align(Align::Center),
                        );

                        let enter_connect = (host_resp.lost_focus() || port_resp.lost_focus())
                            && ui.input(|i| i.key_pressed(Key::Enter));

                        if self.connected && !self.demo_mode {
                            if hw_button(
                                ui,
                                &self.palette,
                                "Disconnect",
                                84.0,
                                26.0,
                                false,
                                true,
                            )
                            .clicked()
                            {
                                self.telnet.send(ClientAction::Disconnect);
                            }
                        } else if hw_button(
                            ui,
                            &self.palette,
                            "Connect",
                            84.0,
                            26.0,
                            false,
                            true,
                        )
                        .clicked()
                            || enter_connect
                        {
                            self.trigger_connect();
                        }
                    });

                    if let Some(err) = &self.last_error {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("LINK NOTICE: {err}"))
                                .size(10.5)
                                .monospace()
                                .color(self.palette.led_red),
                        );
                        if let Some(hint) = crate::telnet::troubleshooting_hint(err) {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(format!("Tip: {hint}"))
                                    .size(10.5)
                                    .color(self.palette.text_secondary),
                            );
                        }
                        if ui
                            .link(
                                RichText::new("Troubleshooting Guide ↗")
                                    .size(10.5)
                                    .color(self.palette.accent_brass),
                            )
                            .on_hover_text(TROUBLESHOOTING_URL)
                            .clicked()
                        {
                            crate::win_chrome::open_https_url(TROUBLESHOOTING_URL);
                        }
                    }
                });

                ui.add_space(8.0);
                section_heading(ui, &self.palette, "UTILITIES & DISPLAY");
                ui.add_space(4.0);
                ui.columns(4, |cols| {
                    if hw_button(&mut cols[0], &self.palette, "Scan LAN", 0.0, 28.0, false, true)
                        .clicked()
                    {
                        self.show_discovery = true;
                        self.scanning_lan = true;
                        self.discovered.clear();
                        self.discovery_rx = Some(scan_lan_async(ctx.clone()));
                    }
                    if hw_button(
                        &mut cols[1],
                        &self.palette,
                        "Sync",
                        0.0,
                        28.0,
                        false,
                        self.connected,
                    )
                    .on_hover_text("Query all receiver parameters")
                    .clicked()
                    {
                        self.telnet.send(ClientAction::QueryAll);
                    }
                    let theme_txt = match self.config.theme {
                        ThemeKind::Graphite => "Graphite",
                        ThemeKind::Silver => "Silver",
                    };
                    if hw_button(&mut cols[2], &self.palette, theme_txt, 0.0, 28.0, false, true)
                        .on_hover_text("Switch hardware finish (Graphite / Silver)")
                        .clicked()
                    {
                        self.config.theme = match self.config.theme {
                            ThemeKind::Graphite => ThemeKind::Silver,
                            ThemeKind::Silver => ThemeKind::Graphite,
                        };
                        self.palette = HardwarePalette::from_kind(self.config.theme);
                        self.palette.apply_to_ctx(ctx);
                        if self.persist_theme {
                            self.config.save();
                        }
                    }
                    if hw_button(
                        &mut cols[3],
                        &self.palette,
                        if self.demo_mode { "Exit Demo" } else { "Demo" },
                        0.0,
                        28.0,
                        self.demo_mode,
                        true,
                    )
                    .clicked()
                    {
                        if self.demo_mode {
                            self.telnet.send(ClientAction::Disconnect);
                        } else {
                            self.telnet.send(ClientAction::StartDemo);
                        }
                    }
                });

                ui.add_space(8.0);
                section_heading(ui, &self.palette, "CONNECTION & SAFETY PREFERENCES");
                ui.add_space(4.0);
                self.palette.well_frame().show(ui, |ui| {
                    let limit_txt = format!("VOL {}", self.config.volume_soft_limit);
                    if let Some(new_limit) = unipolar_fader(
                        ui,
                        &self.palette,
                        "SOFT LIMIT",
                        self.config.volume_soft_limit,
                        10,
                        60,
                        &limit_txt,
                        true,
                    ) {
                        self.config.volume_soft_limit = new_limit;
                        self.config.save();
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [86.0, 22.0],
                            egui::Label::new(
                                RichText::new("OSD POLL")
                                    .size(10.5)
                                    .monospace()
                                    .color(self.palette.text_secondary),
                            ),
                        );
                        for (label, secs) in [
                            ("OFF", 0u64),
                            ("10s", 10),
                            ("15s", 15),
                            ("30s", 30),
                            ("60s", 60),
                        ] {
                            let active = self.config.osd_poll_secs == secs;
                            if hw_button(ui, &self.palette, label, 46.0, 22.0, active, true)
                                .on_hover_text("Background HTTP OSD poll rate (throttles in background, pauses when minimized)")
                                .clicked()
                            {
                                self.config.osd_poll_secs = secs;
                                self.config.save();
                                self.telnet.send(ClientAction::SetOsdPollSecs(secs));
                            }
                        }
                    });
                });

                ui.add_space(8.0);
                section_heading(ui, &self.palette, "INPUT WIRE CODE OVERRIDES (SI...)");
                ui.add_space(4.0);
                self.palette.well_frame().show(ui, |ui| {
                    ui.label(
                        RichText::new("Customize the SI parameter sent for each input if your firmware uses an alias.")
                            .size(10.5)
                            .color(self.palette.text_secondary),
                    );
                    ui.add_space(4.0);

                    let mut edited = false;
                    egui::Grid::new("input_override_grid")
                        .num_columns(4)
                        .spacing([10.0, 4.0])
                        .show(ui, |ui| {
                            let fields: [(&str, &mut String); 9] = [
                                (
                                    "Internet Radio",
                                    &mut self.config.input_overrides.internet_radio,
                                ),
                                ("Music Server", &mut self.config.input_overrides.music_server),
                                ("Spotify", &mut self.config.input_overrides.spotify),
                                ("AirPlay", &mut self.config.input_overrides.airplay),
                                ("USB Front", &mut self.config.input_overrides.usb_front),
                                ("USB Rear", &mut self.config.input_overrides.usb_rear),
                                ("Optical In", &mut self.config.input_overrides.optical_in),
                                ("Analog In", &mut self.config.input_overrides.analog_in),
                                ("Favorites", &mut self.config.input_overrides.favorites),
                            ];
                            for (idx, (label, val)) in fields.into_iter().enumerate() {
                                ui.label(RichText::new(label).size(11.0));
                                if ui
                                    .add_sized(
                                        [96.0, 24.0],
                                        egui::TextEdit::singleline(val).font(FontId::monospace(11.0)),
                                    )
                                    .changed()
                                {
                                    edited = true;
                                }
                                if idx % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });

                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        if hw_button(
                            ui,
                            &self.palette,
                            "Reset Defaults",
                            114.0,
                            26.0,
                            false,
                            true,
                        )
                        .clicked()
                        {
                            self.config.input_overrides = InputCodeMap::default();
                            edited = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("v{}", env!("APP_VERSION_SHORT")))
                                    .size(10.0)
                                    .monospace()
                                    .color(self.palette.text_muted),
                            )
                            .on_hover_text(format!("v{}", env!("APP_VERSION_FULL")));
                            ui.label(
                                RichText::new("·")
                                    .size(10.0)
                                    .color(self.palette.text_muted),
                            );
                            if ui
                                .link(
                                    RichText::new("Troubleshooting ↗")
                                        .size(10.5)
                                        .color(self.palette.accent_brass),
                                )
                                .on_hover_text(TROUBLESHOOTING_URL)
                                .clicked()
                            {
                                crate::win_chrome::open_https_url(TROUBLESHOOTING_URL);
                            }
                            ui.label(
                                RichText::new("·")
                                    .size(10.0)
                                    .color(self.palette.text_muted),
                            );
                            if ui
                                .link(
                                    RichText::new("GitHub ↗")
                                        .size(10.5)
                                        .color(self.palette.accent_brass),
                                )
                                .on_hover_text(GITHUB_REPO_URL)
                                .clicked()
                            {
                                crate::win_chrome::open_https_url(GITHUB_REPO_URL);
                            }
                        });
                    });

                    if edited {
                        self.config.save();
                        self.telnet
                            .send(ClientAction::UpdateInputMap(self.config.input_overrides.clone()));
                    }
                });
            });
        self.show_setup = open;
    }

    /// Renders the Marantz-only LAN discovery modal listing mDNS and SSDP/UPnP scan results.
    fn render_discovery_window(&mut self, ctx: &egui::Context) {
        if !self.show_discovery {
            return;
        }
        let mut open = self.show_discovery;
        egui::Window::new("Marantz LAN Discovery (mDNS & SSDP)")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(450.0)
            .show(ctx, |ui| {
                if self.scanning_lan {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Scanning local network for Marantz receivers via mDNS & SSDP...");
                    });
                } else if self.discovered.is_empty() {
                    ui.label("No Marantz devices found on this network.");
                    ui.label(
                        RichText::new("Verify Network Control is set to 'Always On' on your M-CR510 and Windows Firewall allows local UDP.")
                            .size(11.0)
                            .color(self.palette.text_secondary),
                    );
                } else {
                    for dev in self.discovered.clone() {
                        self.palette.well_frame().show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(&dev.name)
                                            .strong()
                                            .color(self.palette.accent_brass),
                                    );
                                    let subtitle = match &dev.mdns_host {
                                        Some(host) => format!("{} · {} · {}", dev.ip, host, dev.model),
                                        None => format!("{} · {}", dev.ip, dev.model),
                                    };
                                    ui.label(
                                        RichText::new(subtitle)
                                            .monospace()
                                            .size(11.0)
                                            .color(self.palette.text_muted),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if hw_button(
                                        ui,
                                        &self.palette,
                                        "Connect",
                                        86.0,
                                        30.0,
                                        true,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        self.host_input = dev.ip;
                                        self.show_discovery = false;
                                        self.trigger_connect();
                                    }
                                });
                            });
                        });
                        ui.add_space(4.0);
                    }
                }

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if !self.scanning_lan
                        && hw_button(ui, &self.palette, "Rescan", 86.0, 30.0, false, true).clicked()
                    {
                        self.scanning_lan = true;
                        self.discovered.clear();
                        self.discovery_rx = Some(scan_lan_async(ctx.clone()));
                    }
                });
            });
        self.show_discovery = open;
    }

    /// Renders the larger standalone Web Radio Browser window (`960 x 620`).
    fn render_radio_browser_window(&mut self, ctx: &egui::Context) {
        if !self.show_radio_browser || self.radio_screenshot_embedded {
            return;
        }
        let vp_id = egui::ViewportId::from_hash_of("radio_browser_window");
        let builder = egui::ViewportBuilder::default()
            .with_title("Web Radio Browser — Marantz M-CR510 Control")
            .with_icon(std::sync::Arc::new(crate::win_chrome::app_icon_data()))
            .with_inner_size([RADIO_WINDOW_WIDTH, RADIO_WINDOW_HEIGHT])
            .with_min_inner_size([RADIO_MIN_WIDTH, RADIO_MIN_HEIGHT]);

        ctx.show_viewport_immediate(vp_id, builder, |vp_ctx, _class| {
            if vp_ctx.input(|i| i.viewport().close_requested()) {
                self.show_radio_browser = false;
                return;
            }
            self.palette.apply_to_ctx(vp_ctx);
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(self.palette.chassis_bg)
                        .inner_margin(Margin::same(10)),
                )
                .show(vp_ctx, |ui| {
                    self.render_radio_browser_contents(ui);
                });
        });
    }

    /// Renders search controls, station list, metadata description, best-first quality selector, and playback controls.
    fn render_radio_browser_contents(&mut self, ui: &mut egui::Ui) {
        let mut trigger_search = false;
        let mut clear_to_popular = false;

        // 1. Top Search & Filter Toolbar
        self.palette.panel_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Station:")
                        .size(11.0)
                        .color(self.palette.text_secondary),
                );
                let name_resp = ui.add_sized(
                    [165.0, 24.0],
                    egui::TextEdit::singleline(&mut self.radio_query.name)
                        .hint_text("Name (e.g. Jazz, BBC)"),
                );
                if name_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    trigger_search = true;
                }

                ui.label(
                    RichText::new("Tag:")
                        .size(11.0)
                        .color(self.palette.text_secondary),
                );
                let tag_resp = ui.add_sized(
                    [110.0, 24.0],
                    egui::TextEdit::singleline(&mut self.radio_query.tag)
                        .hint_text("Genre / tag"),
                );
                if tag_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    trigger_search = true;
                }

                let cur_country = RADIO_COUNTRIES
                    .iter()
                    .find(|(cc, _)| *cc == self.radio_query.countrycode)
                    .map(|(_, label)| *label)
                    .unwrap_or("Country");
                let prev_country = self.radio_query.countrycode.clone();
                egui::ComboBox::from_id_salt("radio_country_combo")
                    .width(126.0)
                    .selected_text(RichText::new(cur_country).size(11.0))
                    .show_ui(ui, |ui| {
                        for &(code, label) in RADIO_COUNTRIES {
                            ui.selectable_value(
                                &mut self.radio_query.countrycode,
                                code.to_string(),
                                label,
                            );
                        }
                    });
                if self.radio_query.countrycode != prev_country {
                    trigger_search = true;
                }

                if hw_button(ui, &self.palette, "Search", 68.0, 24.0, true, !self.radio_loading)
                    .clicked()
                {
                    trigger_search = true;
                }
                if hw_button(ui, &self.palette, "Popular", 66.0, 24.0, false, !self.radio_loading)
                    .on_hover_text("Reset filters and load top popular compatible stations")
                    .clicked()
                {
                    clear_to_popular = true;
                }

                let saved_lbl = format!("★ Saved ({})", self.config.web_radio_bookmarks.len());
                if hw_button(
                    ui,
                    &self.palette,
                    &saved_lbl,
                    90.0,
                    24.0,
                    self.radio_show_saved_only,
                    true,
                )
                .on_hover_text("Show locally bookmarked web radio stations")
                .clicked()
                {
                    self.radio_show_saved_only = !self.radio_show_saved_only;
                    self.radio_selected_variant = 0;
                }
            });

            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Min:")
                        .size(11.0)
                        .color(self.palette.text_secondary),
                );
                for &min_q in MinBitrateFilter::all() {
                    let active = self.radio_query.min_bitrate == min_q;
                    if hw_button(ui, &self.palette, min_q.label(), 42.0, 22.0, active, true)
                        .clicked()
                    {
                        self.radio_query.min_bitrate = min_q;
                        if min_q == MinBitrateFilter::Lossless {
                            self.radio_query.codec = CodecFilter::Flac;
                        }
                        trigger_search = true;
                    }
                }

                ui.add_space(6.0);
                ui.label(
                    RichText::new("Codec:")
                        .size(11.0)
                        .color(self.palette.text_secondary),
                );
                for &codec in CodecFilter::all() {
                    let active = self.radio_query.codec == codec;
                    if hw_button(ui, &self.palette, codec.label(), 40.0, 22.0, active, true)
                        .clicked()
                    {
                        self.radio_query.codec = codec;
                        trigger_search = true;
                    }
                }

                ui.add_space(6.0);
                ui.label(
                    RichText::new("Sort:")
                        .size(11.0)
                        .color(self.palette.text_secondary),
                );
                let prev_sort = self.radio_query.sort;
                egui::ComboBox::from_id_salt("radio_sort_combo")
                    .width(98.0)
                    .selected_text(RichText::new(self.radio_query.sort.label()).size(11.0))
                    .show_ui(ui, |ui| {
                        for &sort in RadioSort::all() {
                            ui.selectable_value(&mut self.radio_query.sort, sort, sort.label());
                        }
                    });
                if self.radio_query.sort != prev_sort {
                    trigger_search = true;
                }

                let prev_http = self.radio_query.http_only;
                ui.checkbox(&mut self.radio_query.http_only, "M-CR510 compatible")
                    .on_hover_text(
                        "Show MP3/FLAC/WAV/WMA streams playable by the M-CR510 (plain HTTP plays directly; HTTPS streams automatically downgrade to HTTP or use the built-in local relay; excludes HLS and raw ADTS AAC)",
                    );
                if self.radio_query.http_only != prev_http {
                    trigger_search = true;
                }
            });
        });

        if clear_to_popular {
            self.radio_query.name.clear();
            self.radio_query.tag.clear();
            self.radio_query.countrycode.clear();
            self.radio_query.codec = CodecFilter::All;
            self.radio_query.min_bitrate = MinBitrateFilter::Any;
            self.radio_query.sort = RadioSort::Popular;
            self.start_radio_search(ui.ctx());
        } else if trigger_search {
            self.start_radio_search(ui.ctx());
        }

        ui.add_space(8.0);

        // Build active view list (either Radio Browser results or local Saved Bookmarks)
        let active_list: Vec<RadioStationGroup> = if self.radio_show_saved_only {
            self.config
                .web_radio_bookmarks
                .iter()
                .enumerate()
                .map(|(idx, s)| s.to_group(idx))
                .collect()
        } else {
            self.radio_results.clone()
        };

        // Ensure a valid selection exists if list is non-empty
        if !active_list.is_empty()
            && !self
                .radio_selected_id
                .as_ref()
                .is_some_and(|id| active_list.iter().any(|g| &g.id == id))
        {
            self.radio_selected_id = Some(active_list[0].id.clone());
            self.radio_selected_variant = 0;
        }

        // 2. Main Split Content Area (Left Station List | Right Station Detail & Stream Controls)
        let body_h = (ui.available_height() - 28.0).max(200.0);
        let total_w = ui.available_width();
        let left_w = (total_w * 0.54).max(340.0);
        let right_w = (total_w - left_w - 8.0).max(260.0);

        let mut clicked_play: Option<(RadioStationGroup, usize)> = None;
        let mut clicked_bookmark: Option<(RadioStationGroup, StreamVariant)> = None;
        let mut clicked_stop = false;

        ui.allocate_ui_with_layout(
            Vec2::new(total_w, body_h),
            Layout::left_to_right(Align::Min),
            |ui| {
                // Left Pane: Filterable Station List
                ui.allocate_ui_with_layout(
                    Vec2::new(left_w, body_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        self.palette.panel_frame().show(ui, |ui| {
                            ui.set_min_height((body_h - 16.0).max(160.0));
                            ui.horizontal(|ui| {
                                let title = if self.radio_show_saved_only {
                                    format!("SAVED BOOKMARKS ({})", active_list.len())
                                } else {
                                    format!("STATIONS ({})", active_list.len())
                                };
                                section_heading(ui, &self.palette, &title);
                                if self.radio_loading {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new("Searching…")
                                                .size(10.5)
                                                .color(self.palette.accent_amber),
                                        );
                                        ui.spinner();
                                    });
                                }
                            });
                            if let Some(err) = &self.radio_error
                                && !self.radio_show_saved_only
                            {
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(err)
                                        .size(10.5)
                                        .color(self.palette.led_red),
                                );
                            }
                            ui.add_space(4.0);

                            egui::ScrollArea::vertical()
                                .id_salt("radio_station_list")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if active_list.is_empty() && !self.radio_loading {
                                        ui.add_space(16.0);
                                        let empty_msg = if self.radio_show_saved_only {
                                            "No saved web radio bookmarks yet. Select a station and click '★ Save'."
                                        } else {
                                            "No matching stations found. Try broadening your name, tag, or quality filters."
                                        };
                                        ui.label(
                                            RichText::new(empty_msg)
                                                .size(11.5)
                                                .color(self.palette.text_secondary),
                                        );
                                        return;
                                    }

                                    for group in &active_list {
                                        let is_selected =
                                            self.radio_selected_id.as_deref() == Some(group.id.as_str());
                                        let is_playing = self.radio_playing_url.as_ref().is_some_and(|u| {
                                            group.variants.iter().any(|v| &v.url == u)
                                        });
                                        let best = group.best_variant();
                                        let badge = best.short_badge();
                                        let multi_suffix = if group.variants.len() > 1 {
                                            format!(" (+{})", group.variants.len() - 1)
                                        } else {
                                            String::new()
                                        };

                                        let row_h = 42.0_f32;
                                        let (rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(ui.available_width(), row_h),
                                            egui::Sense::click(),
                                        );
                                        let p = ui.painter_at(rect);

                                        let fill = if is_selected {
                                            self.palette.accent_brass.gamma_multiply(0.18)
                                        } else if resp.hovered() {
                                            self.palette.control_hover
                                        } else {
                                            self.palette.control_face
                                        };
                                        let border = if is_selected {
                                            self.palette.accent_brass
                                        } else {
                                            self.palette.border_subtle
                                        };
                                        p.rect(
                                            rect,
                                            CornerRadius::same(3),
                                            fill,
                                            Stroke::new(1.0_f32, border),
                                            StrokeKind::Inside,
                                        );

                                        // Top line: LED (optional) + station name + best quality badge
                                        let mut text_left = rect.left() + 8.0;
                                        if is_playing {
                                            status_led(
                                                &p,
                                                egui::Pos2::new(text_left + 4.0, rect.top() + 13.0),
                                                3.5,
                                                self.palette.led_green,
                                                true,
                                            );
                                            text_left += 13.0;
                                        }

                                        let badge_text = format!("{badge}{multi_suffix}");
                                        let badge_font = FontId::monospace(10.0);
                                        let badge_galley = p.layout_no_wrap(
                                            badge_text.clone(),
                                            badge_font.clone(),
                                            self.palette.accent_brass,
                                        );
                                        let badge_w = badge_galley.size().x + 12.0;
                                        let badge_rect = egui::Rect::from_min_max(
                                            egui::Pos2::new(rect.right() - badge_w - 6.0, rect.top() + 5.0),
                                            egui::Pos2::new(rect.right() - 6.0, rect.top() + 21.0),
                                        );
                                        p.rect(
                                            badge_rect,
                                            CornerRadius::same(2),
                                            self.palette.inset_well,
                                            Stroke::new(1.0_f32, self.palette.border_hairline),
                                            StrokeKind::Inside,
                                        );
                                        p.text(
                                            badge_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            badge_text,
                                            badge_font,
                                            if best.is_mcr510_compatible() {
                                                self.palette.accent_brass
                                            } else {
                                                self.palette.accent_amber
                                            },
                                        );

                                        let name_font = FontId::proportional(12.0);
                                        let max_name_w = (badge_rect.left() - text_left - 8.0).max(40.0);
                                        let fitted_name =
                                            fit_text_to_width(&p, &group.name, &name_font, max_name_w);
                                        p.text(
                                            egui::Pos2::new(text_left, rect.top() + 13.0),
                                            egui::Align2::LEFT_CENTER,
                                            fitted_name,
                                            name_font,
                                            self.palette.text_primary,
                                        );

                                        // Bottom line: Country · Tags · Votes
                                        let mut sub_parts: Vec<String> = Vec::new();
                                        if !group.country.is_empty() {
                                            sub_parts.push(group.country.clone());
                                        } else if !group.countrycode.is_empty() {
                                            sub_parts.push(group.countrycode.clone());
                                        }
                                        if !group.tags.is_empty() {
                                            sub_parts.push(group.tags.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
                                        }
                                        if group.total_votes > 0 {
                                            sub_parts.push(format!("{} votes", group.total_votes));
                                        }
                                        let sub_text = if sub_parts.is_empty() {
                                            best.url.clone()
                                        } else {
                                            sub_parts.join(" · ")
                                        };
                                        let sub_font = FontId::proportional(10.0);
                                        let fitted_sub = fit_text_to_width(
                                            &p,
                                            &sub_text,
                                            &sub_font,
                                            rect.width() - 16.0,
                                        );
                                        p.text(
                                            egui::Pos2::new(rect.left() + 8.0, rect.top() + 31.0),
                                            egui::Align2::LEFT_CENTER,
                                            fitted_sub,
                                            sub_font,
                                            self.palette.text_muted,
                                        );

                                        if resp.clicked() {
                                            self.radio_selected_id = Some(group.id.clone());
                                            // Always reset to index 0 (best available quality) when picking a station.
                                            self.radio_selected_variant = 0;
                                        }
                                        if resp.double_clicked() && (self.connected || self.demo_mode) {
                                            self.radio_selected_id = Some(group.id.clone());
                                            self.radio_selected_variant = 0;
                                            clicked_play = Some((group.clone(), 0));
                                        }
                                        ui.add_space(3.0);
                                    }
                                });
                        });
                    },
                );

                ui.add_space(8.0);

                // Right Pane: Station Description, Quality Selector (Best Default), Start Stream Button
                ui.allocate_ui_with_layout(
                    Vec2::new(right_w, body_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        self.palette.panel_frame().show(ui, |ui| {
                            ui.set_min_height((body_h - 16.0).max(160.0));
                            let selected_group = self
                                .radio_selected_id
                                .as_deref()
                                .and_then(|id| active_list.iter().find(|g| g.id == id))
                                .cloned();

                            let Some(group) = selected_group else {
                                section_heading(ui, &self.palette, "STATION DETAILS");
                                ui.add_space(16.0);
                                ui.label(
                                    RichText::new("Select a radio station from the list on the left to view its description, pick stream quality, and start streaming on your M-CR510.")
                                        .size(11.5)
                                        .color(self.palette.text_secondary),
                                );
                                return;
                            };

                            let var_idx = self
                                .radio_selected_variant
                                .min(group.variants.len().saturating_sub(1));
                            let active_var = group.variants[var_idx].clone();
                            let is_saved = self.is_url_bookmarked(&active_var.url);
                            let panel_inner_w = (right_w - 18.0).max(240.0);

                            egui::ScrollArea::vertical()
                                .id_salt("radio_station_detail")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_min_width(panel_inner_w);
                                    ui.set_max_width(panel_inner_w);
                                    ui.horizontal(|ui| {
                                        let title_w = (panel_inner_w - 92.0).max(120.0);
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(title_w, 0.0),
                                            Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&group.name)
                                                            .size(15.5)
                                                            .strong()
                                                            .color(self.palette.text_primary),
                                                    )
                                                    .wrap(),
                                                );
                                            },
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            let star_lbl = if is_saved { "★ Saved" } else { "☆ Save" };
                                            if hw_button(
                                                ui,
                                                &self.palette,
                                                star_lbl,
                                                80.0,
                                                24.0,
                                                is_saved,
                                                true,
                                            )
                                            .on_hover_text("Bookmark this station locally for quick access")
                                            .clicked()
                                            {
                                                clicked_bookmark = Some((group.clone(), active_var.clone()));
                                            }
                                        });
                                    });

                                    ui.add_space(6.0);
                                    let desc_inner_w = (panel_inner_w - 16.0).max(200.0);
                                    let val_w = (desc_inner_w - 78.0).max(110.0);
                                    self.palette.well_frame().show(ui, |ui| {
                                        ui.set_min_width(desc_inner_w);
                                        ui.set_max_width(desc_inner_w);
                                        section_heading(ui, &self.palette, "STATION DESCRIPTION");
                                        ui.add_space(3.0);

                                        let mut has_meta = false;
                                        egui::Grid::new("radio_detail_meta")
                                            .num_columns(2)
                                            .spacing([10.0, 3.0])
                                            .show(ui, |ui| {
                                                let location = match (group.country.is_empty(), group.state.is_empty()) {
                                                    (false, false) => format!("{} ({})", group.country, group.state),
                                                    (false, true) => group.country.clone(),
                                                    (true, false) => group.state.clone(),
                                                    (true, true) => group.countrycode.clone(),
                                                };
                                                if !location.is_empty() {
                                                    has_meta = true;
                                                    ui.label(RichText::new("Location:").size(10.5).color(self.palette.text_muted));
                                                    ui.allocate_ui_with_layout(Vec2::new(val_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                                        ui.add(egui::Label::new(RichText::new(location).size(10.5)).wrap());
                                                    });
                                                    ui.end_row();
                                                }
                                                if !group.language.is_empty() {
                                                    has_meta = true;
                                                    ui.label(RichText::new("Language:").size(10.5).color(self.palette.text_muted));
                                                    ui.allocate_ui_with_layout(Vec2::new(val_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                                        ui.add(egui::Label::new(RichText::new(&group.language).size(10.5)).wrap());
                                                    });
                                                    ui.end_row();
                                                }
                                                if !group.tags.is_empty() {
                                                    has_meta = true;
                                                    ui.label(RichText::new("Genres:").size(10.5).color(self.palette.text_muted));
                                                    ui.allocate_ui_with_layout(Vec2::new(val_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(group.joined_tags())
                                                                    .size(10.5)
                                                                    .color(self.palette.text_secondary),
                                                            )
                                                            .wrap(),
                                                        );
                                                    });
                                                    ui.end_row();
                                                }
                                                if group.total_clicks > 0 || group.total_votes > 0 {
                                                    has_meta = true;
                                                    ui.label(RichText::new("Directory:").size(10.5).color(self.palette.text_muted));
                                                    ui.allocate_ui_with_layout(Vec2::new(val_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(format!(
                                                                    "{} plays · {} votes",
                                                                    group.total_clicks, group.total_votes
                                                                ))
                                                                .size(10.5)
                                                                .color(self.palette.text_secondary),
                                                            )
                                                            .wrap(),
                                                        );
                                                    });
                                                    ui.end_row();
                                                }
                                                if !group.homepage.is_empty() {
                                                    has_meta = true;
                                                    ui.label(RichText::new("Website:").size(10.5).color(self.palette.text_muted));
                                                    let max_url_chars = ((val_w / 6.0) as usize).clamp(20, 56);
                                                    let short_url = shorten_url_for_display(&group.homepage, max_url_chars);
                                                    ui.allocate_ui_with_layout(Vec2::new(val_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                                        if crate::win_chrome::is_safe_web_url(&group.homepage) {
                                                            if ui
                                                                .link(
                                                                    RichText::new(format!("{short_url} ↗"))
                                                                        .size(10.5)
                                                                        .color(self.palette.accent_brass),
                                                                )
                                                                .on_hover_text(&group.homepage)
                                                                .clicked()
                                                            {
                                                                crate::win_chrome::open_web_url(&group.homepage);
                                                            }
                                                        } else {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(short_url)
                                                                        .size(10.5)
                                                                        .color(self.palette.text_muted),
                                                                )
                                                                .truncate(),
                                                            )
                                                            .on_hover_text(&group.homepage);
                                                        }
                                                    });
                                                    ui.end_row();
                                                }
                                            });
                                        if !has_meta {
                                            ui.label(
                                                RichText::new("No additional directory metadata provided for this stream.")
                                                    .size(10.5)
                                                    .color(self.palette.text_muted),
                                            );
                                        }
                                    });

                                    ui.add_space(8.0);
                                    section_heading(
                                        ui,
                                        &self.palette,
                                        "STREAM QUALITY (BEST SELECTED BY DEFAULT)",
                                    );
                                    ui.add_space(4.0);

                                    for (idx, variant) in group.variants.iter().enumerate() {
                                        let is_var_selected = idx == var_idx;
                                        let is_best = idx == 0 && variant.is_mcr510_compatible();
                                        let row_lbl = if is_best {
                                            format!("● {}   [BEST]", variant.quality_label())
                                        } else {
                                            variant.quality_label()
                                        };
                                        let compat_suffix = if !variant.is_supported_scheme() {
                                            "Unsupported URL"
                                        } else if variant.is_hls {
                                            "HLS (unsupported)"
                                        } else if !crate::radio_browser::is_compatible_codec(&variant.codec) {
                                            if variant.codec.trim().to_ascii_uppercase().starts_with("AAC") {
                                                "AAC (unsupported)"
                                            } else {
                                                "Codec unsupported"
                                            }
                                        } else if variant.is_http {
                                            "HTTP Direct"
                                        } else {
                                            "HTTPS (Auto HTTP / Relay)"
                                        };

                                        let full_caption = format!("{row_lbl}  ·  {compat_suffix}");
                                        let resp = hw_button_mono(
                                            ui,
                                            &self.palette,
                                            &full_caption,
                                            0.0,
                                            26.0,
                                            is_var_selected,
                                            true,
                                        )
                                        .on_hover_text(&variant.url);
                                        if resp.clicked() {
                                            self.radio_selected_variant = idx;
                                        }
                                        ui.add_space(3.0);
                                    }

                                    ui.add_space(2.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("Stream URL: {}", active_var.url))
                                                .monospace()
                                                .size(9.5)
                                                .color(self.palette.text_muted),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&active_var.url);

                                    ui.add_space(8.0);
                                    let can_control = self.connected || self.demo_mode;
                                    let can_play = can_control && active_var.is_mcr510_compatible();
                                    ui.horizontal(|ui| {
                                        if hw_button(
                                            ui,
                                            &self.palette,
                                            "▶  Start Stream on M-CR510",
                                            205.0,
                                            32.0,
                                            true,
                                            can_play,
                                        )
                                        .clicked()
                                        {
                                            clicked_play = Some((group.clone(), var_idx));
                                        }

                                        if hw_button(
                                            ui,
                                            &self.palette,
                                            "■  Stop",
                                            78.0,
                                            32.0,
                                            false,
                                            can_control,
                                        )
                                        .clicked()
                                        {
                                            clicked_stop = true;
                                        }
                                    });

                                    ui.add_space(6.0);
                                    if !can_control {
                                        ui.label(
                                            RichText::new("Connect to your M-CR510 in the main window (or enable Demo Mode in Setup) to start streaming.")
                                                .size(10.5)
                                                .color(self.palette.accent_amber),
                                        );
                                    } else if !active_var.is_mcr510_compatible() {
                                        ui.label(
                                            RichText::new("This feed uses HLS or an unsupported codec (raw ADTS AAC / Ogg). Choose an MP3 or FLAC quality or station.")
                                                .size(10.5)
                                                .color(self.palette.led_red),
                                        );
                                    } else if !active_var.is_http && self.radio_status_msg.is_none() {
                                        ui.label(
                                            RichText::new("HTTPS feed: automatically plays direct HTTP if available, or relays via this PC while open.")
                                                .size(10.0)
                                                .color(self.palette.text_muted),
                                        );
                                    }

                                    if let Some((msg, is_err)) = &self.radio_status_msg {
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(msg).size(11.0).color(if *is_err {
                                                self.palette.led_red
                                            } else {
                                                self.palette.led_green
                                            }),
                                        );
                                    }
                                });
                        });
                    },
                );
            },
        );

        if let Some((group, v_idx)) = clicked_play {
            self.play_station_variant(&group, v_idx);
        }
        if let Some((group, variant)) = clicked_bookmark {
            self.toggle_web_bookmark(&group, &variant);
        }
        if clicked_stop {
            self.telnet.send(ClientAction::StopWebRadio);
        }

        // 3. Footer Bar (Free Source Attribution + Receiver Link Status)
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .link(
                    RichText::new("Free directory by Radio Browser (radio-browser.info) ↗")
                        .size(10.5)
                        .color(self.palette.accent_brass),
                )
                .on_hover_text(RADIO_BROWSER_URL)
                .clicked()
            {
                crate::win_chrome::open_https_url(RADIO_BROWSER_URL);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (status_txt, status_col) = if self.demo_mode {
                    ("Demo Mode (Simulated Playback)", self.palette.accent_amber)
                } else if self.connected {
                    ("Receiver Connected (UPnP Ready)", self.palette.led_green)
                } else {
                    ("Receiver Disconnected", self.palette.text_muted)
                };
                ui.label(RichText::new(status_txt).size(10.5).color(status_col));
            });
        });
    }
}

impl eframe::App for MarantzApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.applied_titlebar_theme != Some(self.config.theme) {
            crate::win_chrome::apply_window_theme(frame, &self.palette);
            self.applied_titlebar_theme = Some(self.config.theme);
        }

        let activity = ctx.input(|i| {
            let vp = i.viewport();
            if vp.minimized.unwrap_or(false) {
                WindowActivity::Minimized
            } else if vp.focused.unwrap_or(true) {
                WindowActivity::Focused
            } else {
                WindowActivity::Background
            }
        });
        if activity != self.last_window_activity {
            self.last_window_activity = activity;
            self.telnet.send(ClientAction::SetWindowActivity(activity));
        }

        self.poll_backend();
        self.handle_shortcuts(ctx);

        if self.show_radio_browser && !self.radio_loaded_once && !self.radio_loading {
            self.start_radio_search(ctx);
        }

        if let Some(path) = self.screenshot_path.clone() {
            let captured = ctx.input(|i| {
                i.events.iter().find_map(|ev| {
                    if let egui::Event::Screenshot { image, .. } = ev {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(img) = captured {
                let _ = save_color_image_bmp(&path, &img);
                self.screenshot_path = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            self.screenshot_frames += 1;
            if self.screenshot_frames == 6 && !self.screenshot_requested {
                self.screenshot_requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            ctx.request_repaint();
        }

        if self.radio_screenshot_embedded {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(self.palette.chassis_bg)
                        .inner_margin(Margin::same(10)),
                )
                .show(ctx, |ui| {
                    self.render_radio_browser_contents(ui);
                });
            return;
        }

        self.render_console_drawer(ctx);
        self.render_setup_window(ctx);
        self.render_discovery_window(ctx);
        self.render_radio_browser_window(ctx);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(self.palette.chassis_bg)
                    .inner_margin(Margin::same(8)),
            )
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(246.0, ui.available_height()),
                        Layout::top_down(Align::Min),
                        |ui| {
                            self.render_left_deck(ui);
                        },
                    );
                    ui.add_space(8.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), ui.available_height()),
                        Layout::top_down(Align::Min),
                        |ui| {
                            self.render_right_workspace(ui);
                        },
                    );
                });
            });
    }
}

/// Encodes an `egui::ColorImage` as a top-down 32-bit BGRA Windows BMP for `--screenshot` automation.
fn save_color_image_bmp(path: &str, image: &egui::ColorImage) -> std::io::Result<()> {
    use std::io::Write;
    let w = u32::try_from(image.width())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "image width overflow"))?;
    let h = u32::try_from(image.height())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "image height overflow"))?;
    let pixel_bytes = w
        .checked_mul(h)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "image byte size overflow"))?;
    let file_size = 54u32
        .checked_add(pixel_bytes)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bmp file size overflow"))?;

    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());

    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes()); // top-down
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&pixel_bytes.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    for px in &image.pixels {
        out.extend_from_slice(&[px.b(), px.g(), px.r(), px.a()]);
    }

    let mut f = std::fs::File::create(path)?;
    f.write_all(&out)
}

/// Shortens long display URLs smoothly to fit inside narrow description columns without wrapping offscreen.
fn shorten_url_for_display(url: &str, max_chars: usize) -> String {
    let trimmed = url.trim();
    if trimmed.chars().count() <= max_chars || max_chars < 8 {
        return trimmed.to_string();
    }
    let mut s: String = trimmed.chars().take(max_chars - 1).collect();
    s.push('…');
    s
}
