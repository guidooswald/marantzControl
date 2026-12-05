use std::collections::VecDeque;
use std::sync::mpsc::Receiver;

use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Key, Layout, Margin, RichText, Stroke, StrokeKind, Vec2};

use crate::config::{AppConfig, ThemeKind};
use crate::discovery::{DiscoveredDevice, scan_lan_async};
use crate::protocol::{
    DimmerMode, IlluminationColor, InputCodeMap, InputSource, NavCommand, PowerState,
    ReceiverState, SpeakerResponse, TimerSchedule, format_balance_command, format_bass_command,
    format_favorite_recall, format_favorite_store, format_sleep_command, format_treble_command,
};
use crate::telnet::{ClientAction, LogDirection, LogEntry, TelnetEvent, TelnetHandle};
use crate::theme::HardwarePalette;
use crate::widgets::{
    bipolar_fader, hardware_source_button, oled_display, rocker_switch, rotary_volume_knob,
    section_heading, status_led,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkspaceTab {
    SourcesBrowse,
    ToneAudio,
    Favorites,
    DisplayTimers,
    ConsoleSetup,
}

impl WorkspaceTab {
    fn all() -> &'static [WorkspaceTab] {
        &[
            WorkspaceTab::SourcesBrowse,
            WorkspaceTab::ToneAudio,
            WorkspaceTab::Favorites,
            WorkspaceTab::DisplayTimers,
            WorkspaceTab::ConsoleSetup,
        ]
    }

    fn title(self) -> &'static str {
        match self {
            WorkspaceTab::SourcesBrowse => "SOURCES & BROWSE",
            WorkspaceTab::ToneAudio => "TONE & AUDIO",
            WorkspaceTab::Favorites => "FAVORITES",
            WorkspaceTab::DisplayTimers => "DISPLAY & TIMERS",
            WorkspaceTab::ConsoleSetup => "CONSOLE & SETUP",
        }
    }
}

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

    // Discovery modal
    show_discovery: bool,
    scanning_lan: bool,
    discovery_rx: Option<Receiver<Vec<DiscoveredDevice>>>,
    discovered: Vec<DiscoveredDevice>,

    // Favorites view state
    fav_save_mode: bool,
    fav_show_all: bool,
    fav_editing_slot: Option<u8>,
    fav_label_draft: String,

    // Display & Timers view state
    custom_sleep_mins: u16,
    once_draft: TimerSchedule,
    every_draft: TimerSchedule,

    // Console & Setup
    logs: VecDeque<LogEntry>,
    raw_cmd_input: String,
    log_auto_scroll: bool,
    play_pause_toggle: bool,
}

impl MarantzApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config = AppConfig::load();
        let palette = HardwarePalette::from_kind(config.theme);
        palette.apply_to_ctx(&cc.egui_ctx);

        let telnet = TelnetHandle::spawn(cc.egui_ctx.clone(), config.input_overrides.clone());
        let host_input = config.host.clone();
        let port_input = config.port.to_string();

        let mut state = ReceiverState::default();
        state.input_map = config.input_overrides.clone();

        // Auto-connect on launch if a host was previously saved
        if !host_input.trim().is_empty() {
            telnet.send(ClientAction::Connect {
                host: host_input.clone(),
                port: config.port,
                auto_reconnect: config.auto_reconnect,
            });
        }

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
            active_tab: WorkspaceTab::SourcesBrowse,
            show_discovery: false,
            scanning_lan: false,
            discovery_rx: None,
            discovered: Vec::new(),
            fav_save_mode: false,
            fav_show_all: false,
            fav_editing_slot: None,
            fav_label_draft: String::new(),
            custom_sleep_mins: 30,
            once_draft: TimerSchedule::default(),
            every_draft: TimerSchedule::default(),
            logs: VecDeque::with_capacity(400),
            raw_cmd_input: String::new(),
            log_auto_scroll: true,
            play_pause_toggle: false,
        }
    }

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
            }
        }

        if let Some(rx) = &self.discovery_rx
            && let Ok(list) = rx.try_recv()
        {
            self.discovered = list;
            self.scanning_lan = false;
            self.discovery_rx = None;
        }
    }

    fn send_cmd(&self, cmd: impl Into<String>) {
        self.telnet.send(ClientAction::SendCommand(cmd.into()));
    }

    fn trigger_connect(&mut self) {
        let host = self.host_input.trim().to_string();
        if host.is_empty() {
            self.last_error = Some("Enter receiver IP address or hostname".to_string());
            return;
        }
        let port = self.port_input.trim().parse::<u16>().unwrap_or(23);
        self.config.host = host.clone();
        self.config.port = port;
        self.config.push_recent_host(&host);
        self.config.save();

        self.telnet.send(ClientAction::Connect {
            host,
            port,
            auto_reconnect: self.config.auto_reconnect,
        });
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if !self.connected || ctx.wants_keyboard_input() {
            return;
        }
        ctx.input(|i| {
            if i.key_pressed(Key::ArrowUp) || i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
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
    }

    fn render_header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("hardware_header")
            .frame(
                egui::Frame::new()
                    .fill(self.palette.deck_panel)
                    .stroke(Stroke::new(1.0_f32, self.palette.border_hairline))
                    .inner_margin(Margin::symmetric(14, 9)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Brand & Model badge
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new("MARANTZ  M-CR510")
                                .size(15.0)
                                .strong()
                                .color(self.palette.accent_brass),
                        );
                        ui.label(
                            RichText::new("MELODY STREAM · TELNET PORT 23")
                                .size(9.5)
                                .monospace()
                                .color(self.palette.text_muted),
                        );
                    });

                    ui.add_space(12.0);

                    // Connection bar inside inset capsule
                    self.palette.well_frame().inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (led_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                            let led_col = if self.connected {
                                if self.demo_mode {
                                    self.palette.accent_amber
                                } else {
                                    self.palette.led_green
                                }
                            } else {
                                self.palette.led_red
                            };
                            status_led(ui.painter(), led_rect.center(), 4.2, led_col, self.connected || self.last_error.is_some());

                            ui.add(
                                egui::TextEdit::singleline(&mut self.host_input)
                                    .desired_width(132.0)
                                    .hint_text("192.168.1.50")
                                    .font(FontId::monospace(12.0)),
                            );

                            if !self.config.recent_hosts.is_empty() {
                                egui::ComboBox::from_id_salt("recent_hosts_combo")
                                    .width(20.0)
                                    .selected_text("")
                                    .show_ui(ui, |ui| {
                                        for h in self.config.recent_hosts.clone() {
                                            if ui.selectable_label(self.host_input == h, &h).clicked() {
                                                self.host_input = h;
                                            }
                                        }
                                    });
                            }

                            ui.label(RichText::new(":").monospace().color(self.palette.text_muted));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.port_input)
                                    .desired_width(34.0)
                                    .font(FontId::monospace(12.0)),
                            );

                            if self.connected && !self.demo_mode {
                                if ui.button("Disconnect").clicked() {
                                    self.telnet.send(ClientAction::Disconnect);
                                }
                            } else if ui.button("Connect").clicked() {
                                self.trigger_connect();
                            }

                            if ui.button("Scan LAN").clicked() {
                                self.show_discovery = true;
                                self.scanning_lan = true;
                                self.discovered.clear();
                                self.discovery_rx = Some(scan_lan_async(ctx.clone()));
                            }

                            let demo_btn = egui::Button::new(
                                RichText::new(if self.demo_mode { "Exit Demo" } else { "Demo" })
                                    .color(if self.demo_mode {
                                        self.palette.accent_amber
                                    } else {
                                        self.palette.text_secondary
                                    }),
                            );
                            if ui.add(demo_btn).clicked() {
                                if self.demo_mode {
                                    self.telnet.send(ClientAction::Disconnect);
                                } else {
                                    self.telnet.send(ClientAction::StartDemo);
                                }
                            }
                        });
                    });

                    // Right-aligned utilities & Power switch
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let is_on = self.state.power == PowerState::On;
                        let pwr_label = match self.state.power {
                            PowerState::On => "POWER ON",
                            PowerState::Standby => "STANDBY",
                            PowerState::Unknown => "POWER",
                        };
                        let led_col = if is_on {
                            self.palette.led_green
                        } else {
                            self.palette.led_amber
                        };
                        if rocker_switch(
                            ui,
                            &self.palette,
                            pwr_label,
                            is_on,
                            led_col,
                            self.connected,
                        ) {
                            if is_on {
                                self.send_cmd("PWSTANDBY");
                            } else {
                                self.send_cmd("PWON");
                            }
                        }

                        let theme_txt = match self.config.theme {
                            ThemeKind::Graphite => "Finish: Graphite",
                            ThemeKind::Silver => "Finish: Silver",
                        };
                        if ui.button(theme_txt).clicked() {
                            self.config.theme = match self.config.theme {
                                ThemeKind::Graphite => ThemeKind::Silver,
                                ThemeKind::Silver => ThemeKind::Graphite,
                            };
                            self.palette = HardwarePalette::from_kind(self.config.theme);
                            self.palette.apply_to_ctx(ctx);
                            self.config.save();
                        }

                        if ui
                            .add_enabled(self.connected, egui::Button::new("Sync"))
                            .on_hover_text("Query all receiver parameters")
                            .clicked()
                        {
                            self.telnet.send(ClientAction::QueryAll);
                        }
                    });
                });

                if let Some(err) = &self.last_error {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("LINK NOTICE: {err}"))
                            .size(11.0)
                            .monospace()
                            .color(self.palette.led_red),
                    );
                }
            });
    }

    fn render_left_deck(&mut self, ui: &mut egui::Ui) {
        self.palette.panel_frame().show(ui, |ui| {
            ui.set_min_width(284.0);

            section_heading(ui, &self.palette, "OLED DISPLAY");
            ui.add_space(4.0);
            oled_display(ui, &self.palette, &self.state, self.connected, self.demo_mode);

            ui.add_space(12.0);
            section_heading(ui, &self.palette, "MASTER VOLUME");
            ui.add_space(6.0);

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

            ui.add_space(6.0);
            ui.columns(3, |cols| {
                if cols[0]
                    .add_enabled(
                        self.connected,
                        egui::Button::new(RichText::new("VOL −").monospace())
                            .min_size(Vec2::new(cols[0].available_width(), 34.0)),
                    )
                    .clicked()
                {
                    self.send_cmd("MVDOWN");
                }
                if rocker_switch(
                    &mut cols[1],
                    &self.palette,
                    "MUTE",
                    self.state.muted,
                    self.palette.led_red,
                    self.connected,
                ) {
                    if self.state.muted {
                        self.send_cmd("MUOFF");
                    } else {
                        self.send_cmd("MUON");
                    }
                }
                if cols[2]
                    .add_enabled(
                        self.connected,
                        egui::Button::new(RichText::new("VOL +").monospace())
                            .min_size(Vec2::new(cols[2].available_width(), 34.0)),
                    )
                    .clicked()
                {
                    self.send_cmd("MVUP");
                }
            });

            ui.add_space(12.0);
            section_heading(ui, &self.palette, "TRANSPORT");
            ui.add_space(6.0);

            ui.columns(5, |cols| {
                let btns = [
                    ("|<<", NavCommand::Prev, "Previous Track"),
                    (">", NavCommand::Play, "Play"),
                    ("||", NavCommand::Pause, "Pause"),
                    ("[]", NavCommand::Stop, "Stop"),
                    (">>|", NavCommand::Next, "Next Track"),
                ];
                for (i, (glyph, nav, tip)) in btns.iter().enumerate() {
                    if cols[i]
                        .add_enabled(
                            self.connected,
                            egui::Button::new(RichText::new(*glyph).monospace().size(13.0))
                                .min_size(Vec2::new(cols[i].available_width(), 32.0)),
                        )
                        .on_hover_text(*tip)
                        .clicked()
                    {
                        self.send_cmd(nav.command());
                    }
                }
            });

            ui.add_space(6.0);
            ui.columns(2, |cols| {
                if cols[0]
                    .add_enabled(
                        self.connected,
                        egui::Button::new(
                            RichText::new(self.state.repeat.label())
                                .monospace()
                                .size(11.0),
                        )
                        .min_size(Vec2::new(cols[0].available_width(), 28.0)),
                    )
                    .clicked()
                {
                    let next = self.state.repeat.next();
                    self.state.repeat = next;
                    self.send_cmd(next.command());
                }
                if cols[1]
                    .add_enabled(
                        self.connected,
                        egui::Button::new(
                            RichText::new(self.state.shuffle.label())
                                .monospace()
                                .size(11.0),
                        )
                        .min_size(Vec2::new(cols[1].available_width(), 28.0)),
                    )
                    .clicked()
                {
                    let next = self.state.shuffle.toggle();
                    self.state.shuffle = next;
                    self.send_cmd(next.command());
                }
            });

            ui.add_space(10.0);
            section_heading(ui, &self.palette, "QUICK STATUS");
            ui.add_space(4.0);
            self.palette.well_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    let dim_txt = self
                        .state
                        .dimmer
                        .map(|d| d.label())
                        .unwrap_or("—");
                    if ui
                        .add_enabled(
                            self.connected,
                            egui::Button::new(RichText::new(format!("Dim: {dim_txt}")).size(11.0).monospace()),
                        )
                        .clicked()
                    {
                        self.send_cmd("DIM SEL");
                    }

                    if ui
                        .add_enabled(
                            self.connected,
                            egui::Button::new(RichText::new("Clock").size(11.0).monospace()),
                        )
                        .clicked()
                    {
                        self.send_cmd("CLK?");
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let slp = match self.state.sleep_minutes {
                            Some(m) => format!("Sleep {m}m"),
                            None => "Sleep Off".to_string(),
                        };
                        ui.label(
                            RichText::new(slp)
                                .size(11.0)
                                .monospace()
                                .color(self.palette.text_secondary),
                        );
                    });
                });
            });
        });
    }

    fn render_right_workspace(&mut self, ui: &mut egui::Ui) {
        self.palette.panel_frame().show(ui, |ui| {
            // Hairline-underlined tab strip
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for &tab in WorkspaceTab::all() {
                    let active = self.active_tab == tab;
                    let text = RichText::new(tab.title())
                        .size(11.5)
                        .strong()
                        .color(if active {
                            self.palette.accent_brass
                        } else {
                            self.palette.text_secondary
                        });
                    let btn = egui::Button::new(text)
                        .fill(if active {
                            self.palette.control_face
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if active {
                                self.palette.accent_brass
                            } else {
                                self.palette.border_subtle
                            },
                        ));
                    if ui.add(btn).clicked() {
                        self.active_tab = tab;
                    }
                }
            });

            ui.add_space(6.0);
            let sep_rect = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [
                    egui::Pos2::new(sep_rect.left(), sep_rect.top()),
                    egui::Pos2::new(sep_rect.right(), sep_rect.top()),
                ],
                Stroke::new(1.0_f32, self.palette.border_hairline),
            );
            ui.add_space(10.0);

            egui::ScrollArea::vertical().show(ui, |ui| match self.active_tab {
                WorkspaceTab::SourcesBrowse => self.tab_sources_and_browse(ui),
                WorkspaceTab::ToneAudio => self.tab_tone_and_audio(ui),
                WorkspaceTab::Favorites => self.tab_favorites(ui),
                WorkspaceTab::DisplayTimers => self.tab_display_and_timers(ui),
                WorkspaceTab::ConsoleSetup => self.tab_console_and_setup(ui),
            });
        });
    }

    fn tab_sources_and_browse(&mut self, ui: &mut egui::Ui) {
        section_heading(ui, &self.palette, "INPUT SOURCE MATRIX");
        ui.add_space(6.0);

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
                        self.send_cmd("NSE");
                    }
                }
            });
            ui.add_space(4.0);
        }

        ui.add_space(10.0);
        section_heading(ui, &self.palette, "NETWORK / USB / RADIO BROWSER (NSE0–NSE8)");
        ui.add_space(6.0);

        ui.columns(2, |cols| {
            // Left: 9-line OSD list inside recessed OLED well
            cols[0].set_min_width(340.0);
            egui::Frame::new()
                .fill(self.palette.oled_bg)
                .stroke(Stroke::new(1.0_f32, self.palette.oled_border))
                .corner_radius(CornerRadius::same(3))
                .inner_margin(Margin::same(8))
                .show(&mut cols[0], |ui| {
                    let header = if self.state.nse_lines[0].text.is_empty() {
                        "No OSD lines loaded (press Refresh OSD)".to_string()
                    } else {
                        self.state.nse_lines[0].text.clone()
                    };
                    ui.label(
                        RichText::new(header)
                            .monospace()
                            .size(12.0)
                            .color(self.palette.accent_brass),
                    );
                    ui.add_space(4.0);

                    let cursor_idx = self
                        .state
                        .nse_lines
                        .iter()
                        .enumerate()
                        .skip(1)
                        .find(|(_, l)| l.is_cursor)
                        .map(|(i, _)| i);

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
                            Vec2::new(ui.available_width(), 24.0),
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
                        p.text(
                            egui::Pos2::new(row_rect.left() + 8.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            display_text,
                            FontId::monospace(12.0),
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

            // Right: D-Pad + Page navigation
            self.palette.well_frame().show(&mut cols[1], |ui| {
                ui.label(
                    RichText::new("CURSOR & MENU NAVIGATION")
                        .size(10.5)
                        .color(self.palette.text_secondary)
                        .strong(),
                );
                ui.add_space(6.0);

                ui.columns(3, |d| {
                    d[0].label("");
                    if d[1]
                        .add_enabled(
                            self.connected,
                            egui::Button::new("UP").min_size(Vec2::new(d[1].available_width(), 34.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Up.command());
                    }
                    d[2].label("");
                });
                ui.add_space(4.0);
                ui.columns(3, |d| {
                    if d[0]
                        .add_enabled(
                            self.connected,
                            egui::Button::new("BACK").min_size(Vec2::new(d[0].available_width(), 36.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Left.command());
                    }
                    if d[1]
                        .add_enabled(
                            self.connected,
                            egui::Button::new(
                                RichText::new("ENTER")
                                    .strong()
                                    .color(self.palette.accent_brass),
                            )
                            .min_size(Vec2::new(d[1].available_width(), 36.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Enter.command());
                    }
                    if d[2]
                        .add_enabled(
                            self.connected,
                            egui::Button::new("RIGHT").min_size(Vec2::new(d[2].available_width(), 36.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Right.command());
                    }
                });
                ui.add_space(4.0);
                ui.columns(3, |d| {
                    d[0].label("");
                    if d[1]
                        .add_enabled(
                            self.connected,
                            egui::Button::new("DOWN").min_size(Vec2::new(d[1].available_width(), 34.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Down.command());
                    }
                    d[2].label("");
                });

                ui.add_space(10.0);
                ui.columns(3, |p| {
                    if p[0]
                        .add_enabled(
                            self.connected,
                            egui::Button::new("PG UP").min_size(Vec2::new(p[0].available_width(), 30.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::PageUp.command());
                    }
                    if p[1]
                        .add_enabled(
                            self.connected,
                            egui::Button::new("PG DN").min_size(Vec2::new(p[1].available_width(), 30.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::PageDown.command());
                    }
                    if p[2]
                        .add_enabled(
                            self.connected,
                            egui::Button::new("REFRESH").min_size(Vec2::new(p[2].available_width(), 30.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::RefreshOsd.command());
                    }
                });

                ui.add_space(6.0);
                ui.columns(2, |s| {
                    if s[0]
                        .add_enabled(
                            self.connected,
                            egui::Button::new("<< REW").min_size(Vec2::new(s[0].available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::Rewind.command());
                    }
                    if s[1]
                        .add_enabled(
                            self.connected,
                            egui::Button::new("FWD >>").min_size(Vec2::new(s[1].available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        self.send_cmd(NavCommand::FastForward.command());
                    }
                });
            });
        });
    }

    fn tab_tone_and_audio(&mut self, ui: &mut egui::Ui) {
        section_heading(ui, &self.palette, "SIGNAL PATH & BASS ENHANCEMENT");
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            if rocker_switch(
                ui,
                &self.palette,
                "SOURCE DIRECT",
                self.state.source_direct,
                self.palette.accent_amber,
                self.connected,
            ) {
                let next = !self.state.source_direct;
                self.state.source_direct = next;
                self.send_cmd(if next { "PSSDI ON" } else { "PSSDI OFF" });
            }

            ui.add_space(8.0);
            let dbb_enabled = self.connected && !self.state.source_direct;
            if rocker_switch(
                ui,
                &self.palette,
                "DYNAMIC BASS BOOST (DBB)",
                self.state.dbb,
                self.palette.accent_brass,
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
                RichText::new("Source Direct active: Bass, Treble, and DBB circuits are bypassed for pure signal output.")
                    .size(11.0)
                    .color(self.palette.accent_amber),
            );
        }

        ui.add_space(14.0);
        section_heading(ui, &self.palette, "TONE & BALANCE CONTOUR");
        ui.add_space(6.0);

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

            ui.add_space(6.0);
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

            ui.add_space(6.0);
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

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Double-click any fader to zero. Scroll wheel steps by 1.")
                        .size(10.5)
                        .color(self.palette.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(self.connected, egui::Button::new("Reset All Flat"))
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

        ui.add_space(14.0);
        section_heading(ui, &self.palette, "SPEAKER RESPONSE OPTIMIZATION");
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            for mode in SpeakerResponse::all() {
                let active = self.state.speaker_response == *mode;
                let btn = egui::Button::new(
                    RichText::new(mode.label())
                        .monospace()
                        .color(if active {
                            self.palette.accent_brass
                        } else {
                            self.palette.text_primary
                        }),
                )
                .min_size(Vec2::new(62.0, 32.0))
                .stroke(Stroke::new(
                    1.0_f32,
                    if active {
                        self.palette.accent_brass
                    } else {
                        self.palette.border_hairline
                    },
                ));
                if ui.add_enabled(self.connected, btn).clicked() {
                    self.state.speaker_response = *mode;
                    self.send_cmd(mode.command());
                }
            }
        });
    }

    fn tab_favorites(&mut self, ui: &mut egui::Ui) {
        section_heading(ui, &self.palette, "FAVORITE PRESETS (01–50)");
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.connected, egui::Button::new("Open Favorites List"))
                .clicked()
            {
                let cmd = InputSource::Favorites.to_wire_command(&self.config.input_overrides);
                self.send_cmd(cmd);
                self.send_cmd("NSE");
            }
            if ui
                .add_enabled(self.connected, egui::Button::new("Add Current to Favorites"))
                .clicked()
            {
                self.send_cmd("FV MEM");
            }

            ui.separator();

            if rocker_switch(
                ui,
                &self.palette,
                if self.fav_save_mode {
                    "MODE: STORE SLOT"
                } else {
                    "MODE: RECALL SLOT"
                },
                self.fav_save_mode,
                self.palette.accent_amber,
                true,
            ) {
                self.fav_save_mode = !self.fav_save_mode;
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let toggle_txt = if self.fav_show_all {
                    "Show Bank 01–12"
                } else {
                    "Show All 01–50"
                };
                if ui.button(toggle_txt).clicked() {
                    self.fav_show_all = !self.fav_show_all;
                }
            });
        });

        ui.add_space(8.0);
        if let Some(slot) = self.fav_editing_slot {
            self.palette.well_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Label for Preset {slot:02}:"))
                            .monospace()
                            .size(12.0),
                    );
                    ui.text_edit_singleline(&mut self.fav_label_draft);
                    if ui.button("Save Label").clicked() {
                        let clean = self.fav_label_draft.trim().to_string();
                        if clean.is_empty() {
                            self.config.favorite_labels.remove(&slot);
                        } else {
                            self.config.favorite_labels.insert(slot, clean);
                        }
                        self.config.save();
                        self.fav_editing_slot = None;
                    }
                    if ui.button("Cancel").clicked() {
                        self.fav_editing_slot = None;
                    }
                });
            });
            ui.add_space(6.0);
        }

        let max_slot: u8 = if self.fav_show_all { 50 } else { 12 };
        let slots: Vec<u8> = (1..=max_slot).collect();
        for chunk in slots.chunks(4) {
            ui.columns(4, |cols| {
                for (i, &slot) in chunk.iter().enumerate() {
                    let custom = self
                        .config
                        .favorite_labels
                        .get(&slot)
                        .cloned()
                        .unwrap_or_else(|| format!("Preset {slot:02}"));
                    let caption = format!("{slot:02} · {custom}");
                    let btn = egui::Button::new(
                        RichText::new(caption)
                            .monospace()
                            .size(11.5)
                            .color(if self.fav_save_mode {
                                self.palette.accent_amber
                            } else {
                                self.palette.text_primary
                            }),
                    )
                    .min_size(Vec2::new(cols[i].available_width(), 34.0));
                    let resp = cols[i]
                        .add_enabled(self.connected, btn)
                        .on_hover_text("Left-click: Recall/Store · Right-click: Rename");

                    if resp.clicked() {
                        if self.fav_save_mode {
                            self.send_cmd(format_favorite_store(slot));
                            self.fav_save_mode = false;
                        } else {
                            self.send_cmd(format_favorite_recall(slot));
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
            ui.add_space(4.0);
        }
    }

    fn tab_display_and_timers(&mut self, ui: &mut egui::Ui) {
        section_heading(ui, &self.palette, "FRONT OLED DIMMER & PANEL ILLUMINATION");
        ui.add_space(6.0);

        self.palette.well_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("OLED Dimmer:")
                        .size(12.0)
                        .color(self.palette.text_secondary),
                );
                for &mode in DimmerMode::all() {
                    let active = self.state.dimmer == Some(mode);
                    let btn = egui::Button::new(
                        RichText::new(mode.label()).color(if active {
                            self.palette.accent_brass
                        } else {
                            self.palette.text_primary
                        }),
                    )
                    .stroke(Stroke::new(
                        1.0_f32,
                        if active {
                            self.palette.accent_brass
                        } else {
                            self.palette.border_hairline
                        },
                    ));
                    if ui.add_enabled(self.connected, btn).clicked() {
                        self.state.dimmer = Some(mode);
                        self.send_cmd(mode.command());
                    }
                }
                if ui.add_enabled(self.connected, egui::Button::new("Cycle")).clicked() {
                    self.send_cmd("DIM SEL");
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Accent Illumination:")
                        .size(12.0)
                        .color(self.palette.text_secondary),
                );
                for &col in IlluminationColor::all() {
                    let active = self.state.illumination == Some(col);
                    let swatch = match col {
                        IlluminationColor::White => Color32::from_rgb(0xE8, 0xEC, 0xF0),
                        IlluminationColor::Blue => Color32::from_rgb(0x4E, 0x89, 0xC8),
                        IlluminationColor::Green => Color32::from_rgb(0x5A, 0xA8, 0x6E),
                        IlluminationColor::Orange => Color32::from_rgb(0xE0, 0x8A, 0x2E),
                        IlluminationColor::Off => self.palette.text_muted,
                    };
                    let btn = egui::Button::new(
                        RichText::new(col.label()).color(if active {
                            swatch
                        } else {
                            self.palette.text_primary
                        }),
                    )
                    .stroke(Stroke::new(
                        1.0_f32,
                        if active {
                            swatch
                        } else {
                            self.palette.border_hairline
                        },
                    ));
                    if ui.add_enabled(self.connected, btn).clicked() {
                        self.state.illumination = Some(col);
                        self.send_cmd(col.command());
                    }
                }
            });
        });

        ui.add_space(12.0);
        section_heading(ui, &self.palette, "SLEEP TIMER");
        ui.add_space(6.0);

        self.palette.well_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.connected,
                        egui::Button::new("Off").stroke(Stroke::new(
                            1.0_f32,
                            if self.state.sleep_minutes.is_none() {
                                self.palette.accent_brass
                            } else {
                                self.palette.border_hairline
                            },
                        )),
                    )
                    .clicked()
                {
                    self.state.sleep_minutes = None;
                    self.send_cmd(format_sleep_command(None));
                }

                for mins in [10u16, 20, 30, 45, 60, 90] {
                    let active = self.state.sleep_minutes == Some(mins);
                    if ui
                        .add_enabled(
                            self.connected,
                            egui::Button::new(RichText::new(format!("{mins}m")).monospace())
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if active {
                                        self.palette.accent_brass
                                    } else {
                                        self.palette.border_hairline
                                    },
                                )),
                        )
                        .clicked()
                    {
                        self.state.sleep_minutes = Some(mins);
                        self.send_cmd(format_sleep_command(Some(mins)));
                    }
                }

                ui.separator();
                ui.add(egui::DragValue::new(&mut self.custom_sleep_mins).range(1..=120).suffix(" min"));
                if ui
                    .add_enabled(self.connected, egui::Button::new("Set Custom"))
                    .clicked()
                {
                    self.state.sleep_minutes = Some(self.custom_sleep_mins);
                    self.send_cmd(format_sleep_command(Some(self.custom_sleep_mins)));
                }
            });
        });

        ui.add_space(12.0);
        section_heading(ui, &self.palette, "ALARM & SCHEDULE TIMERS");
        ui.add_space(6.0);

        ui.columns(2, |cols| {
            self.render_timer_card(&mut cols[0], true);
            self.render_timer_card(&mut cols[1], false);
        });
    }

    fn render_timer_card(&mut self, ui: &mut egui::Ui, is_once: bool) {
        let title = if is_once { "ONCE TIMER" } else { "EVERYDAY TIMER" };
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
                        .size(11.5)
                        .strong()
                        .color(self.palette.accent_brass),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if rocker_switch(
                        ui,
                        &self.palette,
                        if draft.enabled { "ENABLED" } else { "DISABLED" },
                        draft.enabled,
                        self.palette.led_green,
                        self.connected,
                    ) {
                        draft.enabled = !draft.enabled;
                        pending_cmd = Some(if draft.enabled { on_cmd } else { off_cmd }.to_string());
                    }
                });
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Start:").size(11.5));
                ui.add(egui::DragValue::new(&mut draft.start_hour).range(0..=23).prefix("H "));
                ui.add(egui::DragValue::new(&mut draft.start_min).range(0..=59).prefix("M "));
                ui.add_space(8.0);
                ui.label(RichText::new("Stop:").size(11.5));
                ui.add(egui::DragValue::new(&mut draft.stop_hour).range(0..=23).prefix("H "));
                ui.add(egui::DragValue::new(&mut draft.stop_min).range(0..=59).prefix("M "));
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Source:").size(11.5));
                let current_label = TimerSchedule::timer_sources()
                    .iter()
                    .find(|(c, _, _)| *c == draft.source_code)
                    .map(|(_, l, _)| *l)
                    .unwrap_or("Favorites");
                egui::ComboBox::from_id_salt(id_salt)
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
                    ui.label(RichText::new("Preset:").size(11.5));
                    ui.add(egui::DragValue::new(&mut draft.preset).range(1..=50));
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let preview = draft.format_command(prefix);
                ui.label(
                    RichText::new(&preview)
                        .monospace()
                        .size(10.5)
                        .color(self.palette.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(self.connected, egui::Button::new("Apply Schedule"))
                        .clicked()
                    {
                        pending_cmd = Some(preview);
                    }
                });
            });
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

    fn tab_console_and_setup(&mut self, ui: &mut egui::Ui) {
        section_heading(ui, &self.palette, "LIVE TELNET MONITOR (CR-DELIMITED)");
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            let enter_hit = ui
                .add(
                    egui::TextEdit::singleline(&mut self.raw_cmd_input)
                        .desired_width(260.0)
                        .hint_text("Raw command (e.g. PW?, SIIRADIO, MV25)")
                        .font(FontId::monospace(12.0)),
                )
                .lost_focus()
                && ui.input(|i| i.key_pressed(Key::Enter));

            if (ui
                .add_enabled(self.connected, egui::Button::new("Send"))
                .clicked()
                || enter_hit)
                && !self.raw_cmd_input.trim().is_empty()
            {
                let cmd = self.raw_cmd_input.trim().to_string();
                self.send_cmd(cmd);
                self.raw_cmd_input.clear();
            }

            if ui.button("Clear Log").clicked() {
                self.logs.clear();
            }
            ui.checkbox(&mut self.log_auto_scroll, "Auto-scroll");
        });

        ui.add_space(6.0);
        egui::Frame::new()
            .fill(self.palette.oled_bg)
            .stroke(Stroke::new(1.0_f32, self.palette.oled_border))
            .corner_radius(CornerRadius::same(3))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("telnet_log_scroll")
                    .max_height(190.0)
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
                                RichText::new(format!("[{}] {}  {}", entry.timestamp, arrow, entry.text))
                                    .monospace()
                                    .size(11.5)
                                    .color(col),
                            );
                        }
                    });
            });

        ui.add_space(12.0);
        section_heading(ui, &self.palette, "CONNECTION & SAFETY PREFERENCES");
        ui.add_space(6.0);

        self.palette.well_frame().show(ui, |ui| {
            let mut changed = false;
            if ui
                .checkbox(&mut self.config.auto_reconnect, "Auto-reconnect if TCP socket drops")
                .changed()
            {
                changed = true;
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Volume Dial Soft Limit Marker:");
                if ui
                    .add(egui::Slider::new(&mut self.config.volume_soft_limit, 10..=60).integer())
                    .changed()
                {
                    changed = true;
                }
            });
            if changed {
                self.config.save();
                self.telnet.send(ClientAction::UpdateConfig {
                    auto_reconnect: self.config.auto_reconnect,
                    input_map: self.config.input_overrides.clone(),
                });
            }
        });

        ui.add_space(12.0);
        section_heading(ui, &self.palette, "INPUT WIRE CODE OVERRIDES (SI...)");
        ui.add_space(6.0);

        self.palette.well_frame().show(ui, |ui| {
            ui.label(
                RichText::new("Customize the SI parameter sent for each M-CR510 input if your firmware uses an alias (e.g. AUXD vs DIGITALIN).")
                    .size(11.0)
                    .color(self.palette.text_secondary),
            );
            ui.add_space(6.0);

            let mut edited = false;
            egui::Grid::new("input_override_grid")
                .num_columns(4)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    let fields: [(&str, &mut String); 9] = [
                        ("Internet Radio", &mut self.config.input_overrides.internet_radio),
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
                        ui.label(RichText::new(label).size(11.5));
                        if ui
                            .add(
                                egui::TextEdit::singleline(val)
                                    .desired_width(110.0)
                                    .font(FontId::monospace(11.5)),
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

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Reset Input Defaults").clicked() {
                    self.config.input_overrides = InputCodeMap::default();
                    edited = true;
                }
            });

            if edited {
                self.config.save();
                self.telnet.send(ClientAction::UpdateConfig {
                    auto_reconnect: self.config.auto_reconnect,
                    input_map: self.config.input_overrides.clone(),
                });
            }
        });
    }

    fn render_discovery_window(&mut self, ctx: &egui::Context) {
        if !self.show_discovery {
            return;
        }
        let mut open = self.show_discovery;
        egui::Window::new("LAN Receiver Discovery (SSDP / UPnP)")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .show(ctx, |ui| {
                if self.scanning_lan {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Scanning local network for Marantz M-CR510 via SSDP...");
                    });
                } else if self.discovered.is_empty() {
                    ui.label("No UPnP/SSDP devices responded on this subnet.");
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
                                    let title = if dev.is_marantz {
                                        format!("{}  [MATCH]", dev.name)
                                    } else {
                                        dev.name.clone()
                                    };
                                    ui.label(
                                        RichText::new(title).strong().color(if dev.is_marantz {
                                            self.palette.accent_brass
                                        } else {
                                            self.palette.text_primary
                                        }),
                                    );
                                    ui.label(
                                        RichText::new(format!("{} · {}", dev.ip, dev.model))
                                            .monospace()
                                            .size(11.0)
                                            .color(self.palette.text_muted),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button("Connect").clicked() {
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
                    if !self.scanning_lan && ui.button("Rescan").clicked() {
                        self.scanning_lan = true;
                        self.discovered.clear();
                        self.discovery_rx = Some(scan_lan_async(ctx.clone()));
                    }
                });
            });
        self.show_discovery = open;
    }
}

impl eframe::App for MarantzApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_backend();
        self.handle_shortcuts(ctx);
        self.render_header(ctx);
        self.render_discovery_window(ctx);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(self.palette.chassis_bg)
                    .inner_margin(Margin::same(12)),
            )
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(310.0, ui.available_height()),
                        Layout::top_down(Align::Min),
                        |ui| {
                            self.render_left_deck(ui);
                        },
                    );
                    ui.add_space(10.0);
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
