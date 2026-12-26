//! The window on the laptop: which network the deck may be used on, pairing a phone, and settings.
//! Runs in its own process, see link.rs.

use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontDefinitions, FontFamily, FontId, Frame, Layout, Margin,
    Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, lerp, pos2, remap_clamp, vec2,
};
use qrcodegen::{QrCode, QrCodeEcc};

use crate::editor::{self, Editor, View};
use crate::link::{NetworkRow, Snapshot, Wish, write_line};
use crate::update::{Update, VERSION};
use crate::versions::Versions;
use crate::{firewall, host, symbols, themes};

const BACK: Color32 = Color32::from_rgb(14, 16, 19);
pub const CARD: Color32 = Color32::from_rgb(23, 26, 31);
pub const EDGE: Color32 = Color32::from_rgb(38, 42, 49);
pub const CONTROL: Color32 = Color32::from_rgb(36, 41, 48);
pub const CONTROL_HOVER: Color32 = Color32::from_rgb(48, 54, 63);
pub const TEXT: Color32 = Color32::from_rgb(230, 232, 235);
pub const MUTED: Color32 = Color32::from_rgb(152, 158, 168);
const BLUE: Color32 = Color32::from_rgb(30, 108, 196);
pub const BLUE_HOVER: Color32 = Color32::from_rgb(43, 124, 214);
pub const AMBER: Color32 = Color32::from_rgb(232, 176, 70);

/// How much height the title, the button and the gaps around the code take.
const AROUND_CODE: f32 = 122.0;

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn set_up(context: &egui::Context) {
    // The laptop's own typeface, with egui's fonts behind it for anything it lacks.
    let mut fonts = FontDefinitions::default();
    let mut add = |is_semibold: bool, name: &str, family: FontFamily| {
        let mut list = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        if let Some(font) = host::typeface(is_semibold) {
            fonts.font_data.insert(name.into(), Arc::new(font));
            list.insert(0, name.into());
        }
        fonts.families.insert(family, list);
    };
    add(true, "system semibold", semibold());
    add(false, "system", FontFamily::Proportional);
    context.set_fonts(fonts);

    // Always dark, title bar included. Otherwise a laptop in light mode mixes its own colours in.
    context.set_theme(egui::Theme::Dark);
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

pub fn quiet(ui: &mut Ui, text: impl Into<String>, colour: Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(13.5).color(colour)).wrap());
}

/// One line of the settings list: a symbol, a name, and what can be done about it.
fn row(ui: &mut Ui, symbol: &str, colour: Color32, name: impl FnOnce(&mut Ui), act: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 40.0), Layout::right_to_left(Align::Center), |ui| {
        act(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let (spot, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            symbols::paint(ui, symbol, spot.center(), 18.0, colour);
            name(ui);
        });
    });
}

/// Makes the window larger or smaller around its middle, without leaving the screen.
fn resize(context: &egui::Context, size: Vec2) {
    let (outer, inner, screen) = context.input(|input| {
        let window = input.viewport();
        (window.outer_rect, window.inner_rect, window.monitor_size)
    });
    let (Some(outer), Some(inner), Some(screen)) = (outer, inner, screen) else {
        return context.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
    };
    let border = outer.size() - inner.size();
    let size = size.min(screen - border - vec2(16.0, 64.0)); // the taskbar needs some room too
    let mut corner = outer.center() - (size + border) / 2.0;
    // On a second screen we don't know where its edges are.
    if Rect::from_min_size(pos2(-8.0, -8.0), screen + vec2(16.0, 16.0)).contains_rect(outer) {
        let last = screen - size - border - vec2(0.0, 48.0);
        corner = corner.max(pos2(0.0, 0.0)).min(pos2(last.x.max(0.0), last.y.max(0.0)));
    }
    context.send_viewport_cmd(egui::ViewportCommand::OuterPosition(corner));
    context.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
}

fn name_of(ui: &mut Ui, network: &NetworkRow, colour: Color32) {
    let name = ui.add(egui::Label::new(RichText::new(&network.name).color(colour)).truncate());
    name.on_hover_text("The deck is off on every network you haven't approved.");
}

fn act_on(ui: &mut Ui, network: &NetworkRow) {
    if network.approved {
        let button = text_button(ui, "Remove", MUTED, format!("Remove {}", network.name));
        if button.on_hover_text("Turns the deck off on this network").clicked() {
            wish(Wish::Remove(network.id.clone()));
        }
    } else if text_button(ui, "Approve", BLUE_HOVER, format!("Approve {}", network.name)).clicked() {
        wish(Wish::Approve(network.id.clone()));
    }
}

/// How wide the arrow of `unfold` is.
const FOLD: f32 = 12.0;

/// An arrow, with a few words in front of it, that shows or hides what is below.
fn unfold(ui: &mut Ui, text: &str, open: bool, what: &str) -> bool {
    let words = ui.painter().layout_no_wrap(text.into(), FontId::proportional(13.5), Color32::PLACEHOLDER);
    let gap = if text.is_empty() { 0.0 } else { 7.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(words.size().x + gap + FOLD, 32.0), Sense::click());
    let label = format!("{} {what}", if open { "Hide" } else { "Show" });
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let colour = if response.hovered() || response.has_focus() { TEXT } else { MUTED };
    let painter = ui.painter();
    painter.galley(pos2(rect.left(), rect.center().y - words.size().y / 2.0), words, colour);
    let turned = lerp(1.0..=-1.0, ui.ctx().animate_bool_responsive(response.id, open));
    let tip = pos2(rect.right() - FOLD / 2.0, rect.center().y + 2.5 * turned);
    let ends = [-5.0, 5.0].map(|x| tip + vec2(x, -5.0 * turned));
    painter.line(vec![ends[0], tip, ends[1]], Stroke::new(1.6, colour));
    response.clicked()
}

/// A button that is only its text, for things that are rarely needed.
pub fn text_button(ui: &mut Ui, text: &str, colour: Color32, label: String) -> egui::Response {
    let button = ui.add(egui::Button::new(RichText::new(text).size(13.5).color(colour)).frame(false));
    button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    button
}

/// The one button that matters most.
pub fn main_button(ui: &mut Ui, text: &str, enabled: bool) -> bool {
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
    let (rect, response) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, label));
    let place = ui.ctx().animate_bool_responsive(response.id, on);
    let off = if response.hovered() { Color32::from_rgb(86, 93, 104) } else { Color32::from_rgb(70, 76, 86) };
    let painter = ui.painter();
    painter.rect_filled(rect, 11, off.lerp_to_gamma(BLUE_HOVER, place));
    if response.has_focus() {
        painter.rect_stroke(rect.expand(3.0), 14, Stroke::new(2.0, TEXT), StrokeKind::Outside);
    }
    let x = lerp(rect.left() + 11.0..=rect.right() - 11.0, place);
    painter.circle_filled(pos2(x, rect.center().y), 8.0, Color32::WHITE);
    response.clicked()
}

/// `open` runs from 0 to 1 while the code unfolds.
fn paint_code(ui: &mut Ui, code: &QrCode, side: f32, open: f32) {
    let (space, response) = ui.allocate_exact_size(vec2(side, side * open), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "Code to scan with your phone or tablet"));
    // It folds up from below, and never lies under the text that takes its place.
    let rect = Rect::from_min_size(space.min, Vec2::splat(side));
    let mut painter = ui.painter().with_clip_rect(space.intersect(ui.clip_rect()));
    painter.multiply_opacity(open.powi(3));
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

/// A round light that fades out towards its edge.
fn glow(painter: &egui::Painter, centre: egui::Pos2, radius: f32, colour: Color32) {
    const SIDES: u32 = 40;
    const RINGS: [(f32, f32); 4] = [(0.3, 0.75), (0.55, 0.36), (0.8, 0.09), (1.0, 0.0)];
    let mut light = egui::Mesh::default();
    light.colored_vertex(centre, colour);
    for (ring, (reach, strength)) in RINGS.into_iter().enumerate() {
        for side in 0..SIDES {
            let turn = egui::emath::Rot2::from_angle(side as f32 / SIDES as f32 * std::f32::consts::TAU);
            light.colored_vertex(centre + turn * vec2(radius * reach, 0.0), colour.gamma_multiply(strength));
            let at = |ring: usize, side: u32| 1 + ring as u32 * SIDES + side % SIDES;
            if ring == 0 {
                light.add_triangle(0, at(0, side), at(0, side + 1));
            } else {
                light.add_triangle(at(ring - 1, side), at(ring, side), at(ring, side + 1));
                light.add_triangle(at(ring - 1, side), at(ring, side + 1), at(ring - 1, side + 1));
            }
        }
    }
    painter.add(light);
}

/// The app's icon, alive. The phone's square reaches for the laptop's, and once a phone connects the
/// two slide together and light up where they overlap.
#[derive(Default)]
struct Pair {
    /// 0 is apart, 1 is joined. Moves like a spring, so a change of mind halfway looks natural.
    at: f32,
    speed: f32,
    joined: Option<f64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Off,
    Waiting,
    Joined,
}

impl Pair {
    /// Returns whether it is still moving.
    fn step(&mut self, mood: Mood, time: f64, passed: f32, lively: bool) -> bool {
        let goal = if mood == Mood::Joined { 1.0 } else { 0.0 };
        if mood != Mood::Joined {
            self.joined = None;
        } else if self.joined.is_none() && self.at > 0.8 {
            self.joined = Some(time);
        }
        if !lively {
            (self.at, self.speed) = (goal, 0.0);
            return false;
        }
        // Small steps, so a slow frame can't make the spring explode.
        let mut left = passed.min(0.1);
        while left > 0.0 {
            let step = left.min(0.008);
            self.speed += ((goal - self.at) * 95.0 - self.speed * 13.0) * step;
            self.at += self.speed * step;
            left -= step;
        }
        if (goal - self.at).abs() < 0.001 && self.speed.abs() < 0.001 {
            (self.at, self.speed) = (goal, 0.0);
        }
        self.at != goal || self.joined.is_some_and(|since| time - since < 1.0)
    }

    fn paint(&self, painter: &egui::Painter, space: Rect, mood: Mood, time: f64, lively: bool) {
        // Measured from the icon, which is 1254 wide: 718 is how tall the joined squares are.
        let scale = space.height() / 718.0;
        let (big, small) = (vec2(599.0, 549.0) * scale, vec2(519.0, 504.0) * scale);
        let corner = (132.0 * scale).round() as u8;
        let breath = if mood == Mood::Waiting && lively { 0.5 - (time * 2.6).cos() as f32 * 0.5 } else { 0.0 };
        let apart = vec2(-720.0 + 95.0 * breath, 120.0);
        let from_big = lerp(apart..=vec2(-247.0, 190.0), self.at) * scale;
        let both = Rect::from_center_size(pos2(0.0, 0.0), big)
            .union(Rect::from_center_size(from_big.to_pos2(), small));
        let laptop = Rect::from_center_size(space.center() - both.center().to_vec2(), big);
        let phone = Rect::from_center_size(laptop.center() + from_big, small);

        let light = lerp(if mood == Mood::Off { 0.4 } else { 0.8 }..=1.0, self.at.clamp(0.0, 1.0));
        let glass = |red, green, blue, strength: f32| {
            Color32::from_rgba_unmultiplied(red, green, blue, (strength * light).clamp(0.0, 255.0) as u8)
        };
        let soft = |rect: Rect, corner: CornerRadius, colour, blur: f32| {
            painter.add(egui::epaint::RectShape::filled(rect, corner, colour).with_blur_width(blur));
        };
        for square in [laptop, phone] {
            painter.rect_filled(square, corner, glass(120, 155, 220, 46.0));
        }
        // A light that travels from the phone to the laptop while they look for each other.
        if mood == Mood::Waiting && lively && self.at < 0.3 {
            let way = (time / 1.9).fract() as f32;
            let eased = way * way * (3.0 - 2.0 * way);
            let strength = 255.0 * (way * std::f32::consts::PI).sin();
            glow(painter, phone.center().lerp(laptop.center(), eased), 170.0 * scale, glass(40, 140, 255, strength));
        }
        let shared = laptop.intersect(phone);
        if shared.is_positive() {
            let shown = remap_clamp(self.at, 0.45..=0.95, 0.0..=1.0);
            let shape = CornerRadius { nw: 0, ne: corner, sw: corner, se: 0 };
            soft(shared.expand(26.0 * scale), CornerRadius::same(corner), glass(0, 92, 255, 200.0 * shown), 170.0 * scale);
            painter.rect_filled(shared, shape, glass(20, 122, 255, 255.0 * shown));
            let shine = shared.right_top() + vec2(-110.0, 110.0) * scale;
            glow(painter, shine, 105.0 * scale, glass(70, 225, 255, 215.0 * shown));
            painter.rect_stroke(shared, shape, Stroke::new(1.5, glass(90, 215, 255, 230.0 * shown)), StrokeKind::Inside);
            // One ring goes out when they meet.
            if let Some(since) = self.joined.filter(|_| lively) {
                let age = (time - since) as f32;
                if age < 0.9 {
                    let ring = shared.expand(age.sqrt() * 330.0 * scale);
                    let round = (corner as f32 + (ring.width() - shared.width()) / 2.0).min(255.0) as u8;
                    let colour = glass(70, 160, 255, 150.0 * (1.0 - age / 0.9));
                    painter.rect_stroke(ring, round, Stroke::new(2.0, colour), StrokeKind::Middle);
                }
            }
        }
        for square in [laptop, phone] {
            painter.rect_stroke(square, corner, Stroke::new(1.5, glass(196, 212, 255, 205.0)), StrokeKind::Inside);
        }
    }
}

struct Window {
    now: Arc<Mutex<Snapshot>>,
    code: Option<(String, QrCode)>,
    /// Windows is asking for permission right now.
    asking: Arc<AtomicBool>,
    refused: Arc<AtomicBool>,
    /// How many were connected when "Add another device" was clicked.
    add_another: Option<usize>,
    /// They clicked "New link" and haven't said yet whether they mean it.
    renewing: bool,
    all_networks: bool,
    copied: Option<std::time::Instant>,
    pair: Pair,
    /// While the person is changing the layout, with the size the window had before.
    editor: Option<(Editor, Vec2)>,
    versions: Option<Versions>,
    /// What the window says, and since when, so a change can fade in.
    title: (String, f64),
    // As tall as they were in the last frame, to centre one and leave room for the other.
    stage_height: f32,
    squares_height: f32,
    list_height: f32,
    lively: bool,
    /// Compared with the deck's own count to learn when to come forward.
    called: Option<u32>,
    /// They would rather not let us press keys yet.
    later: bool,
    /// When something last happened, so the animation can rest if nobody is looking.
    stirred: f64,
}

pub fn wish(wish: Wish) {
    let _ = write_line(&mut std::io::stdout().lock(), &wish);
}

/// What the window is about right now.
enum Moment {
    Problem(String),
    NoNetwork,
    NewNetwork(NetworkRow),
    Firewall,
    Access,
    NewLink,
    Scan,
    Connected(usize),
}

impl Moment {
    fn of(now: &Snapshot, later: bool) -> Self {
        let mut here = now.networks.iter().filter(|network| network.connected);
        if let Some(problem) = &now.problem {
            Self::Problem(problem.clone())
        } else if here.clone().any(|network| network.approved) {
            match now.phones {
                _ if now.blocked => Self::Firewall,
                _ if now.needs_access && !later => Self::Access,
                0 => Self::Scan,
                many => Self::Connected(many),
            }
        } else {
            here.next().map_or(Self::NoNetwork, |network| Self::NewNetwork(network.clone()))
        }
    }

    fn title(&self) -> String {
        match self {
            Self::Problem(_) => "Not running".into(),
            Self::NoNetwork => "No network".into(),
            Self::NewNetwork(network) => format!("Is \"{}\" your network?", network.name),
            Self::Firewall => "Let your phone in".into(),
            Self::Access => "Let your phone press keys".into(),
            Self::NewLink => "Make a new link?".into(),
            Self::Scan => "Scan with your phone or tablet".into(),
            Self::Connected(1) => "Connected".into(),
            Self::Connected(many) => format!("{many} devices connected"),
        }
    }
}

impl Window {
    fn stage(&mut self, ui: &mut Ui, now: &Snapshot, moment: &Moment) {
        let (time, passed, busy) = ui.input(|input| (input.time, input.stable_dt, !input.events.is_empty()));
        if busy {
            self.stirred = time;
        }
        let awake = self.lively && time - self.stirred < 60.0;
        let mood = match moment {
            Moment::Scan => Mood::Waiting,
            Moment::Connected(_) => Mood::Joined,
            _ => Mood::Off,
        };
        let add_another = self.add_another.is_some() && !matches!(moment, Moment::NewLink);
        let scanning = matches!(moment, Moment::Scan) || add_another;
        let open = ui.ctx().animate_bool_with_time(ui.scope_id().with("code"), scanning, if self.lively { 0.35 } else { 0.0 });
        let open = open * open * (3.0 - 2.0 * open);
        let room = ui.available_height();

        ui.add_space(((room - self.stage_height) / 2.0).max(0.0));
        let top = ui.cursor().top();
        // With a long list below, the code needs the space more than the squares do.
        let spare = (room - AROUND_CODE - 140.0).min(84.0);
        let small = if spare < 40.0 { 0.0 } else { spare };
        // The words and the button come first.
        let left = room - (self.stage_height - self.squares_height) - 10.0;
        let large = if left < 40.0 { 0.0 } else { left.min(118.0) };
        let height = lerp(large..=small, open);
        self.squares_height = height;
        let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let moving = self.pair.step(mood, time, passed, self.lively);
        self.pair.paint(ui.painter(), space, mood, time, awake);
        ui.add_space(lerp(22.0..=12.0, open));

        let title = if add_another { Moment::Scan.title() } else { moment.title() };
        if self.title.0 != title {
            self.title = (title, time);
            self.stirred = time;
        }
        let shown = if self.lively { ((time - self.title.1) / 0.3).min(1.0) as f32 } else { 1.0 };
        ui.scope(|ui| {
            ui.multiply_opacity(shown);
            ui.add(egui::Label::new(RichText::new(&self.title.0).size(19.0).family(semibold())).wrap());
            self.details(ui, now, moment, room - small, open);
        });
        self.stage_height = ui.cursor().top() - ui.spacing().item_spacing.y - top;

        if moving || shown < 1.0 {
            ui.ctx().request_repaint();
        } else if mood == Mood::Waiting && awake {
            ui.ctx().request_repaint_after_secs(1.0 / 30.0); // plenty for something this slow
        }
    }

    fn details(&mut self, ui: &mut Ui, now: &Snapshot, moment: &Moment, room: f32, open: f32) {
        let narrow = |ui: &mut Ui| ui.set_max_width(300.0);
        if open > 0.0 {
            if self.code.as_ref().is_none_or(|(url, _)| *url != now.url) {
                self.code = QrCode::encode_text(&now.url, QrCodeEcc::Medium).ok().map(|code| (now.url.clone(), code));
            }
            ui.add_space(4.0 * open);
            if let Some((_, code)) = &self.code {
                paint_code(ui, code, (room - AROUND_CODE).clamp(110.0, 200.0), open);
            }
        }
        match moment {
            Moment::Problem(problem) => quiet(ui, problem, MUTED),
            Moment::NoNetwork => quiet(ui, "Connect to Wi-Fi or your phone's hotspot.", MUTED),
            Moment::NewNetwork(network) => {
                ui.vertical_centered(|ui| {
                    narrow(ui);
                    quiet(ui, "Don't approve public or shared Wi-Fi. Someone on it could control this laptop.", MUTED);
                });
                ui.add_space(8.0);
                if main_button(ui, "Approve", true) {
                    wish(Wish::Approve(network.id.clone()));
                }
            }
            Moment::Firewall => {
                let asking = self.asking.load(Ordering::SeqCst);
                if self.refused.load(Ordering::SeqCst) {
                    quiet(ui, "Nothing changed. Phones still can't connect.", AMBER);
                } else {
                    quiet(ui, "Windows asks for permission once.", MUTED);
                }
                ui.add_space(8.0);
                if main_button(ui, if asking { "Waiting for your answer" } else { "Allow phones" }, !asking) {
                    self.ask_firewall(ui.ctx(), now.port);
                }
            }
            Moment::Access => {
                ui.vertical_centered(|ui| {
                    narrow(ui);
                    quiet(ui, "Shortcuts, media keys and the trackpad need this. In the list that opens, turn on Sidelap.", MUTED);
                });
                ui.add_space(8.0);
                if main_button(ui, "Open settings", true) {
                    wish(Wish::AskForAccess);
                }
                self.later = text_button(ui, "Later", MUTED, "Later".into()).clicked();
            }
            Moment::NewLink => {
                ui.vertical_centered(|ui| {
                    narrow(ui);
                    quiet(ui, "The old one stops working at once. Every phone and tablet has to scan the new code.", MUTED);
                });
                ui.add_space(8.0);
                if main_button(ui, "Make a new link", true) {
                    wish(Wish::NewLink);
                    (self.renewing, self.add_another, self.copied) = (false, None, None);
                }
                if text_button(ui, "Cancel", MUTED, "Cancel".into()).clicked() {
                    self.renewing = false;
                }
            }
            Moment::Scan | Moment::Connected(_) => {
                ui.add_space(4.0);
                if let Some(problem) = &now.deck_problem {
                    quiet(ui, problem, AMBER);
                }
                match (moment, self.add_another) {
                    (Moment::Connected(many), None) => {
                        self.add_another = ui.button("Add another device").clicked().then_some(*many);
                    }
                    (Moment::Connected(_), Some(_)) => {
                        let done = |me: &mut Self, ui: &mut Ui| {
                            if ui.button("Cancel").clicked() {
                                me.add_another = None;
                            }
                        };
                        self.with_new_link(ui, "Cancel", done);
                    }
                    _ => {
                        let text = self.copy_text();
                        self.with_new_link(ui, text, |me, ui| me.copy_link(ui, &now.url));
                    }
                }
            }
        }
    }

    /// A button that says `text`, and next to it "New link", both in the middle.
    fn with_new_link(&mut self, ui: &mut Ui, text: &str, button: impl FnOnce(&mut Self, &mut Ui)) {
        const NEW: &str = "New link";
        let wide = |text: &str, size: f32| {
            ui.painter().layout_no_wrap(text.into(), FontId::proportional(size), TEXT).size().x + 2.0 * ui.spacing().button_padding.x
        };
        let size = vec2(wide(text, 14.0) + ui.spacing().item_spacing.x + wide(NEW, 13.5), 32.0);
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            button(self, ui);
            let new = text_button(ui, NEW, MUTED, NEW.into());
            self.renewing |= new.on_hover_text("For when somebody else may have this one").clicked();
        });
    }

    fn copy_text(&self) -> &'static str {
        let fresh = self.copied.is_some_and(|at| at.elapsed().as_secs() < 4);
        if fresh { "Copied. Keep it private" } else { "Copy link" }
    }

    fn copy_link(&mut self, ui: &mut Ui, url: &str) {
        if ui.button(self.copy_text()).clicked() {
            ui.ctx().copy_text(url.into());
            self.copied = Some(std::time::Instant::now());
        }
        if self.copied.is_some_and(|at| at.elapsed().as_secs() < 5) {
            ui.ctx().request_repaint_after_secs(0.5);
        }
    }

    fn ask_firewall(&self, context: &egui::Context, port: u16) {
        self.refused.store(false, Ordering::SeqCst);
        self.asking.store(true, Ordering::SeqCst);
        let (asking, refused, context) = (self.asking.clone(), self.refused.clone(), context.clone());
        std::thread::spawn(move || {
            refused.store(!firewall::ask(port), Ordering::SeqCst);
            asking.store(false, Ordering::SeqCst);
            wish(Wish::LookAgain);
            context.request_repaint();
        });
    }

    /// The networks the laptop is on, and with one click under them the others that are approved.
    fn networks(&mut self, ui: &mut Ui, now: &Snapshot, moment: &Moment) {
        // The network being asked about is already on the stage.
        let asked = |network: &NetworkRow| matches!(moment, Moment::NewNetwork(new) if new == network);
        let (here, away): (Vec<_>, Vec<_>) =
            now.networks.iter().filter(|network| !asked(network)).partition(|network| network.connected);
        if here.is_empty() && away.is_empty() {
            return;
        }
        let open = self.all_networks && !away.is_empty();
        let mut toggled = false;
        let mut toggle = |ui: &mut Ui, text: String| toggled |= unfold(ui, &text, open, "other networks");
        if here.is_empty() {
            let many = if away.len() == 1 { "network" } else { "networks" };
            let name = |ui: &mut Ui| drop(ui.label(format!("{} other {many}", away.len())));
            row(ui, "wifi", MUTED, name, |ui| toggle(ui, String::new()));
        }
        for (index, network) in here.iter().enumerate() {
            let colour = if network.approved { BLUE_HOVER } else { MUTED };
            row(ui, "wifi", colour, |ui| name_of(ui, network, TEXT), |ui| {
                if !away.is_empty() && index == 0 {
                    toggle(ui, if open { String::new() } else { format!("{} more", away.len()) });
                } else if open {
                    ui.add_space(FOLD + 10.0);
                }
                // One click further away as long as there is something to open.
                if open || away.is_empty() || !network.approved {
                    act_on(ui, network);
                }
            });
        }
        if open {
            let height = if away.len() > 3 { 98.0 } else { 114.0 }; // half a row shows that there is more
            egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                for network in away {
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(FOLD + 10.0);
                        act_on(ui, network);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add_space(32.0);
                            name_of(ui, network, MUTED);
                        });
                    });
                }
            });
            ui.add_space(4.0);
        }
        if toggled {
            self.all_networks = !self.all_networks;
        }
        ui.separator();
    }

    fn update(&mut self, ui: &mut Ui, update: &Update, in_call: bool) {
        let (colour, text) = match update {
            Update::Ready(version) => (BLUE_HOVER, format!("Version {version} is out")),
            Update::Coming(_) => (BLUE_HOVER, "Updating".into()),
            Update::Failed(_) => (AMBER, "Couldn't update".into()),
        };
        let name = |ui: &mut Ui| {
            let name = ui.label(text);
            if let Update::Failed(why) = update {
                name.on_hover_text(why);
            }
        };
        row(ui, "download", colour, name, |ui| match update {
            Update::Ready(_) => {
                if !in_call {
                    if text_button(ui, "Update", BLUE_HOVER, "Update Sidelap".into()).clicked() {
                        wish(Wish::Update);
                    }
                    ui.add_space(8.0);
                }
                if text_button(ui, "What's new", BLUE_HOVER, "What's new".into()).clicked() {
                    self.versions = Some(Versions::default());
                }
            }
            Update::Coming(percent) => quiet(ui, format!("{percent}%"), MUTED),
            Update::Failed(_) => {
                if text_button(ui, "Details", BLUE_HOVER, "Why it couldn't update".into()).clicked() {
                    self.versions = Some(Versions::default());
                }
            }
        });
        ui.separator();
    }

    fn list(&mut self, ui: &mut Ui, now: &Snapshot, moment: &Moment) {
        let frame = Frame::new().fill(CARD).stroke(Stroke::new(1.0, EDGE)).corner_radius(14);
        frame.inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.visuals_mut().widgets.noninteractive.bg_stroke = Stroke::new(1.0, EDGE);
            if let Some(update) = &now.known.update {
                self.update(ui, update, now.in_call);
            }
            self.networks(ui, now, moment);
            let mut view = None;
            row(ui, "grid", MUTED, |ui| drop(ui.label("Layout")), |ui| {
                if text_button(ui, "Edit", BLUE_HOVER, "Edit the layout".into()).clicked() {
                    view = Some(View::Edit);
                }
                ui.add_space(8.0);
                if text_button(ui, "Choose", BLUE_HOVER, "Choose a layout".into()).clicked() {
                    view = Some(View::Gallery);
                }
            });
            ui.separator();
            row(ui, "palette", MUTED, |ui| drop(ui.label("Theme")), |ui| {
                let name = themes::named(&now.theme).name;
                if text_button(ui, name, BLUE_HOVER, format!("Theme: {name}")).clicked() {
                    view = Some(View::Themes);
                }
            });
            ui.separator();
            if let Some(view) = view {
                self.editor = Some((Editor::new(ui.ctx(), self.lively, view), ui.ctx().content_rect().size()));
                resize(ui.ctx(), editor::WINDOW);
            }
            if let Some(problem) = &now.agents_problem {
                let name = |ui: &mut Ui| drop(ui.label("Your agents can't ask the deck").on_hover_text(problem));
                row(ui, "comment", AMBER, name, |_| {});
                ui.separator();
            }
            row(ui, "power", MUTED, |ui| drop(ui.label(host::START_BY_ITSELF)), |ui| {
                if switch(ui, now.starts_by_itself, host::START_BY_ITSELF) {
                    wish(Wish::StartByItself(!now.starts_by_itself));
                }
            });
            if now.known.update.is_none() {
                ui.separator();
                row(ui, "refresh", MUTED, |ui| drop(ui.label(format!("Version {VERSION}"))), |ui| {
                    if text_button(ui, "Check for updates", BLUE_HOVER, "Check for updates".into()).clicked() {
                        self.versions = Some(Versions::check());
                    }
                });
            }
        });
    }
}

impl eframe::App for Window {
    /// Also runs while nobody can see the window.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // On Windows the deck does this from outside. A Mac only lets a program bring itself forward.
        let now = self.now.lock().unwrap().called;
        if cfg!(target_os = "macos") && self.called.replace(now).is_some_and(|before| before != now) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let now = self.now.lock().unwrap().clone();
        let moment = match Moment::of(&now, self.later) {
            Moment::Scan | Moment::Connected(_) if self.renewing => Moment::NewLink,
            moment => {
                self.renewing = false;
                moment
            }
        };
        // The code goes away by itself once the new device is in.
        self.add_another = self.add_another.filter(|&then| matches!(moment, Moment::NewLink) || matches!(moment, Moment::Connected(many) if many <= then));
        let panel = egui::CentralPanel::default().frame(Frame::new().fill(BACK).inner_margin(Margin::same(16)));
        if let Some((editor, before)) = &mut self.editor {
            let stay = panel.show(ui, |ui| editor.show(ui, &now)).inner;
            if !stay {
                resize(ui.ctx(), *before);
                self.editor = None;
                ui.ctx().request_repaint();
            }
            return;
        }
        if let Some(versions) = &mut self.versions {
            if !panel.show(ui, |ui| versions.show(ui, &now)).inner {
                self.versions = None;
                ui.ctx().request_repaint();
            }
            return;
        }
        panel.show(ui, |ui| {
            let (all, before) = (ui.max_rect(), (self.stage_height, self.list_height));
            let line = all.bottom() - self.list_height;
            let below = Rect::from_min_max(pos2(all.left(), line), all.max);
            let list = ui.scope_builder(UiBuilder::new().max_rect(below), |ui| self.list(ui, &now, &moment));
            self.list_height = list.response.rect.height();
            let above = Rect::from_min_max(all.min, pos2(all.right(), line - 12.0));
            let centred = Layout::top_down(Align::Center);
            ui.scope_builder(UiBuilder::new().max_rect(above).layout(centred), |ui| self.stage(ui, &now, &moment));
            if before.0 == 0.0 || (before.1 - self.list_height).abs() > 0.5 {
                ui.ctx().request_discard("measured the parts"); // draw again before anyone sees it
            }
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
        .with_inner_size([380.0, 620.0])
        .with_min_inner_size([340.0, 600.0])
        .with_maximize_button(false)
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
            add_another: None,
            renewing: false,
            all_networks: false,
            copied: None,
            pair: Pair::default(),
            editor: None,
            versions: None,
            title: Default::default(),
            stage_height: 0.0,
            squares_height: 0.0,
            list_height: 0.0,
            lively: host::animations_on(),
            called: None,
            later: false,
            stirred: 0.0,
        }))
    };
    let _ = eframe::run_native(title, options, Box::new(start));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_looks_the_same_in_light_and_dark_mode() {
        for system in [egui::Theme::Dark, egui::Theme::Light] {
            let context = egui::Context::default();
            set_up(&context);
            for _ in 0..2 {
                let input = egui::RawInput { system_theme: Some(system), ..Default::default() };
                context.run_ui(input, |_| ()).drop_without_applying_deltas();
            }
            let style = context.global_style();
            assert_eq!(style.visuals.panel_fill, BACK, "{system:?}");
            assert_eq!(style.visuals.override_text_color, Some(TEXT), "{system:?}");
            assert_eq!(style.spacing.interact_size.y, 32.0, "{system:?}");
        }
    }
}
