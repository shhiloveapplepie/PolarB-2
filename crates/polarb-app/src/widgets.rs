use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, CornerRadius, RichText, Sense, Stroke, TextureHandle, TextureOptions, Vec2};
use polarb_core::model::{Track, YtCard};
use polarb_core::store::Store;
use polarb_core::util::format_duration;

use crate::engine::{Engine, Job};
use crate::theme::{bold_font, icon_font, icon_text, Theme};

enum ArtState {
    Loading,
    Ready(TextureHandle),
    Failed,
}

#[derive(Default)]
pub struct ArtCache {
    states: HashMap<String, ArtState>,
}

impl ArtCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_art_event(&mut self, url: &str, store: &Store) {
        if store.art_get(url).is_some() {
            self.states.remove(url);
        } else {
            self.states.insert(url.to_string(), ArtState::Failed);
        }
    }

    pub fn texture(
        &mut self,
        ctx: &egui::Context,
        url: &str,
        store: &Store,
        engine: &Arc<Engine>,
    ) -> Option<TextureHandle> {
        if url.is_empty() {
            return None;
        }
        if let Some(state) = self.states.get(url) {
            match state {
                ArtState::Ready(tex) => return Some(tex.clone()),
                ArtState::Failed => return None,
                ArtState::Loading => {
                    if let Some(bytes) = store.art_get(url) {
                        match decode_texture(ctx, url, &bytes) {
                            Some(tex) => {
                                self.states.insert(url.to_string(), ArtState::Ready(tex.clone()));
                                return Some(tex);
                            }
                            None => {
                                self.states.insert(url.to_string(), ArtState::Failed);
                                return None;
                            }
                        }
                    }
                    return None;
                }
            }
        }
        self.states.insert(url.to_string(), ArtState::Loading);
        engine.submit(Job::Art { url: url.to_string() });
        None
    }

    pub fn clear(&mut self) {
        self.states.clear();
    }
}

pub fn decode_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let image = image::load_from_memory(bytes).ok()?;
    let rgba = image.to_rgba8();
    let (w, h) = rgba.dimensions();
    let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
    Some(ctx.load_texture(name.to_string(), color, TextureOptions::LINEAR))
}

fn rounded_rect_fill(ui: &egui::Ui, rect: egui::Rect, radius: f32, fill: Color32) {
    ui.painter().rect_filled(rect, CornerRadius::same(radius as u8), fill);
}

/// Draws cover art, a rounded placeholder, or a loading shimmer. Returns
/// `(response, has_texture)`; the response is clickable when requested.
pub fn artwork(
    ui: &mut egui::Ui,
    theme: &Theme,
    arts: &mut ArtCache,
    url: Option<&str>,
    size: f32,
    radius: f32,
    store: &Store,
    engine: &Arc<Engine>,
    clickable: bool,
) -> (egui::Response, bool) {
    let sense = if clickable { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), sense);
    let texture = url.and_then(|u| arts.texture(ui.ctx(), u, store, engine));
    match texture {
        Some(tex) => {
            let image = egui::Image::from_texture(&tex)
                .fit_to_exact_size(Vec2::splat(size))
                .corner_radius(CornerRadius::same(radius.min(255.0) as u8));
            ui.put(rect, image);
            if clickable && response.hovered() {
                rounded_rect_fill(
                    ui,
                    rect,
                    radius,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 28),
                );
            }
            (response, true)
        }
        None => {
            let base = theme.alpha(theme.accent, if theme.dark { 58 } else { 44 });
            let glow = theme.alpha(theme.accent2, if theme.dark { 40 } else { 30 });
            rounded_rect_fill(ui, rect, radius, theme.surface_hi);
            let inner = rect.shrink(size * 0.12);
            rounded_rect_fill(ui, inner, (radius * 0.7).max(4.0), base);
            let dot = rect.shrink(size * 0.30);
            ui.painter().circle_filled(dot.center(), dot.width() * 0.5, glow);
            let icon_size = (size * 0.34).clamp(14.0, 96.0);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                icon_text("music_note"),
                icon_font(icon_size),
                theme.alpha(theme.accent, if theme.dark { 235 } else { 210 }),
            );
            (response, false)
        }
    }
}

pub fn icon_button(ui: &mut egui::Ui, _theme: &Theme, name: &str, size: f32, color: Color32) -> egui::Response {
    let button = egui::Button::new(RichText::new(icon_text(name)).font(icon_font(size)).color(color))
        .frame(false)
        .min_size(Vec2::new(44.0, 44.0));
    ui.add(button)
}

pub fn round_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    name: &str,
    size: f32,
    diameter: f32,
    filled: bool,
) -> egui::Response {
    let color = if filled { theme.on_accent() } else { theme.text };
    let fill = if filled { theme.accent } else { theme.alpha(theme.surface_hi, 235) };
    let stroke = if filled { Stroke::NONE } else { Stroke::new(1.0, theme.border) };
    ui.add(
        egui::Button::new(RichText::new(icon_text(name)).font(icon_font(size)).color(color))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same((diameter / 2.0).min(255.0) as u8))
            .min_size(Vec2::splat(diameter)),
    )
}

pub fn accent_button(ui: &mut egui::Ui, theme: &Theme, icon: &str, label: &str) -> egui::Response {
    let text = if icon.is_empty() {
        RichText::new(label).font(bold_font(14.5)).color(theme.on_accent())
    } else {
        RichText::new(format!("{}  {}", icon_text(icon), label))
            .font(bold_font(14.5))
            .color(theme.on_accent())
    };
    ui.add(
        egui::Button::new(text)
            .fill(theme.accent)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(99))
            .min_size(Vec2::new(0.0, 42.0)),
    )
}

pub fn soft_button(ui: &mut egui::Ui, theme: &Theme, icon: &str, label: &str) -> egui::Response {
    let text = if icon.is_empty() {
        RichText::new(label).font(bold_font(14.0)).color(theme.text)
    } else {
        RichText::new(format!("{}  {}", icon_text(icon), label))
            .font(bold_font(14.0))
            .color(theme.text)
    };
    ui.add(
        egui::Button::new(text)
            .fill(theme.surface_hi)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(99))
            .min_size(Vec2::new(0.0, 40.0)),
    )
}

pub fn chip(ui: &mut egui::Ui, theme: &Theme, label: &str, selected: bool) -> egui::Response {
    let text = RichText::new(label)
        .font(bold_font(13.5))
        .color(if selected { theme.on_accent() } else { theme.text });
    ui.add(
        egui::Button::new(text)
            .fill(if selected { theme.accent } else { theme.surface_hi })
            .stroke(if selected { Stroke::NONE } else { Stroke::new(1.0, theme.border) })
            .corner_radius(CornerRadius::same(99))
            .min_size(Vec2::new(0.0, 34.0)),
    )
}

pub fn section_header(ui: &mut egui::Ui, theme: &Theme, title: &str, subtitle: Option<&str>) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.add(egui::Label::new(RichText::new(title).font(bold_font(19.0)).color(theme.text)));
            if let Some(sub) = subtitle {
                ui.add(
                    egui::Label::new(RichText::new(sub).size(12.5).color(theme.text_dim))
                        .truncate(),
                );
            }
        });
    });
}

pub fn empty_state(ui: &mut egui::Ui, theme: &Theme, icon: &str, title: &str, body: &str) {
    ui.add_space(26.0);
    ui.vertical_centered(|ui| {
        egui::Frame::new()
            .fill(theme.alpha(theme.accent, 32))
            .corner_radius(99)
            .inner_margin(egui::Margin::same(18))
            .show(ui, |ui| {
                ui.label(RichText::new(icon_text(icon)).font(icon_font(32.0)).color(theme.accent));
            });
        ui.add_space(10.0);
        ui.label(RichText::new(title).font(bold_font(17.0)).color(theme.text));
        ui.add(
            egui::Label::new(RichText::new(body).size(13.5).color(theme.text_dim))
                .wrap()
                .halign(egui::Align::Center),
        );
    });
    ui.add_space(20.0);
}

pub fn card_carousel(
    ui: &mut egui::Ui,
    theme: &Theme,
    arts: &mut ArtCache,
    cards: &[YtCard],
    store: &Store,
    engine: &Arc<Engine>,
) -> Option<YtCard> {
    let mut clicked = None;
    egui::ScrollArea::horizontal()
        .id_salt(ui.make_persistent_id("cards"))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for card in cards {
                    let card_w = 142.0;
                    let resp = ui.allocate_ui_with_layout(
                        Vec2::new(card_w, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(card_w);
                            let (art_resp, _) = artwork(
                                ui,
                                theme,
                                arts,
                                card.thumbnail.as_deref(),
                                card_w,
                                18.0,
                                store,
                                engine,
                                true,
                            );
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&card.title).font(bold_font(13.5)).color(theme.text),
                                )
                                .truncate()
                                .sense(Sense::click()),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&card.subtitle).size(12.0).color(theme.text_dim),
                                )
                                .truncate(),
                            );
                            let rect = ui.min_rect();
                            let hit = ui.interact(rect, ui.make_persistent_id(("card", &card.id)), Sense::click());
                            art_resp.clicked() || hit.clicked()
                        },
                    );
                    if resp.inner {
                        clicked = Some(card.clone());
                    }
                }
            });
        });
    clicked
}

#[derive(Default)]
pub struct RowOpts<'a> {
    pub show_art: bool,
    pub art_size: f32,
    pub index: Option<usize>,
    pub trailing: Option<&'a str>,
    pub current: bool,
    pub liked: Option<bool>,
    pub show_like: bool,
    pub show_more: bool,
    pub subtitle: Option<String>,
}

pub enum RowHit {
    None,
    Play,
    More,
    ToggleLike,
}

pub fn track_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    arts: &mut ArtCache,
    track: &Track,
    opts: RowOpts<'_>,
    store: &Store,
    engine: &Arc<Engine>,
) -> RowHit {
    let mut hit = RowHit::None;
    let art_size = if opts.art_size > 0.0 { opts.art_size } else { 48.0 };
    let row_h = (art_size + 10.0).max(56.0);
    let frame_fill = if opts.current {
        theme.alpha(theme.accent, if theme.dark { 34 } else { 26 })
    } else {
        Color32::TRANSPARENT
    };
    egui::Frame::new()
        .fill(frame_fill)
        .corner_radius(18)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            let total_w = ui.available_width();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if opts.show_art {
                    let url = track.artwork_url();
                    let (art_resp, _) = artwork(
                        ui,
                        theme,
                        arts,
                        url,
                        art_size,
                        14.0,
                        store,
                        engine,
                        true,
                    );
                    if art_resp.clicked() {
                        hit = RowHit::Play;
                    }
                } else if let Some(index) = opts.index {
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(30.0, row_h), Sense::click());
                    let label = if opts.current {
                        icon_text("graphic_eq")
                    } else {
                        format!("{}", index + 1)
                    };
                    let color = if opts.current { theme.accent } else { theme.text_dim };
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        label,
                        if opts.current { icon_font(18.0) } else { bold_font(13.0) },
                        color,
                    );
                    if resp.clicked() {
                        hit = RowHit::Play;
                    }
                }

                let right_reserve = 44.0
                    * (opts.show_more as i32 + opts.show_like as i32) as f32
                    + if opts.trailing.is_some() { 46.0 } else { 0.0 }
                    + 6.0;
                let left_used = if opts.show_art { art_size + 10.0 } else if opts.index.is_some() { 40.0 } else { 0.0 };
                let text_w = (total_w - left_used - right_reserve - 12.0).max(80.0);
                let title_color = if opts.current { theme.accent } else { theme.text };
                let subtitle = opts.subtitle.clone().unwrap_or_else(|| track.subtitle());
                ui.allocate_ui_with_layout(
                    Vec2::new(text_w, art_size + 4.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_width(text_w);
                        ui.add_space(3.0);
                        let title = ui.add(
                            egui::Label::new(
                                RichText::new(&track.title).font(bold_font(14.5)).color(title_color),
                            )
                            .truncate()
                            .sense(Sense::click()),
                        );
                        if title.clicked() {
                            hit = RowHit::Play;
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(&subtitle).size(12.2).color(theme.text_dim),
                            )
                            .truncate()
                            .sense(Sense::click()),
                        );
                    },
                );

                if let Some(trailing) = opts.trailing {
                    ui.add(
                        egui::Label::new(RichText::new(trailing).size(12.0).color(theme.text_dim)),
                    );
                }
                if opts.show_like {
                    let liked = opts.liked.unwrap_or(false);
                    let icon = if liked { "favorite" } else { "favorite_border" };
                    let color = if liked { theme.accent } else { theme.text_dim };
                    if icon_button(ui, theme, icon, 20.0, color).clicked() {
                        hit = RowHit::ToggleLike;
                    }
                }
                if opts.show_more {
                    if icon_button(ui, theme, "more_vert", 21.0, theme.text_dim).clicked() {
                        hit = RowHit::More;
                    }
                }
            });
        });
    hit
}

pub fn duration_label(track: &Track) -> String {
    if track.duration > 0 {
        format_duration(track.duration as u64)
    } else {
        String::new()
    }
}
