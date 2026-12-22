//! The window on the laptop: which network the deck may be used on, pairing a phone, and settings.
//! Runs in its own process, see link.rs.

use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout, Margin, Rect,
    RichText, Role, Sense, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use qrcodegen::{QrCode, QrCodeEcc};

use crate::firewall;
use crate::link::{NetworkRow, Snapshot, Wish, write_line};

const BACK: Color32 = Color32::from_rgb(14, 16, 19);
const CARD: Color32 = Color32::from_rgb(23, 26, 31);
const EDGE: Color32 = Color32::from_rgb(38, 42, 49);
const CONTROL: Color32 = Color32::from_rgb(36, 41, 48);
const CONTROL_HOVER: Color32 = Color32::from_rgb(48, 54, 63);
const TEXT: Color32 = Color32::from_rgb(230, 232, 235);
const MUTED: Color32 = Color32::from_rgb(152, 158, 168);
const BLUE: Color32 = Color32::from_rgb(30, 108, 196);
const BLUE_HOVER: Color32 = Color32::from_rgb(43, 124, 214);
const GREEN: Color32 = Color32::from_rgb(52, 199, 123);
const AMBER: Color32 = Color32::from_rgb(232, 176, 70);

fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

fn set_up(context: &egui::Context) {
    // Windows' own typeface, with egui's fonts behind it for anything it lacks.
    let mut fonts = FontDefinitions::default();
    let mut add = |file: &str, name: &str, family: FontFamily| {
        let mut list = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        if let Ok(font) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(font)));
            list.insert(0, name.into());
        }
        fonts.families.insert(family, list);
    };
    add("seguisb.ttf", "segoe semibold", semibold());
    add("segoeui.ttf", "segoe", FontFamily::Proportional);
    context.set_fonts(fonts);

    let mut look = egui::Visuals::dark();
    look.panel_fill = BACK;
    look.override_text_color = Some(TEXT);
    look.selection.bg_fill = BLUE;
    for (widget, fill) in [
        (&mut look.widgets.inactive, CONTROL),
        (&mut look.widgets.hovered, CONTROL_HOVER),
        (&mut look.widgets.active, CONTROL_HOVER),
    ] {
        (widget.bg_fill, widget.weak_bg_fill) = (fill, fill);
        widget.corner_radius = CornerRadius::same(8);
        widget.bg_stroke = Stroke::NONE;
        widget.expansion = 0.0;
    }
    context.set_visuals(look);
    context.global_style_mut(|style| {
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(14.0, 7.0);
        style.spacing.interact_size.y = 32.0;
        style.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.5));
        style.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
        style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.5));
    });
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let frame = Frame::new().fill(CARD).stroke(Stroke::new(1.0, EDGE)).corner_radius(14).inner_margin(Margin::same(18));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(4.0);
}

fn heading(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).size(18.0).family(semibold()));
}

fn quiet(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).size(13.5).color(MUTED));
}

/// The one button that matters most.
fn main_button(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = BLUE;
        (widgets.hovered.weak_bg_fill, widgets.active.weak_bg_fill) = (BLUE_HOVER, BLUE_HOVER);
        let label = RichText::new(text).family(semibold()).color(Color32::WHITE);
        ui.add_enabled(enabled, egui::Button::new(label).min_size(vec2(0.0, 36.0))).clicked()
    })
    .inner
}

fn switch(ui: &mut Ui, on: bool, label: &str) -> bool {
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, label));
        let place = ui.ctx().animate_bool_responsive(response.id, on);
        let off = if response.hovered() { Color32::from_rgb(86, 93, 104) } else { Color32::from_rgb(70, 76, 86) };
        let painter = ui.painter();
        painter.rect_filled(rect, 11, off.lerp_to_gamma(GREEN, place));
        if response.has_focus() {
            painter.rect_stroke(rect.expand(3.0), 14, Stroke::new(2.0, BLUE_HOVER), egui::StrokeKind::Outside);
        }
        let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, place);
        painter.circle_filled(pos2(x, rect.center().y), 8.0, Color32::WHITE);
        let text = ui.add(egui::Label::new(label).selectable(false).sense(Sense::CLICK));
        response.clicked() || text.clicked()
    })
    .inner
}

fn paint_code(ui: &mut Ui, code: &QrCode, side: f32) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "Code to scan with your phone"));
    let painter = ui.painter();
    painter.rect_filled(rect, 10, Color32::WHITE);
    // Whole pixels, or thin lines appear between the squares.
    let (scale, count) = (ui.ctx().pixels_per_point(), code.size());
    let square = (side * scale / (count + 6) as f32).floor() / scale;
    let start = rect.center() - Vec2::splat(square * count as f32 / 2.0);
    let start = pos2((start.x * scale).round() / scale, (start.y * scale).round() / scale);
    for y in 0..count {
        let mut x = 0;
        while x < count {
            let run = (x..count).take_while(|&x| code.get_module(x, y)).count() as i32;
            if run > 0 {
                let corner = start + vec2(x as f32, y as f32) * square;
                painter.rect_filled(Rect::from_min_size(corner, vec2(run as f32, 1.0) * square), 0, Color32::BLACK);
            }
            x += run + 1;
        }
    }
}

struct Window {
    now: Arc<Mutex<Snapshot>>,
    code: Option<(String, QrCode)>,
    /// Windows is asking for permission right now.
    asking: Arc<AtomicBool>,
    refused: Arc<AtomicBool>,
    pair_another: bool,
    copied: Option<std::time::Instant>,
}

fn wish(wish: Wish) {
    let _ = write_line(&mut std::io::stdout().lock(), &wish);
}

impl Window {
    fn status(&self, ui: &mut Ui, now: &Snapshot) {
        let usable = now.networks.iter().any(|network| network.connected && network.approved);
        let (colour, text) = if now.problem.is_some() {
            (AMBER, "Not running".to_string())
        } else if !now.networks.iter().any(|network| network.connected) {
            (MUTED, "Off, no network".into())
        } else if !usable {
            (MUTED, "Off on this network".into())
        } else if now.blocked {
            (AMBER, "Waiting for permission".into())
        } else {
            match now.phones {
                0 => (MUTED, "On, waiting for your phone".into()),
                1 => (GREEN, "Your phone is connected".into()),
                many => (GREEN, format!("{many} phones are connected")),
            }
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new("Control Deck").size(24.0).family(semibold()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(text).size(14.0).color(TEXT));
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.5, colour);
            });
        });
        ui.add_space(6.0);
    }

    fn ask_about(&self, ui: &mut Ui, network: &NetworkRow) {
        card(ui, |ui| {
            heading(ui, format!("Is \"{}\" your network?", network.name));
            ui.label("The deck is off here until you approve it.");
            quiet(
                ui,
                "Approve only your home Wi-Fi or your own hotspot. Where strangers share the network, someone could \
                 copy your deck link and control this laptop.",
            );
            ui.add_space(4.0);
            if main_button(ui, &format!("Approve \"{}\"", network.name), true) {
                wish(Wish::Approve(network.id.clone()));
            }
        });
    }

    fn ask_firewall(&self, ui: &mut Ui, now: &Snapshot) {
        card(ui, |ui| {
            heading(ui, "Let your phone through Windows Firewall");
            ui.label("Windows keeps phones out until you allow it. You only do this once.");
            quiet(ui, "It opens one port, for this app only, to devices on the same network as the laptop.");
            ui.add_space(4.0);
            let asking = self.asking.load(Ordering::SeqCst);
            if main_button(ui, if asking { "Waiting for your answer" } else { "Allow phones" }, !asking) {
                self.refused.store(false, Ordering::SeqCst);
                self.asking.store(true, Ordering::SeqCst);
                let (asking, refused, port, context) =
                    (self.asking.clone(), self.refused.clone(), now.port, ui.ctx().clone());
                std::thread::spawn(move || {
                    refused.store(!firewall::ask(crate::find_window(std::process::id()), port), Ordering::SeqCst);
                    asking.store(false, Ordering::SeqCst);
                    wish(Wish::LookAgain);
                    context.request_repaint();
                });
            }
            if self.refused.load(Ordering::SeqCst) {
                ui.label(RichText::new("Nothing changed, so phones still can't connect.").color(AMBER));
            }
        });
    }

    fn pair(&mut self, ui: &mut Ui, now: &Snapshot) {
        card(ui, |ui| {
            if now.phones > 0 && !self.pair_another {
                heading(ui, "You're all set");
                ui.label("Open Deck from your phone's Home Screen whenever Control Deck is on.");
                ui.add_space(4.0);
                self.pair_another = ui.button("Pair another phone").clicked();
                return;
            }
            heading(ui, "Open the deck on your iPhone");
            if self.code.as_ref().is_none_or(|(url, _)| *url != now.url) {
                self.code = QrCode::encode_text(&now.url, QrCodeEcc::Medium).ok().map(|code| (now.url.clone(), code));
            }
            ui.add_space(2.0);
            ui.horizontal_top(|ui| {
                if let Some((_, code)) = &self.code {
                    paint_code(ui, code, 176.0);
                    ui.add_space(8.0);
                }
                ui.vertical(|ui| {
                    for (number, step) in [
                        ("1", "Point the iPhone's Camera at this code and tap the link."),
                        ("2", "In Safari, tap Share, then Add to Home Screen."),
                        ("3", "From then on, open Deck from the Home Screen."),
                    ] {
                        ui.horizontal_top(|ui| {
                            ui.label(RichText::new(number).color(MUTED));
                            ui.add(egui::Label::new(step).wrap());
                        });
                    }
                    ui.add_space(4.0);
                    let fresh = self.copied.is_some_and(|at| at.elapsed().as_secs() < 2);
                    if ui.button(if fresh { "Copied" } else { "Copy the link" }).clicked() {
                        ui.ctx().copy_text(now.url.clone());
                        self.copied = Some(std::time::Instant::now());
                    }
                    if fresh {
                        ui.ctx().request_repaint_after_secs(0.5);
                    }
                });
            });
            quiet(ui, "Anyone with this link on an approved network can control the laptop, so don't share it.");
        });
    }

    fn networks(&self, ui: &mut Ui, rows: &[&NetworkRow]) {
        card(ui, |ui| {
            heading(ui, "Networks");
            quiet(ui, "The deck only works on networks you've approved. Everywhere else it stays off.");
            for network in rows {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (text, change) = if network.approved {
                            ("Remove", Wish::Remove(network.id.clone()))
                        } else {
                            ("Approve", Wish::Approve(network.id.clone()))
                        };
                        let button = ui.button(text);
                        button.widget_info(|| {
                            WidgetInfo::labeled(Role::Button, true, format!("{text} {}", network.name))
                        });
                        if button.clicked() {
                            wish(change);
                        }
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.add(egui::Label::new(&network.name).truncate());
                            let state = if network.approved { "Approved" } else { "Not approved" };
                            let here = if network.connected { ", connected now" } else { "" };
                            quiet(ui, format!("{state}{here}"));
                        });
                    });
                });
            }
        });
    }

    fn settings(&self, ui: &mut Ui, now: &Snapshot) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                if switch(ui, now.start_with_windows, "Start with Windows") {
                    wish(Wish::StartWithWindows(!now.start_with_windows));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Edit buttons").on_hover_text("Opens deck.json. The phone updates when you save.").clicked()
                    {
                        wish(Wish::EditButtons);
                    }
                });
            });
            if let Some(problem) = &now.deck_problem {
                ui.label(RichText::new(problem).color(AMBER));
                quiet(ui, "Until it's fixed, the phone keeps the last buttons that worked.");
            }
        });
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Quit").clicked() {
                    wish(Wish::Quit);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Closing this window leaves the deck on, next to the clock. Quit turns it off.")
                                .size(13.0)
                                .color(MUTED),
                        )
                        .wrap(),
                    );
                });
            });
        });
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let now = self.now.lock().unwrap().clone();
        if now.phones == 0 {
            self.pair_another = false;
        }
        let panel = egui::CentralPanel::default().frame(Frame::new().fill(BACK).inner_margin(Margin::same(20)));
        panel.show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                self.status(ui, &now);
                if let Some(problem) = &now.problem {
                    card(ui, |ui| {
                        heading(ui, "Control Deck can't start yet");
                        ui.label(problem);
                    });
                    self.settings(ui, &now);
                    return;
                }
                let here = || now.networks.iter().filter(|network| network.connected);
                let usable = here().any(|network| network.approved);
                let unknown = here().find(|network| !network.approved);
                match unknown {
                    _ if usable && now.blocked => self.ask_firewall(ui, &now),
                    _ if usable => self.pair(ui, &now),
                    Some(network) => self.ask_about(ui, network),
                    None => card(ui, |ui| {
                        heading(ui, "This laptop isn't on a network");
                        ui.label("Connect to your home Wi-Fi or your phone's hotspot.");
                    }),
                }
                // The network being asked about is already at the top.
                let rows: Vec<_> =
                    now.networks.iter().filter(|&network| usable || Some(network) != unknown).collect();
                if !rows.is_empty() {
                    self.networks(ui, &rows);
                }
                self.settings(ui, &now);
            });
        });
    }
}

/// Shows the window until it is closed or the tray process ends.
pub fn run(title: &str, icon: &[u8]) {
    let mut lines = BufReader::new(std::io::stdin()).lines();
    let Some(first) = lines.next().and_then(Result::ok).and_then(|line| serde_json::from_str(&line).ok()) else {
        return; // the tray process is gone
    };
    let now: Arc<Mutex<Snapshot>> = Arc::new(Mutex::new(first));
    let viewport = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([560.0, 730.0])
        .with_min_inner_size([460.0, 360.0])
        .with_icon(eframe::icon_data::from_png_bytes(icon).expect("bad embedded icon"));
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    let start = move |creation: &eframe::CreationContext| -> Result<Box<dyn eframe::App>, _> {
        set_up(&creation.egui_ctx);
        let (context, shown) = (creation.egui_ctx.clone(), now.clone());
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                if let Ok(news) = serde_json::from_str(&line) {
                    let mut shown = shown.lock().unwrap();
                    if *shown != news {
                        *shown = news;
                        context.request_repaint();
                    }
                }
            }
            std::process::exit(0); // the tray process quit
        });
        Ok(Box::new(Window {
            now,
            code: None,
            asking: Default::default(),
            refused: Default::default(),
            pair_another: false,
            copied: None,
        }))
    };
    let _ = eframe::run_native(title, options, Box::new(start));
}
