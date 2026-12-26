//! The window's page about versions: whether there is a newer one, and what is new in it.

use std::time::{Duration, Instant};

use eframe::egui::{
    Align, CornerRadius, Frame, Key, Label, Layout, Margin, OpenUrl, ProgressBar, RichText, ScrollArea, Stroke, Ui, vec2,
};

use crate::editor::icon_button;
use crate::link::{Snapshot, Wish};
use crate::news::points;
use crate::update::{Look, NOTES, PAGE, Update, VERSION};
use crate::window::{AMBER, BLUE_HOVER, CARD, CONTROL, EDGE, MUTED, main_button, quiet, semibold, text_button, wish};

/// An answer that comes at once looks as if nobody had checked.
const AT_LEAST: Duration = Duration::from_millis(700);

#[derive(Default)]
pub struct Versions {
    checked: Option<Instant>,
}

impl Versions {
    /// Opens the page and looks for a newer version. `default()` only opens it.
    pub fn check() -> Self {
        wish(Wish::CheckForUpdates);
        Self { checked: Some(Instant::now()) }
    }

    /// Returns false once the person goes back to the main page.
    pub fn show(&mut self, ui: &mut Ui, now: &Snapshot) -> bool {
        let mut back = ui.input(|input| input.key_pressed(Key::Escape));
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::left_to_right(Align::Center), |ui| {
            back |= icon_button(ui, "back", "Back", false).clicked();
            ui.label(RichText::new("Updates").size(17.0).family(semibold()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let button = text_button(ui, "All versions", MUTED, "All versions".into());
                if button.on_hover_text("Opens the download page").clicked() {
                    ui.ctx().open_url(OpenUrl::new_tab(PAGE));
                }
            });
        });
        ui.add_space(26.0);
        ui.vertical_centered(|ui| self.news(ui, now));
        ui.add_space(26.0);
        let (version, notes) = match &now.known.newer {
            Some((version, notes)) => (version.as_str(), notes.as_str()),
            None => (VERSION, NOTES),
        };
        whats_new(ui, version, notes);
        !back
    }

    fn news(&mut self, ui: &mut Ui, now: &Snapshot) {
        let title = |ui: &mut Ui, text: String| drop(ui.label(RichText::new(text).size(19.0).family(semibold())));
        match &now.known.update {
            Some(Update::Ready(version)) => {
                title(ui, format!("Version {version} is out"));
                quiet(ui, format!("You have {VERSION}"), MUTED);
                ui.add_space(6.0);
                if now.in_call {
                    // Restarting would forget what to put back after it.
                    quiet(ui, "You can update after your call", MUTED);
                } else if main_button(ui, "Update", true) {
                    wish(Wish::Update);
                }
            }
            Some(Update::Coming(percent)) => {
                title(ui, "Updating".into());
                quiet(ui, "Sidelap opens again by itself", MUTED);
                ui.add_space(10.0);
                ui.visuals_mut().extreme_bg_color = CONTROL;
                let bar = ProgressBar::new(f32::from(*percent) / 100.0).fill(BLUE_HOVER);
                ui.add(bar.desired_width(200.0).desired_height(6.0).corner_radius(CornerRadius::same(3)));
            }
            Some(Update::Failed(why)) => {
                title(ui, "Couldn't update".into());
                quiet(ui, why, AMBER);
                ui.add_space(6.0);
                if main_button(ui, "Try again", !now.in_call) {
                    wish(Wish::Update);
                }
                if text_button(ui, "Download it by hand", MUTED, "Download it by hand".into()).clicked() {
                    ui.ctx().open_url(OpenUrl::new_tab(PAGE));
                }
            }
            None => {
                title(ui, format!("Version {VERSION}"));
                let still = self.checked.map_or(Duration::ZERO, |at| AT_LEAST.saturating_sub(at.elapsed()));
                if !still.is_zero() {
                    ui.ctx().request_repaint_after(still);
                }
                match now.known.look {
                    Look::Done if still.is_zero() => quiet(ui, "This is the latest version", MUTED),
                    Look::Failed if still.is_zero() => {
                        quiet(ui, "Couldn't check. Are you online?", AMBER);
                        ui.add_space(6.0);
                        if ui.button("Try again").clicked() {
                            *self = Self::check();
                        }
                    }
                    _ => quiet(ui, "Checking for updates", MUTED),
                }
            }
        }
    }
}

fn whats_new(ui: &mut Ui, version: &str, notes: &str) {
    let points = points(notes);
    if points.is_empty() {
        return;
    }
    ui.label(RichText::new(format!("What's new in {version}")).size(12.5).color(MUTED));
    let frame = Frame::new().fill(CARD).stroke(Stroke::new(1.0, EDGE)).corner_radius(14);
    frame.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical().show(ui, |ui| {
            for (index, (title, text)) in points.iter().enumerate() {
                if index > 0 {
                    ui.add_space(8.0);
                }
                ui.spacing_mut().item_spacing.y = 3.0;
                if !title.is_empty() {
                    ui.add(Label::new(RichText::new(title).size(14.0).family(semibold())).wrap());
                }
                quiet(ui, text, MUTED);
            }
        });
    });
}
