use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke, StrokeKind, Vec2};
use polarb_core::lyrics::{provider_off, provider_order};
use polarb_core::model::{PlaylistSource, Source, Track, YtCard, YtCardKind};
use polarb_core::util::format_duration;
use polarb_core::ytmusic::SearchFilter;

use crate::app::{Detail, NpView, PolarBApp, Tab};
use crate::engine::{Phase, RepeatMode};
use crate::platform;
use crate::theme::{self, bold_font, display_font, icon_text, Theme};
use crate::widgets::{self, RowHit, RowOpts};

pub fn render(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0.0, theme.bg);
    // soft background blobs
    ui.painter().circle_filled(rect.left_top() + Vec2::new(rect.width() * 0.18, rect.height() * 0.12), rect.width() * 0.35, theme.alpha(theme.accent, if theme.dark { 18 } else { 16 }));
    ui.painter().circle_filled(rect.right_bottom() + Vec2::new(-rect.width() * 0.18, -rect.height() * 0.22), rect.width() * 0.42, theme.alpha(theme.accent2, if theme.dark { 16 } else { 14 }));

    if app.show_onboarding {
        onboarding(app, ui);
        toasts(app, ui);
        return;
    }

    let insets = app.insets;
    let safe = egui::Rect::from_min_max(
        rect.min + Vec2::new(insets[0] + 10.0, insets[1] + 8.0),
        rect.max - Vec2::new(insets[2] + 10.0, insets[3] + 8.0),
    );

    if app.wide {
        wide_layout(app, ui, safe);
    } else {
        narrow_layout(app, ui, safe);
    }

    if app.player_visible {
        now_playing(app, ui, rect);
    }
    if app.track_menu.is_some() {
        track_menu(app, ui, rect);
    }
    toasts(app, ui);
}

fn narrow_layout(app: &mut PolarBApp, ui: &mut egui::Ui, safe: egui::Rect) {
    let mini_h = if app.current_track().is_some() && !app.player_visible { 76.0 } else { 0.0 };
    let nav_h = 68.0;
    let content_rect = egui::Rect::from_min_max(safe.min, safe.max - Vec2::new(0.0, mini_h + nav_h + 6.0));
    let mini_rect = egui::Rect::from_min_max(
        egui::pos2(safe.min.x, safe.max.y - nav_h - mini_h - 4.0),
        egui::pos2(safe.max.x, safe.max.y - nav_h - 4.0),
    );
    let nav_rect = egui::Rect::from_min_max(
        egui::pos2(safe.min.x, safe.max.y - nav_h),
        egui::pos2(safe.max.x, safe.max.y),
    );

    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
        content(app, ui);
    });
    if mini_h > 0.0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(mini_rect), |ui| {
            mini_player(app, ui);
        });
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(nav_rect), |ui| {
        bottom_nav(app, ui);
    });
}

fn wide_layout(app: &mut PolarBApp, ui: &mut egui::Ui, safe: egui::Rect) {
    let sidebar_w = 220.0;
    let mini_h = if app.current_track().is_some() && !app.player_visible { 76.0 } else { 0.0 };
    let side_rect = egui::Rect::from_min_max(safe.min, egui::pos2(safe.min.x + sidebar_w, safe.max.y - mini_h - 6.0));
    let content_rect = egui::Rect::from_min_max(egui::pos2(safe.min.x + sidebar_w + 12.0, safe.min.y), egui::pos2(safe.max.x, safe.max.y - mini_h - 6.0));
    let mini_rect = egui::Rect::from_min_max(egui::pos2(safe.min.x, safe.max.y - mini_h), safe.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(side_rect), |ui| { sidebar(app, ui); });
    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| { content(app, ui); });
    if mini_h > 0.0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(mini_rect), |ui| { mini_player(app, ui); });
    }
}

fn sidebar(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    egui::Frame::new().fill(theme.alpha(theme.surface, 210)).corner_radius(24).inner_margin(Margin::same(14)).stroke(Stroke::new(1.0, theme.border)).show(ui, |ui| {
        ui.label(RichText::new("PolarB").font(display_font(28.0)).color(theme.text));
        ui.label(RichText::new("your music, unboxed").size(12.0).color(theme.text_dim));
        ui.add_space(16.0);
        for (tab, icon, label) in [(Tab::Home,"home","Home"),(Tab::Search,"search","Search"),(Tab::Library,"library_music","Library"),(Tab::Stats,"bar_chart","Stats"),(Tab::Settings,"settings","Settings")] {
            let selected = app.detail.is_none() && app.tab == tab;
            let text = RichText::new(format!("{}  {label}", icon_text(icon))).font(bold_font(14.0)).color(if selected { theme.on_accent() } else { theme.text });
            let fill = if selected { theme.accent } else { Color32::TRANSPARENT };
            let resp = ui.add(egui::Button::new(text).fill(fill).stroke(Stroke::NONE).corner_radius(14).min_size(Vec2::new(ui.available_width(), 42.0)));
            if resp.clicked() { app.tab = tab; app.detail = None; }
            ui.add_space(4.0);
        }
    });
}

fn content(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let has_detail = app.detail.is_some();
    if has_detail {
        detail_screen(app, ui);
    } else {
        match app.tab {
            Tab::Home => home_screen(app, ui),
            Tab::Search => search_screen(app, ui),
            Tab::Library => library_screen(app, ui),
            Tab::Stats => stats_screen(app, ui),
            Tab::Settings => settings_screen(app, ui),
        }
    }
}

fn top_bar(app: &mut PolarBApp, ui: &mut egui::Ui, title: &str, show_back: bool) {
    let theme = app.theme;
    ui.horizontal(|ui| {
        if show_back {
            if widgets::icon_button(ui, &theme, "arrow_back", 22.0, theme.text).clicked() { app.back(); }
        }
        ui.label(RichText::new(title).font(bold_font(24.0)).color(theme.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let account = app.accounts.active().map(|a| a.name.clone()).unwrap_or_else(|| "Guest".into());
            if ui.add(egui::Button::new(RichText::new(account).size(12.5).color(theme.text_dim)).fill(theme.surface_hi).stroke(Stroke::new(1.0, theme.border)).corner_radius(99)).clicked() {
                app.tab = Tab::Settings; app.detail = None;
            }
        });
    });
    ui.add_space(8.0);
}

fn home_screen(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    top_bar(app, ui, "Home", false);
    egui::ScrollArea::vertical().id_salt("home_scroll").auto_shrink([false,false]).show(ui, |ui| {
        // quick chips
        ui.horizontal_wrapped(|ui| {
            if widgets::chip(ui, &theme, "Search songs", false).clicked() { app.search_prompt(SearchFilter::Songs); }
            if widgets::chip(ui, &theme, "Your playlists", false).clicked() { app.tab = Tab::Library; }
            if widgets::chip(ui, &theme, "Stats", false).clicked() { app.tab = Tab::Stats; }
            if widgets::chip(ui, &theme, "Recognize", false).clicked() { app.start_recognition(); }
        });
        ui.add_space(10.0);

        if app.home_loading { ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("Loading home…").color(theme.text_dim)); }); ui.add_space(8.0); }
        if let Some(err) = app.home_error.clone() { ui.colored_label(theme.danger, err); }

        let shelves = app.home.clone().unwrap_or_default();
        if shelves.is_empty() && !app.home_loading {
            widgets::empty_state(ui, &theme, "home", "Nothing here yet", "Sign in to YouTube Music in Settings, or search for something to play.");
        }
        for shelf in shelves {
            widgets::section_header(ui, &theme, &shelf.title, shelf.subtitle.as_deref());
            ui.add_space(6.0);
            let clicked = widgets::card_carousel(ui, &theme, &mut app.art_cache, &shelf.items, &app.store, &app.engine);
            if let Some(card) = clicked { handle_card_click(app, card); }
            ui.add_space(14.0);
        }
        ui.add_space(100.0);
    });
}

fn handle_card_click(app: &mut PolarBApp, card: YtCard) {
    match card.kind {
        YtCardKind::Song | YtCardKind::Video => {
            let video_id = card.video_id.clone().unwrap_or_else(|| card.id.clone());
            let track = Track {
                key: format!("yt:{video_id}"),
                source: Source::YouTube,
                title: card.title.clone(),
                artist: card.subtitle.clone(),
                video_id: Some(video_id),
                thumbnail: card.thumbnail.clone(),
                is_video: card.kind == YtCardKind::Video,
                ..Default::default()
            };
            app.play_one(track, "home");
        }
        YtCardKind::Album => app.open_detail(Detail::Album(card.id)),
        YtCardKind::Artist => app.open_detail(Detail::Artist(card.id)),
        YtCardKind::Playlist | YtCardKind::Mix | YtCardKind::Other => app.open_detail(Detail::RemotePlaylist(card.id)),
    }
}

fn search_screen(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    top_bar(app, ui, "Search", false);
    ui.horizontal(|ui| {
        let resp = ui.add(egui::TextEdit::singleline(&mut app.search.query).hint_text("Songs, artists, albums, playlists…").desired_width(ui.available_width() - 90.0));
        let go = ui.add(egui::Button::new(RichText::new("Go").font(bold_font(14.0)).color(theme.on_accent())).fill(theme.accent).corner_radius(12).min_size(Vec2::new(64.0, 36.0)));
        if go.clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
            let q = app.search.query.clone();
            if !q.trim().is_empty() { app.run_search(q, app.search.filter); }
        }
    });
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        for (label, filter) in [("Songs",SearchFilter::Songs),("Videos",SearchFilter::Videos),("Albums",SearchFilter::Albums),("Artists",SearchFilter::Artists),("Playlists",SearchFilter::Playlists)] {
            if widgets::chip(ui, &theme, label, app.search.filter == filter).clicked() {
                app.search.filter = filter;
                let q = app.search.query.clone();
                if !q.trim().is_empty() { app.run_search(q, filter); }
            }
        }
    });
    ui.add_space(8.0);
    if app.search.loading { ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("Searching…").color(theme.text_dim)); }); }
    if let Some(err) = app.search.error.clone() { ui.colored_label(theme.danger, err); }

    let results = app.search.results.clone();
    egui::ScrollArea::vertical().id_salt("search_scroll").auto_shrink([false,false]).show(ui, |ui| {
        let Some(results) = results else {
            if !app.search.loading { widgets::empty_state(ui, &theme, "search", "Find your music", "Search YouTube Music for songs, albums, artists and playlists."); }
            ui.add_space(100.0);
            return;
        };
        if results.is_empty() && !app.search.loading { widgets::empty_state(ui, &theme, "search_off", "No results", "Try a different search."); }
        // songs/videos
        let tracks = if app.search.filter == SearchFilter::Videos { &results.videos } else { &results.songs };
        let tracks = tracks.clone();
        let current_key = app.current_track().map(|t| t.key);
        for track in &tracks {
            let liked = app.is_liked(track);
            let current = current_key.as_deref() == Some(track.key.as_str());
            let hit = widgets::track_row(ui, &theme, &mut app.art_cache, track, RowOpts { show_art: true, art_size: 50.0, index: None, trailing: None, current, liked: Some(liked), show_like: true, show_more: true, subtitle: None }, &app.store, &app.engine);
            match hit { RowHit::Play => { let tracks2 = tracks.clone(); let idx = tracks2.iter().position(|t| t.key == track.key).unwrap_or(0); app.play_tracks(tracks2, idx, "search", false); } RowHit::More => { app.track_menu_from_playlist = None; app.track_menu = Some(track.clone()); } RowHit::ToggleLike => { let t = track.clone(); app.toggle_like(&t); } RowHit::None => {} }
        }
        // card results
        let cards: Vec<YtCard> = match app.search.filter { SearchFilter::Albums => results.albums.clone(), SearchFilter::Artists => results.artists.clone(), SearchFilter::Playlists => results.playlists.clone(), _ => Vec::new() };
        for card in cards {
            let hit = ui.horizontal(|ui| {
                let (art, _) = widgets::artwork(ui, &theme, &mut app.art_cache, card.thumbnail.as_deref(), 54.0, if card.kind==YtCardKind::Artist { 27.0 } else { 14.0 }, &app.store, &app.engine, true);
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(RichText::new(&card.title).font(bold_font(14.5)).color(theme.text)).truncate());
                    ui.add(egui::Label::new(RichText::new(&card.subtitle).size(12.0).color(theme.text_dim)).truncate());
                });
                art.clicked() || ui.interact(ui.min_rect(), ui.make_persistent_id(("sr", &card.id)), Sense::click()).clicked()
            }).inner;
            if hit { handle_card_click(app, card); }
            ui.add_space(6.0);
        }
        ui.add_space(100.0);
    });
}

fn library_screen(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    top_bar(app, ui, "Library", false);
    egui::ScrollArea::vertical().id_salt("lib_scroll").auto_shrink([false,false]).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if widgets::accent_button(ui, &theme, "add", "New playlist").clicked() { app.create_playlist_flow(); }
            if widgets::soft_button(ui, &theme, "download", "Import link").clicked() { app.import_prompt_link(); }
            if widgets::soft_button(ui, &theme, "folder_open", "Scan device").clicked() { app.engine.submit(crate::engine::Job::ScanLocal); app.toast("Scanning device music…"); }
            if widgets::soft_button(ui, &theme, "graphic_eq", "Recognize").clicked() { app.start_recognition(); }
        });
        ui.add_space(10.0);

        if app.import.busy {
            ui.horizontal(|ui| { ui.spinner(); let msg = app.import.progress.as_ref().map(|(d,t,n)| format!("Importing {d}/{t}: {n}")).unwrap_or_else(|| "Importing…".into()); ui.label(RichText::new(msg).color(theme.text_dim)); });
            ui.add_space(6.0);
        }
        if let Some(err) = app.import.error.clone() { ui.colored_label(theme.danger, err); ui.add_space(6.0); }

        // recognition
        if app.recognition.busy || app.recognition.result.is_some() || app.recognition.error.is_some() || app.recognition.none {
            app.theme.card().show(ui, |ui| {
                ui.horizontal(|ui| { ui.label(RichText::new(icon_text("graphic_eq")).font(theme::icon_font(20.0)).color(theme.accent)); ui.label(RichText::new("Recognition").font(bold_font(15.0)).color(theme.text)); });
                if app.recognition.busy { ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("Listening…").color(theme.text_dim)); }); if widgets::soft_button(ui, &theme, "close", "Cancel").clicked() { app.cancel_recognition(); } }
                if let Some(err) = app.recognition.error.clone() { ui.colored_label(theme.danger, err); }
                if app.recognition.none { ui.label(RichText::new("No match. Try a clearer clip.").color(theme.text_dim)); }
                if let Some(res) = app.recognition.result.clone() {
                    ui.label(RichText::new(&res.title).font(bold_font(16.0)).color(theme.text));
                    ui.label(RichText::new(&res.artist).size(13.0).color(theme.text_dim));
                    ui.horizontal_wrapped(|ui| {
                        if widgets::accent_button(ui, &theme, "search", "Search on YouTube").clicked() { app.tab = Tab::Search; app.search.filter = SearchFilter::Songs; app.run_search(res.search_query(), SearchFilter::Songs); }
                    });
                }
            });
            ui.add_space(10.0);
        }

        widgets::section_header(ui, &theme, "Playlists", Some("Local and imported"));
        ui.add_space(6.0);
        let playlists = app.playlists.clone();
        for playlist in playlists {
            let count = if playlist.source == PlaylistSource::Local { playlist.tracks.len() } else { playlist.track_count.unwrap_or(playlist.tracks.len() as u32) as usize };
            let subtitle = format!("{} • {count} tracks", if playlist.source == PlaylistSource::Local { "Local" } else { "YouTube" });
            let resp = app.theme.card().show(ui, |ui| {
                ui.horizontal(|ui| {
                    let icon = if playlist.id == "liked" { "favorite" } else { "queue_music" };
                    egui::Frame::new().fill(theme.alpha(theme.accent, 28)).corner_radius(12).inner_margin(Margin::same(10)).show(ui, |ui| { ui.label(RichText::new(icon_text(icon)).font(theme::icon_font(20.0)).color(theme.accent)); });
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&playlist.title).font(bold_font(15.0)).color(theme.text));
                        ui.label(RichText::new(subtitle).size(12.0).color(theme.text_dim));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| { ui.label(RichText::new(icon_text("chevron_right")).font(theme::icon_font(20.0)).color(theme.text_dim)); });
                });
            }).response.interact(Sense::click());
            if resp.clicked() {
                match playlist.source {
                    PlaylistSource::Local => app.open_detail(Detail::LocalPlaylist(playlist.id.clone())),
                    PlaylistSource::YouTube => if let Some(remote) = playlist.remote_id.clone() { app.open_detail(Detail::RemotePlaylist(remote)); },
                }
            }
            ui.add_space(8.0);
        }

        ui.add_space(8.0);
        widgets::section_header(ui, &theme, "Device music", Some(&format!("{} tracks", app.local_tracks.len())));
        let tracks = app.local_tracks.clone();
        let current_key = app.current_track().map(|t| t.key);
        for track in &tracks {
            let liked = app.is_liked(track);
            let current = current_key.as_deref() == Some(track.key.as_str());
            let hit = widgets::track_row(ui, &theme, &mut app.art_cache, track, RowOpts { show_art: true, art_size: 48.0, current, liked: Some(liked), show_like: true, show_more: true, ..RowOpts::default() }, &app.store, &app.engine);
            match hit { RowHit::Play => { let idx = tracks.iter().position(|t| t.key == track.key).unwrap_or(0); app.play_tracks(tracks.clone(), idx, "local", false); } RowHit::More => { app.track_menu_from_playlist = None; app.track_menu = Some(track.clone()); } RowHit::ToggleLike => { let t = track.clone(); app.toggle_like(&t); } RowHit::None => {} }
        }
        if tracks.is_empty() && !app.import.busy {
            widgets::empty_state(ui, &theme, "library_music", "No local music yet", "Tap Scan device to load audio from your phone.");
        }
        ui.add_space(100.0);
    });
}

fn detail_screen(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    let title = app.detail_title();
    top_bar(app, ui, &title, true);
    if app.detail_loading {
        ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("Loading…").color(theme.text_dim)); });
    }
    if let Some(err) = app.detail_error.clone() { ui.colored_label(theme.danger, err); ui.add_space(6.0); }

    let detail = app.detail.clone();
    match detail {
        Some(Detail::Album(_)) => album_detail(app, ui),
        Some(Detail::Artist(_)) => artist_detail(app, ui),
        Some(Detail::RemotePlaylist(_)) => remote_playlist_detail(app, ui),
        Some(Detail::LocalPlaylist(id)) => local_playlist_detail(app, ui, &id),
        Some(Detail::Import) => import_detail(app, ui),
        None => {}
    }
}

fn album_detail(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    let Some(album) = app.album.clone() else { return; };
    egui::ScrollArea::vertical().id_salt("album_scroll").auto_shrink([false,false]).show(ui, |ui| {
        ui.horizontal(|ui| {
            widgets::artwork(ui, &theme, &mut app.art_cache, album.thumbnail.as_deref(), 150.0, 24.0, &app.store, &app.engine, false);
            ui.vertical(|ui| {
                ui.label(RichText::new(&album.title).font(display_font(26.0)).color(theme.text));
                let artist_resp = ui.add(egui::Label::new(RichText::new(&album.artist).font(bold_font(15.0)).color(theme.accent)).sense(Sense::click()));
                if artist_resp.clicked() { app.open_artist_for(&album.artist, album.artist_id.as_deref()); }
                let meta = [album.year.map(|y| y.to_string()), Some(format!("{} tracks", album.tracks.len()))].into_iter().flatten().collect::<Vec<_>>().join(" • ");
                ui.label(RichText::new(meta).size(12.5).color(theme.text_dim));
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if widgets::accent_button(ui, &theme, "play_arrow", "Play").clicked() { let tracks = album.tracks.clone(); app.play_tracks(tracks, 0, "album", false); }
                    if widgets::soft_button(ui, &theme, "shuffle", "Shuffle").clicked() { let tracks = album.tracks.clone(); app.play_tracks(tracks, 0, "album", true); }
                });
            });
        });
        ui.add_space(12.0);
        let tracks = album.tracks.clone();
        let current_key = app.current_track().map(|t| t.key);
        for track in &tracks {
            let liked = app.is_liked(track);
            let current = current_key.as_deref() == Some(track.key.as_str());
            let dur = widgets::duration_label(track);
            let hit = widgets::track_row(ui, &theme, &mut app.art_cache, track, RowOpts { show_art: false, art_size: 0.0, index: track.track_no.map(|n| n as usize), trailing: Some(&dur), current, liked: Some(liked), show_like: true, show_more: true, subtitle: Some(track.artist.clone()) }, &app.store, &app.engine);
            match hit { RowHit::Play => { let idx = tracks.iter().position(|t| t.key == track.key).unwrap_or(0); app.play_tracks(tracks.clone(), idx, "album", false); } RowHit::More => { app.track_menu_from_playlist = None; app.track_menu = Some(track.clone()); } RowHit::ToggleLike => { let t = track.clone(); app.toggle_like(&t); } RowHit::None => {} }
        }
        ui.add_space(100.0);
    });
}

fn artist_detail(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    let Some(artist) = app.artist.clone() else { return; };
    egui::ScrollArea::vertical().id_salt("artist_scroll").auto_shrink([false,false]).show(ui, |ui| {
        // banner
        let banner_h = 170.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), banner_h), Sense::hover());
        let banner_url = artist.banner.as_deref().or(artist.thumbnail.as_deref());
        let mut drew = false;
        if let Some(url) = banner_url {
            if let Some(tex) = app.art_cache.texture(ui.ctx(), url, &app.store, &app.engine) {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0,0.0), egui::pos2(1.0,1.0));
                ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
                drew = true;
            }
        }
        if !drew {
            ui.painter().rect_filled(rect, CornerRadius::same(20), theme.alpha(theme.accent, 42));
        }
        ui.painter().rect_filled(rect, CornerRadius::same(20), Color32::from_rgba_unmultiplied(0,0,0, if theme.dark { 110 } else { 70 }));
        // avatar/name overlay
        let name_pos = rect.left_bottom() + Vec2::new(18.0, -20.0);
        ui.painter().text(name_pos, Align2::LEFT_BOTTOM, &artist.name, display_font(30.0), Color32::WHITE);
        if let Some(listeners) = artist.listeners.as_ref().filter(|s| !s.is_empty()) {
            ui.painter().text(name_pos + Vec2::new(0.0, 18.0), Align2::LEFT_BOTTOM, listeners, FontId::proportional(13.0), Color32::from_rgba_unmultiplied(255,255,255,210));
        }
        ui.add_space(10.0);

        // bio
        if let Some(desc) = artist.description.as_ref().filter(|s| !s.trim().is_empty()) {
            app.theme.card().show(ui, |ui| {
                ui.label(RichText::new("About").font(bold_font(15.0)).color(theme.text));
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(desc).size(13.2).color(theme.text_dim)).wrap());
            });
            ui.add_space(10.0);
        }

        ui.horizontal_wrapped(|ui| {
            if widgets::accent_button(ui, &theme, "play_arrow", "Play top songs").clicked() { let tracks = artist.top_songs.clone(); app.play_tracks(tracks, 0, "artist", false); }
            if widgets::soft_button(ui, &theme, "shuffle", "Shuffle").clicked() { let tracks = artist.top_songs.clone(); app.play_tracks(tracks, 0, "artist", true); }
        });
        ui.add_space(10.0);

        if !artist.top_songs.is_empty() {
            widgets::section_header(ui, &theme, "Top songs", None);
            let tracks = artist.top_songs.clone();
            let current_key = app.current_track().map(|t| t.key);
            for track in &tracks {
                let liked = app.is_liked(track);
                let current = current_key.as_deref()==Some(track.key.as_str());
                let hit = widgets::track_row(ui, &theme, &mut app.art_cache, track, RowOpts { show_art: true, art_size: 48.0, current, liked: Some(liked), show_like: true, show_more: true, ..RowOpts::default() }, &app.store, &app.engine);
                match hit { RowHit::Play => { let idx = tracks.iter().position(|t| t.key==track.key).unwrap_or(0); app.play_tracks(tracks.clone(), idx, "artist", false); } RowHit::More => { app.track_menu_from_playlist=None; app.track_menu=Some(track.clone()); } RowHit::ToggleLike => { let t=track.clone(); app.toggle_like(&t); } RowHit::None => {} }
            }
            ui.add_space(10.0);
        }

        for (label, cards) in [("Albums",&artist.albums),("Singles",&artist.singles),("Playlists",&artist.playlists),("Fans also like",&artist.related),("Videos",&artist.videos)] {
            if cards.is_empty() { continue; }
            widgets::section_header(ui, &theme, label, None);
            ui.add_space(6.0);
            let clicked = widgets::card_carousel(ui, &theme, &mut app.art_cache, cards, &app.store, &app.engine);
            if let Some(card) = clicked { handle_card_click(app, card); }
            ui.add_space(12.0);
        }
        ui.add_space(100.0);
    });
}

fn remote_playlist_detail(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    let Some(pl) = app.remote_playlist.clone() else { return; };
    egui::ScrollArea::vertical().id_salt("rpl_scroll").auto_shrink([false,false]).show(ui, |ui| {
        header_card(app, ui, pl.thumbnail.as_deref(), &pl.title, pl.owner.as_deref().unwrap_or("YouTube Music"), &format!("{} tracks", pl.tracks.len()), &pl.tracks, "playlist");
        ui.add_space(10.0);
        track_list(app, ui, &pl.tracks, "playlist", None);
        ui.add_space(100.0);
    });
}

fn local_playlist_detail(app: &mut PolarBApp, ui: &mut egui::Ui, id: &str) {
    let Some(pl) = app.playlist_by_id(id) else { ui.label("Playlist not found"); return; };
    let playlist_id = pl.id.clone();
    egui::ScrollArea::vertical().id_salt(("lpl", id)).auto_shrink([false,false]).show(ui, |ui| {
        header_card(app, ui, pl.thumbnail.as_deref(), &pl.title, "Local playlist", &format!("{} tracks", pl.tracks.len()), &pl.tracks, "local playlist");
        ui.add_space(10.0);
        track_list(app, ui, &pl.tracks, "local playlist", Some(&playlist_id));
        ui.add_space(100.0);
    });
}

fn header_card(app: &mut PolarBApp, ui: &mut egui::Ui, art: Option<&str>, title: &str, subtitle: &str, meta: &str, tracks: &[Track], context: &str) {
    let theme = app.theme;
    ui.horizontal(|ui| {
        widgets::artwork(ui, &theme, &mut app.art_cache, art, 140.0, 22.0, &app.store, &app.engine, false);
        ui.vertical(|ui| {
            ui.label(RichText::new(title).font(display_font(26.0)).color(theme.text));
            ui.label(RichText::new(subtitle).size(13.0).color(theme.text_dim));
            ui.label(RichText::new(meta).size(12.0).color(theme.text_dim));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if widgets::accent_button(ui, &theme, "play_arrow", "Play").clicked() { app.play_tracks(tracks.to_vec(), 0, context, false); }
                if widgets::soft_button(ui, &theme, "shuffle", "Shuffle").clicked() { app.play_tracks(tracks.to_vec(), 0, context, true); }
            });
        });
    });
}

fn track_list(app: &mut PolarBApp, ui: &mut egui::Ui, tracks: &[Track], context: &str, playlist_id: Option<&str>) {
    let theme = app.theme;
    let current_key = app.current_track().map(|t| t.key);
    let tracks_vec = tracks.to_vec();
    for (idx, track) in tracks_vec.iter().enumerate() {
        let liked = app.is_liked(track);
        let current = current_key.as_deref()==Some(track.key.as_str());
        let dur = widgets::duration_label(track);
        let hit = widgets::track_row(ui, &theme, &mut app.art_cache, track, RowOpts { show_art: true, art_size: 48.0, index: Some(idx + 1), trailing: Some(&dur), current, liked: Some(liked), show_like: true, show_more: true, subtitle: Some(track.artist.clone()) }, &app.store, &app.engine);
        match hit {
            RowHit::Play => { app.play_tracks(tracks_vec.clone(), idx, context, false); }
            RowHit::More => { app.track_menu_from_playlist = playlist_id.map(|s| s.to_string()); app.track_menu = Some(track.clone()); }
            RowHit::ToggleLike => { let t = track.clone(); app.toggle_like(&t); }
            RowHit::None => {}
        }
    }
    if tracks.is_empty() { widgets::empty_state(ui, &theme, "queue_music", "No tracks", "This playlist is empty."); }
}

fn import_detail(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    let Some(draft) = app.import_draft.clone() else { widgets::empty_state(ui, &theme, "download", "Nothing to import", "Paste a YouTube Music or Spotify playlist link from Library."); return; };
    egui::ScrollArea::vertical().id_salt("import_scroll").auto_shrink([false,false]).show(ui, |ui| {
        app.theme.card().show(ui, |ui| {
            ui.label(RichText::new(&draft.name).font(display_font(24.0)).color(theme.text));
            ui.label(RichText::new(format!("{} • {} tracks", draft.source, draft.tracks.len())).color(theme.text_dim));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if widgets::accent_button(ui, &theme, "cloud_download", "Import to YouTube").clicked() { app.import_create_yt(); }
                if widgets::soft_button(ui, &theme, "library_music", "Create local playlist").clicked() { app.import_create_local(); }
                if widgets::soft_button(ui, &theme, "close", "Discard").clicked() { app.discard_import_draft(); }
            });
        });
        ui.add_space(10.0);
        for t in &draft.tracks {
            ui.label(RichText::new(format!("{} — {}", t.title, t.artist)).size(13.0).color(theme.text));
            ui.add_space(2.0);
        }
        if let Some(matches) = app.import.local_matches.clone() {
            ui.add_space(10.0);
            widgets::section_header(ui, &theme, "Local matches", None);
            for m in matches.iter().take(60) {
                let status = if m.local_key.is_some() { "matched" } else { "missing" };
                let color = if m.local_key.is_some() { theme.success } else { theme.text_dim };
                ui.label(RichText::new(format!("[{status}] {} — {}", m.title, m.artist)).size(12.5).color(color));
            }
        }
        ui.add_space(100.0);
    });
}

fn stats_screen(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    top_bar(app, ui, "Stats", false);
    egui::ScrollArea::vertical().id_salt("stats_scroll").auto_shrink([false,false]).show(ui, |ui| {
        let stats = app.stats.clone().unwrap_or_else(|| polarb_core::stats::compute_stats(&app.events, app.tz_offset, polarb_core::util::now_unix(), 30));
        let total_minutes = stats.total_secs / 60;
        let today_secs = stats.daily.last().map(|d| d.secs).unwrap_or(0) / 60;
        let _best_streak = stats.streak_days;
        let peak_hour = stats.hourly.iter().enumerate().max_by_key(|(_, v)| *v).map(|(i, _)| i).unwrap_or(0);
        ui.columns(2, |cols| {
            stat_card(&mut cols[0], &theme, "Minutes", &total_minutes.to_string(), "last 30 days");
            stat_card(&mut cols[1], &theme, "Plays", &stats.total_plays.to_string(), &format!("{} min today", today_secs));
        });
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            stat_card(&mut cols[0], &theme, "Streak", &format!("{}d", stats.streak_days), &format!("active {}d", stats.active_days));
            stat_card(&mut cols[1], &theme, "Peak hour", &format!("{:02}:00", peak_hour), "when you listen most");
        });
        ui.add_space(12.0);
        widgets::section_header(ui, &theme, "Top tracks", None);
        for t in stats.top_tracks.iter().take(8) {
            let track = Track { key: t.track_key.clone(), source: if t.track_key.starts_with("local:") { Source::Local } else { Source::YouTube }, title: t.title.clone(), artist: t.artist.clone(), thumbnail: t.thumbnail.clone(), duration: t.secs as u32, ..Default::default() };
            let subtitle = format!("{} plays • {} min", t.plays, t.secs / 60);
            let hit = widgets::track_row(ui, &theme, &mut app.art_cache, &track, RowOpts { show_art: true, art_size: 44.0, subtitle: Some(subtitle), show_more: false, show_like: false, ..RowOpts::default() }, &app.store, &app.engine);
            if matches!(hit, RowHit::Play) { app.play_one(track, "stats"); }
        }
        if stats.top_tracks.is_empty() { widgets::empty_state(ui, &theme, "bar_chart", "No stats yet", "Play some music and your stats will appear here."); }
        ui.add_space(10.0);
        widgets::section_header(ui, &theme, "Top artists", None);
        for a in stats.top_artists.iter().take(8) {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&a.name).font(bold_font(14.0)).color(theme.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { ui.label(RichText::new(format!("{} plays", a.plays)).size(12.0).color(theme.text_dim)); });
            });
            ui.add_space(4.0);
        }
        ui.add_space(100.0);
    });
}

fn stat_card(ui: &mut egui::Ui, theme: &Theme, label: &str, value: &str, sub: &str) {
    theme.card().show(ui, |ui| {
        ui.label(RichText::new(label).size(12.0).color(theme.text_dim));
        ui.label(RichText::new(value).font(display_font(28.0)).color(theme.text));
        ui.label(RichText::new(sub).size(11.5).color(theme.text_dim));
    });
}

fn settings_screen(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    top_bar(app, ui, "Settings", false);
    egui::ScrollArea::vertical().id_salt("settings_scroll").auto_shrink([false,false]).show(ui, |ui| {
        let mut s = app.settings.clone();
        let mut changed = false;
        let mut action: Option<SettingsAction> = None;

        settings_section(ui, &theme, "Appearance");
        app.theme.card().show(ui, |ui| {
            ui.label(RichText::new("Theme").font(bold_font(14.5)).color(theme.text));
            ui.horizontal_wrapped(|ui| {
                for (label, value) in [("Dark","dark"),("Light","light"),("AMOLED","amoled")] {
                    if widgets::chip(ui, &theme, label, s.theme == value).clicked() { s.theme = value.into(); changed = true; }
                }
            });
            ui.add_space(6.0);
            if ui.checkbox(&mut s.dynamic_colors, "Dynamic colors from artwork").changed() { changed = true; }
            ui.horizontal(|ui| { ui.label(RichText::new("Font scale").color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.font_scale, 0.85..=1.35).step_by(0.05)).changed() { changed = true; } });
        });
        ui.add_space(10.0);

        settings_section(ui, &theme, "Accounts");
        app.theme.card().show(ui, |ui| {
            ui.label(RichText::new("YouTube Music").font(bold_font(14.5)).color(theme.text));
            let active = app.accounts.active_id.clone();
            let accounts = app.accounts.accounts.clone();
            for account in &accounts {
                let is_active = active.as_deref() == Some(account.id.as_str());
                ui.horizontal(|ui| {
                    let label = if is_active { format!("● {}", account.name) } else { account.name.clone() };
                    ui.label(RichText::new(label).color(if is_active { theme.accent } else { theme.text }));
                    if !is_active && ui.small_button("Use").clicked() { action = Some(SettingsAction::SwitchAccount(account.id.clone())); }
                    if ui.small_button("Remove").clicked() { action = Some(SettingsAction::RemoveAccount(account.id.clone())); }
                });
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if widgets::accent_button(ui, &theme, "person_add", "Sign in (WebView)").clicked() { action = Some(SettingsAction::LoginWebView); }
                if widgets::soft_button(ui, &theme, "cookie", "Paste cookie").clicked() { action = Some(SettingsAction::AddCookie); }
            });
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("Cookie is stored locally and used only for your own YouTube Music account.").size(11.5).color(theme.text_dim)).wrap());
        });
        ui.add_space(10.0);

        settings_section(ui, &theme, "Playback & audio");
        app.theme.card().show(ui, |ui| {
            if ui.checkbox(&mut s.normalize_loudness, "Normalize loudness").changed() { changed = true; }
            ui.horizontal(|ui| { ui.label(RichText::new("Target LUFS").color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.normalization_target_lufs, -24.0..=-6.0).step_by(0.5)).changed() { changed = true; } });
            ui.horizontal(|ui| { ui.label(RichText::new("Speed").color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.speed, 0.5..=2.0).step_by(0.05)).changed() { changed = true; } });
            ui.horizontal(|ui| { ui.label(RichText::new("Pitch (semitones)").color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.pitch_semitones, -6.0..=6.0).step_by(0.5)).changed() { changed = true; } });
            if ui.checkbox(&mut s.eq_enabled, "Equalizer").changed() { changed = true; }
            ui.horizontal(|ui| { ui.label(RichText::new("Bass boost").color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.bass_boost, 0.0..=100.0).step_by(1.0)).changed() { changed = true; } });
            if ui.small_button("Apply audio settings").clicked() { app.engine.apply_audio_settings(); app.toast("Audio settings applied"); }
        });
        ui.add_space(10.0);

        settings_section(ui, &theme, "Lyrics");
        app.theme.card().show(ui, |ui| {
            if ui.checkbox(&mut s.lyrics_translate, "Translate lyrics").changed() { changed = true; }
            if ui.checkbox(&mut s.lyrics_romanize, "Romanize lyrics").changed() { changed = true; }
            ui.horizontal(|ui| { ui.label(RichText::new("Target language").color(theme.text_dim)); if ui.text_edit_singleline(&mut s.lyrics_target_lang).changed() { changed = true; } });
            ui.add_space(6.0);
            ui.label(RichText::new("Providers (priority order, top = first)").font(bold_font(13.5)).color(theme.text));
            ui.label(RichText::new("Use arrows to reorder. Tap name to enable/disable.").size(11.5).color(theme.text_dim));
            ui.add_space(4.0);
            let mut order: Vec<_> = provider_order(&s.lyrics_order);
            let mut move_up: Option<usize> = None;
            let mut move_down: Option<usize> = None;
            for (idx, provider) in order.iter().copied().enumerate() {
                let enabled = !provider_off(provider, &s.lyrics_off);
                ui.horizontal(|ui| {
                    if ui.small_button("▲").clicked() && idx > 0 { move_up = Some(idx); }
                    if ui.small_button("▼").clicked() && idx + 1 < order.len() { move_down = Some(idx); }
                    let label = format!("{}  {}", if enabled { "●" } else { "○" }, provider.label());
                    let color = if enabled { theme.text } else { theme.text_dim };
                    if ui.add(egui::Button::new(RichText::new(label).size(13.0).color(color)).frame(false)).clicked() {
                        let mut ids: Vec<String> = s.lyrics_off.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                        if enabled { if !ids.iter().any(|x| x==provider.id()) { ids.push(provider.id().to_string()); } }
                        else { ids.retain(|x| x != provider.id()); }
                        s.lyrics_off = ids.join(",");
                        changed = true;
                    }
                });
            }
            if let Some(i) = move_up { order.swap(i, i-1); s.lyrics_order = order.iter().map(|p| p.id()).collect::<Vec<_>>().join(","); changed = true; }
            if let Some(i) = move_down { order.swap(i, i+1); s.lyrics_order = order.iter().map(|p| p.id()).collect::<Vec<_>>().join(","); changed = true; }
            ui.add_space(4.0);
            if ui.small_button("Reset provider order/off").clicked() { s.lyrics_order.clear(); s.lyrics_off.clear(); changed = true; }
        });
        ui.add_space(10.0);

        settings_section(ui, &theme, "Scrobbling");
        app.theme.card().show(ui, |ui| {
            if ui.checkbox(&mut s.lastfm_enabled, "Enable Last.fm").changed() { changed = true; }
            ui.horizontal(|ui| { ui.label(RichText::new("API key").color(theme.text_dim)); if ui.text_edit_singleline(&mut s.lastfm_api_key).changed() { changed = true; } });
            ui.horizontal(|ui| { ui.label(RichText::new("API secret").color(theme.text_dim)); if ui.add(egui::TextEdit::singleline(&mut s.lastfm_api_secret).password(true)).changed() { changed = true; } });
            if ui.small_button("Connect Last.fm (browser)").clicked() { action = Some(SettingsAction::LastFmAuth); }
            if !s.lastfm_username.is_empty() { ui.label(RichText::new(format!("Connected as {}", s.lastfm_username)).size(12.0).color(theme.success)); }
            ui.add_space(6.0);
            if ui.checkbox(&mut s.listenbrainz_enabled, "Enable ListenBrainz").changed() { changed = true; }
            ui.horizontal(|ui| { ui.label(RichText::new("Token").color(theme.text_dim)); if ui.add(egui::TextEdit::singleline(&mut s.listenbrainz_token).password(true)).changed() { changed = true; } });
            if ui.small_button("Validate ListenBrainz token").clicked() { action = Some(SettingsAction::ListenBrainzValidate); }
            if !s.listenbrainz_username.is_empty() { ui.label(RichText::new(format!("Connected as {}", s.listenbrainz_username)).size(12.0).color(theme.success)); }
        });
        ui.add_space(10.0);

        settings_section(ui, &theme, "Discord & recognition");
        app.theme.card().show(ui, |ui| {
            if ui.checkbox(&mut s.discord_enabled, "Enable Discord bridge").changed() { changed = true; }
            ui.horizontal(|ui| { ui.label(RichText::new("Bridge URL").color(theme.text_dim)); if ui.text_edit_singleline(&mut s.discord_bridge_url).changed() { changed = true; } });
            ui.add_space(6.0);
            ui.horizontal(|ui| { ui.label(RichText::new("AudD token (recognition)").color(theme.text_dim)); if ui.add(egui::TextEdit::singleline(&mut s.audd_token).password(true)).changed() { changed = true; } });
        });
        ui.add_space(10.0);

        settings_section(ui, &theme, "About");
        app.theme.card().show(ui, |ui| {
            ui.label(RichText::new("PolarB").font(bold_font(16.0)).color(theme.text));
            ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(theme.text_dim));
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("Unofficial client. Uses your own YouTube Music account; not affiliated with Google/YouTube.").size(12.0).color(theme.text_dim)).wrap());
        });

        if changed {
            let rehome = s.yt_language != app.settings.yt_language || s.yt_region != app.settings.yt_region;
            let audio_changed = (s.speed - app.settings.speed).abs() > 0.001 || (s.pitch_semitones - app.settings.pitch_semitones).abs() > 0.001 || s.normalize_loudness != app.settings.normalize_loudness || (s.normalization_target_lufs - app.settings.normalization_target_lufs).abs() > 0.01 || s.eq_enabled != app.settings.eq_enabled || (s.bass_boost - app.settings.bass_boost).abs() > 0.01;
            app.settings = s;
            app.persist_settings();
            app.engine.apply_audio_settings();
            if rehome { app.home = None; app.home_for = None; }
            if audio_changed { /* applied */ }
        }

        match action {
            Some(SettingsAction::LoginWebView) => app.add_account_with_login(),
            Some(SettingsAction::AddCookie) => {
                if let Some(cookie) = platform::prompt_multiline("Paste cookie", "Paste the Cookie header from music.youtube.com", "") { app.add_account_cookie(cookie); }
            }
            Some(SettingsAction::SwitchAccount(id)) => app.switch_account(Some(id)),
            Some(SettingsAction::RemoveAccount(id)) => app.remove_account(&id),
            Some(SettingsAction::LastFmAuth) => {
                let key = app.settings.lastfm_api_key.clone();
                let secret = app.settings.lastfm_api_secret.clone();
                if key.trim().is_empty() || secret.trim().is_empty() { app.toast_error("Set Last.fm API key and secret first"); }
                else { app.fm_busy = true; app.engine.submit(crate::engine::Job::LastFmToken { api_key: key }); app.toast("Opening Last.fm authorization…"); }
            }
            Some(SettingsAction::ListenBrainzValidate) => {
                let token = app.settings.listenbrainz_token.clone();
                if token.trim().is_empty() { app.toast_error("Paste a ListenBrainz token first"); }
                else { app.lb_busy = true; app.engine.submit(crate::engine::Job::ListenBrainzValidate { token }); }
            }
            None => {}
        }
        ui.add_space(100.0);
    });
}

enum SettingsAction { LoginWebView, AddCookie, SwitchAccount(String), RemoveAccount(String), LastFmAuth, ListenBrainzValidate }

fn settings_section(ui: &mut egui::Ui, theme: &Theme, title: &str) {
    ui.label(RichText::new(title).font(bold_font(13.0)).color(theme.text_dim));
    ui.add_space(6.0);
}

fn bottom_nav(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    egui::Frame::new().fill(theme.alpha(theme.surface, 235)).corner_radius(28).inner_margin(Margin::symmetric(10, 8)).stroke(Stroke::new(1.0, theme.border)).show(ui, |ui| {
        ui.columns(5, |cols| {
            let tabs = [(Tab::Home,"home","Home"),(Tab::Search,"search","Search"),(Tab::Library,"library_music","Library"),(Tab::Stats,"bar_chart","Stats"),(Tab::Settings,"settings","Settings")];
            for (i, (tab, icon, label)) in tabs.into_iter().enumerate() {
                let selected = app.detail.is_none() && app.tab == tab;
                let col = &mut cols[i];
                col.vertical_centered(|ui| {
                    let color = if selected { theme.accent } else { theme.text_dim };
                    let resp = ui.add(egui::Button::new(RichText::new(icon_text(icon)).font(theme::icon_font(22.0)).color(color)).frame(false));
                    ui.label(RichText::new(label).size(10.5).color(color));
                    if resp.clicked() { app.tab = tab; app.detail = None; }
                });
            }
        });
    });
}

fn mini_player(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let Some(track) = app.current_track() else { return; };
    let theme = app.theme;
    let phase = app.playback_phase();
    let playing = matches!(phase, Phase::Playing) || (app.poll.playing && !app.poll.buffering);
    let progress = if app.poll.duration_ms > 0 { (app.poll.position_ms as f32 / app.poll.duration_ms as f32).clamp(0.0, 1.0) } else { 0.0 };

    let frame = egui::Frame::new().fill(theme.alpha(theme.surface_hi, 245)).corner_radius(22).inner_margin(Margin::symmetric(10, 8)).stroke(Stroke::new(1.0, theme.border));
    let resp = frame.show(ui, |ui| {
        ui.horizontal(|ui| {
            let (art, _) = widgets::artwork(ui, &theme, &mut app.art_cache, track.artwork_url(), 52.0, 14.0, &app.store, &app.engine, true);
            let open = art.clicked();
            let mut title_clicked = false;
            ui.vertical(|ui| {
                let t = ui.add(egui::Label::new(RichText::new(&track.title).font(bold_font(14.0)).color(theme.text)).truncate().sense(Sense::click()));
                title_clicked = t.clicked();
                let artist_resp = ui.add(egui::Label::new(RichText::new(&track.artist).size(12.0).color(theme.text_dim)).truncate().sense(Sense::click()));
                if artist_resp.clicked() { app.open_artist_for(&track.artist, track.artist_id.as_deref()); }
            });
            let _open2 = open || title_clicked;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_button(ui, &theme, "skip_next", 24.0, theme.text).clicked() { app.engine.next(true); }
                let icon = if playing { "pause" } else { "play_arrow" };
                if widgets::icon_button(ui, &theme, icon, 28.0, theme.accent).clicked() { app.engine.toggle_play(); }
            });

        });
        // progress line
        let rect = ui.max_rect();
        let y = rect.bottom() - 2.0;
        let line = egui::Rect::from_min_max(egui::pos2(rect.left()+10.0, y), egui::pos2(rect.right()-10.0, y+2.0));
        ui.painter().rect_filled(line, 2.0, theme.alpha(theme.text_dim, 35));
        let fill = egui::Rect::from_min_max(line.min, egui::pos2(line.left() + line.width()*progress, line.bottom()));
        ui.painter().rect_filled(fill, 2.0, theme.accent);
    });
    // open player when tapping body (except controls handled above) - cheap: tap top area
    let body = resp.response.interact(Sense::click());
    if body.clicked() { app.player_visible = true; }
}

fn now_playing(app: &mut PolarBApp, ui: &mut egui::Ui, screen: egui::Rect) {
    let Some(track) = app.current_track() else { app.player_visible = false; return; };
    let theme = app.theme;
    let insets = app.insets;
    let safe = egui::Rect::from_min_max(screen.min + Vec2::new(insets[0]+12.0, insets[1]+8.0), screen.max - Vec2::new(insets[2]+12.0, insets[3]+10.0));
    ui.painter().rect_filled(screen, 0.0, theme.alpha(theme.bg, 252));

    ui.scope_builder(egui::UiBuilder::new().max_rect(safe), |ui| {
        ui.horizontal(|ui| {
            if widgets::icon_button(ui, &theme, "keyboard_arrow_down", 26.0, theme.text).clicked() { app.player_visible = false; }
            ui.vertical(|ui| {
                ui.label(RichText::new("Now playing").font(bold_font(13.0)).color(theme.text_dim));
                ui.label(RichText::new(&track.album.clone().unwrap_or_else(|| "PolarB".into())).size(12.0).color(theme.text_dim).italics());
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_button(ui, &theme, "more_vert", 22.0, theme.text).clicked() { app.track_menu = Some(track.clone()); app.track_menu_from_playlist = None; }
            });
        });
        ui.add_space(8.0);

        let art_size = (safe.width().min(safe.height() * 0.42)).clamp(180.0, 360.0);
        match app.np_view {
            NpView::Art => {
                ui.vertical_centered(|ui| {
                    widgets::artwork(ui, &theme, &mut app.art_cache, track.artwork_url(), art_size, 28.0, &app.store, &app.engine, false);
                });
            }
            NpView::Lyrics => { lyrics_panel(app, ui, art_size); }
            NpView::Queue => { queue_panel(app, ui, art_size); }
            NpView::Audio => { audio_panel(app, ui, art_size); }
        }
        ui.add_space(10.0);

        // title / artist
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(&track.title).font(bold_font(22.0)).color(theme.text)).truncate());
                let artist_resp = ui.add(egui::Label::new(RichText::new(&track.artist).font(bold_font(14.5)).color(theme.accent)).truncate().sense(Sense::click()));
                if artist_resp.clicked() { app.open_artist_for(&track.artist, track.artist_id.as_deref()); }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let liked = app.is_liked(&track);
                let icon = if liked { "favorite" } else { "favorite_border" };
                let color = if liked { theme.accent } else { theme.text_dim };
                if widgets::icon_button(ui, &theme, icon, 24.0, color).clicked() { let t = track.clone(); app.toggle_like(&t); }
            });
        });
        ui.add_space(6.0);

        // seek
        let dur = app.poll.duration_ms.max(track.duration as u64 * 1000);
        let pos = app.seek_drag.unwrap_or(app.poll.position_ms).min(dur.max(1));
        let mut slider = pos as f64;
        let slider_resp = ui.add(egui::Slider::new(&mut slider, 0.0..=(dur.max(1) as f64)).show_value(false).trailing_fill(true));
        if slider_resp.dragged() || slider_resp.changed() { app.seek_drag = Some(slider as u64); }
        if slider_resp.drag_stopped() { let seek = app.seek_drag.take().unwrap_or(slider as u64); app.engine.seek(seek); }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format_duration(pos / 1000)).size(11.5).color(theme.text_dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { ui.label(RichText::new(format_duration(dur / 1000)).size(11.5).color(theme.text_dim)); });
        });
        ui.add_space(6.0);

        // controls
        ui.horizontal(|ui| {
            ui.columns(5, |cols| {
                let playing = matches!(app.playback_phase(), Phase::Playing) || (app.poll.playing && !app.poll.buffering);
                let pb = app.engine.playback.lock().unwrap();
                let shuffle = pb.shuffle;
                let repeat = pb.repeat;
                drop(pb);
                cols[0].vertical_centered(|ui| { let c = if shuffle { theme.accent } else { theme.text_dim }; if widgets::icon_button(ui, &theme, "shuffle", 22.0, c).clicked() { app.engine.toggle_shuffle(); } });
                cols[1].vertical_centered(|ui| { if widgets::icon_button(ui, &theme, "skip_previous", 30.0, theme.text).clicked() { app.engine.previous(); } });
                cols[2].vertical_centered(|ui| { let icon = if playing { "pause" } else { "play_arrow" }; if widgets::round_button(ui, &theme, icon, 32.0, 68.0, true).clicked() { app.engine.toggle_play(); } });
                cols[3].vertical_centered(|ui| { if widgets::icon_button(ui, &theme, "skip_next", 30.0, theme.text).clicked() { app.engine.next(true); } });
                cols[4].vertical_centered(|ui| { let (icon, c) = match repeat { RepeatMode::Off => ("repeat", theme.text_dim), RepeatMode::All => ("repeat", theme.accent), RepeatMode::One => ("repeat_one", theme.accent) }; if widgets::icon_button(ui, &theme, icon, 22.0, c).clicked() { app.engine.cycle_repeat(); } });
            });
        });
        ui.add_space(8.0);

        // tabs
        ui.horizontal_wrapped(|ui| {
            for (view, label, icon) in [(NpView::Art,"Art","image"),(NpView::Lyrics,"Lyrics","lyrics"),(NpView::Queue,"Queue","queue_music"),(NpView::Audio,"Audio","tune")] {
                let selected = app.np_view == view;
                let text = format!("{} {label}", icon_text(icon));
                let resp = ui.add(egui::Button::new(RichText::new(text).size(12.5).color(if selected { theme.on_accent() } else { theme.text })).fill(if selected { theme.accent } else { theme.surface_hi }).stroke(if selected { Stroke::NONE } else { Stroke::new(1.0, theme.border) }).corner_radius(99));
                if resp.clicked() { app.np_view = view; }
            }
        });
    });
}

fn lyrics_panel(app: &mut PolarBApp, ui: &mut egui::Ui, height: f32) {
    let theme = app.theme;
    let key = app.current_track().map(|t| t.key);
    egui::Frame::new().fill(theme.alpha(theme.surface, 180)).corner_radius(20).inner_margin(Margin::same(12)).stroke(Stroke::new(1.0, theme.border)).show(ui, |ui| {
        ui.set_min_height(height);
        ui.set_max_height(height);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Lyrics").font(bold_font(15.0)).color(theme.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::soft_button(ui, &theme, "refresh", "Refresh").clicked() { app.refetch_lyrics(); }
            });
        });
        if app.lyrics.loading { ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("Finding lyrics…").color(theme.text_dim)); }); return; }
        if let Some(err) = app.lyrics.error.clone() { ui.colored_label(theme.danger, err); return; }
        let Some(doc) = app.lyrics.doc.clone() else {
            let msg = if app.lyrics.none { "No lyrics found for this track." } else { "Lyrics will appear here." };
            widgets::empty_state(ui, &theme, "lyrics", "Lyrics", msg);
            return;
        };
        ui.label(RichText::new(format!("Source: {}", doc.source)).size(11.0).color(theme.text_dim));
        ui.add_space(4.0);
        let pos = app.poll.position_ms as i64;
        let active_idx = active_lyric_index(&doc, pos);
        egui::ScrollArea::vertical().id_salt(("lyrics_scroll", key.clone().unwrap_or_default())).auto_shrink([false,false]).max_height(height - 52.0).show(ui, |ui| {
            for (idx, line) in doc.lines.iter().enumerate() {
                let active = active_idx == Some(idx);
                let color = if active { theme.text } else { theme.text_dim };
                let size = if active { 18.0 } else { 14.5 };
                if !line.words.is_empty() && line.words.iter().any(|w| w.start_ms.is_some()) {
                    // karaoke word-by-word
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for w in &line.words {
                            let sung = w.start_ms.map(|s| pos >= s as i64).unwrap_or(active);
                            let wc = if sung && (active || doc.has_word_timing()) { theme.accent } else { color };
                            let mut rt = RichText::new(&w.text).size(size).color(wc);
                            if active && sung { rt = rt.strong(); }
                            ui.label(rt);
                        }
                    });
                } else {
                    let mut rt = RichText::new(&line.text).size(size).color(color);
                    if active { rt = rt.strong(); }
                    ui.label(rt);
                }
                if let Some(t) = line.translation.as_ref().filter(|s| !s.is_empty()) {
                    ui.label(RichText::new(t).size(12.5).color(theme.alpha(theme.accent2, 220)).italics());
                }
                if let Some(r) = line.romanization.as_ref().filter(|s| !s.is_empty()) {
                    ui.label(RichText::new(r).size(11.5).color(theme.text_dim));
                }
                ui.add_space(6.0);
            }
        });
    });
}

fn active_lyric_index(doc: &polarb_core::model::LyricsDoc, pos_ms: i64) -> Option<usize> {
    if !doc.synced { return None; }
    let mut active = None;
    for (idx, line) in doc.lines.iter().enumerate() {
        let Some(start) = line.time_ms else { continue; };
        if pos_ms >= start as i64 { active = Some(idx); } else { break; }
    }
    active
}

fn queue_panel(app: &mut PolarBApp, ui: &mut egui::Ui, height: f32) {
    let theme = app.theme;
    let pb = app.engine.playback.lock().unwrap();
    let queue = pb.queue.clone();
    let current = pb.index;
    drop(pb);
    egui::Frame::new().fill(theme.alpha(theme.surface, 180)).corner_radius(20).inner_margin(Margin::same(12)).stroke(Stroke::new(1.0, theme.border)).show(ui, |ui| {
        ui.set_min_height(height);
        ui.set_max_height(height);
        ui.horizontal(|ui| { ui.label(RichText::new("Queue").font(bold_font(15.0)).color(theme.text)); ui.with_layout(Layout::right_to_left(Align::Center), |ui| { ui.label(RichText::new(format!("{} tracks", queue.len())).size(12.0).color(theme.text_dim)); }); });
        ui.add_space(6.0);
        egui::ScrollArea::vertical().id_salt("queue_scroll").auto_shrink([false,false]).max_height(height - 40.0).show(ui, |ui| {
            for (idx, track) in queue.iter().enumerate() {
                let hit = widgets::track_row(ui, &theme, &mut app.art_cache, track, RowOpts { show_art: true, art_size: 42.0, index: Some(idx + 1), current: idx == current, show_more: false, show_like: false, trailing: Some(&widgets::duration_label(track)), ..RowOpts::default() }, &app.store, &app.engine);
                if matches!(hit, RowHit::Play) { app.engine.jump_to_index(idx, true); }
            }
            if queue.is_empty() { widgets::empty_state(ui, &theme, "queue_music", "Queue is empty", "Play a song to start a queue."); }
        });
    });
}

fn audio_panel(app: &mut PolarBApp, ui: &mut egui::Ui, height: f32) {
    let theme = app.theme;
    let mut s = app.settings.clone();
    let mut changed = false;
    egui::Frame::new().fill(theme.alpha(theme.surface, 180)).corner_radius(20).inner_margin(Margin::same(12)).stroke(Stroke::new(1.0, theme.border)).show(ui, |ui| {
        ui.set_min_height(height);
        ui.label(RichText::new("Audio").font(bold_font(15.0)).color(theme.text));
        ui.add_space(6.0);
        egui::ScrollArea::vertical().id_salt("audio_scroll").auto_shrink([false,false]).max_height(height - 40.0).show(ui, |ui| {
            if ui.checkbox(&mut s.normalize_loudness, "Normalize loudness").changed() { changed = true; }
            ui.horizontal(|ui| { ui.label(RichText::new("Target LUFS").color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.normalization_target_lufs, -24.0..=-6.0)).changed() { changed = true; } });
            ui.horizontal(|ui| { ui.label(RichText::new("Speed").color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.speed, 0.5..=2.0).step_by(0.05)).changed() { changed = true; } });
            ui.horizontal(|ui| { ui.label(RichText::new("Pitch").color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.pitch_semitones, -6.0..=6.0).step_by(0.5)).changed() { changed = true; } });
            ui.horizontal(|ui| { ui.label(RichText::new("Bass boost").color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.bass_boost, 0.0..=100.0)).changed() { changed = true; } });
            if ui.checkbox(&mut s.eq_enabled, "EQ enabled").changed() { changed = true; }
            if s.eq_enabled {
                let labels = ["60","150","400","1k","2.4k","6k","15k","?","?","?"];
                for i in 0..10.min(s.eq_bands.len()) {
                    let label = labels.get(i).copied().unwrap_or("band");
                    ui.horizontal(|ui| { ui.label(RichText::new(label).color(theme.text_dim)); if ui.add(egui::Slider::new(&mut s.eq_bands[i], -1200.0..=1200.0)).changed() { changed = true; } });
                }
            }
            if widgets::accent_button(ui, &theme, "check", "Apply").clicked() { app.persist_settings(); app.engine.apply_audio_settings(); app.toast("Audio settings applied"); }
            if changed { app.settings = s; app.persist_settings(); app.engine.apply_audio_settings(); }
        });
    });
}

fn track_menu(app: &mut PolarBApp, ui: &mut egui::Ui, screen: egui::Rect) {
    let Some(track) = app.track_menu.clone() else { return; };
    let theme = app.theme;
    // backdrop
    let backdrop = ui.allocate_rect(screen, Sense::click());
    ui.painter().rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(0,0,0,120));
    if backdrop.clicked() { app.track_menu = None; return; }

    let w = (screen.width() - 24.0).min(420.0);
    let h = 340.0;
    let rect = egui::Rect::from_center_size(screen.center() + Vec2::new(0.0, screen.height()*0.12), Vec2::new(w, h));
    ui.painter().rect_filled(rect, 28.0, theme.surface);
    ui.painter().rect_stroke(rect, 28.0, Stroke::new(1.0, theme.border), StrokeKind::Inside);
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(16.0)), |ui| {
        ui.horizontal(|ui| {
            widgets::artwork(ui, &theme, &mut app.art_cache, track.artwork_url(), 56.0, 14.0, &app.store, &app.engine, false);
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(&track.title).font(bold_font(15.0)).color(theme.text)).truncate());
                let resp = ui.add(egui::Label::new(RichText::new(&track.artist).size(12.5).color(theme.accent)).truncate().sense(Sense::click()));
                if resp.clicked() { let name = track.artist.clone(); let id = track.artist_id.clone(); app.track_menu = None; app.open_artist_for(&name, id.as_deref()); }
            });
        });
        ui.add_space(10.0);
        if widgets::soft_button(ui, &theme, "play_arrow", "Play now").clicked() { app.play_one(track.clone(), "menu"); app.track_menu = None; }
        ui.add_space(6.0);
        if widgets::soft_button(ui, &theme, "queue_music", "Add to queue").clicked() { app.engine.add_to_queue(track.clone()); app.toast("Added to queue"); app.track_menu = None; }
        ui.add_space(6.0);
        if widgets::soft_button(ui, &theme, "playlist_play", "Play next").clicked() { app.engine.play_next(track.clone()); app.toast("Will play next"); app.track_menu = None; }
        ui.add_space(6.0);
        let liked = app.is_liked(&track);
        let like_label = if liked { "Unlike" } else { "Like" };
        if widgets::soft_button(ui, &theme, if liked { "favorite" } else { "favorite_border" }, like_label).clicked() { app.toggle_like(&track); app.track_menu = None; }
        ui.add_space(6.0);
        if widgets::soft_button(ui, &theme, "playlist_add", "Add to playlist").clicked() { let t = track.clone(); app.track_menu = None; app.add_to_playlist_flow(t); }
        if let Some(pid) = app.track_menu_from_playlist.clone() {
            ui.add_space(6.0);
            if widgets::soft_button(ui, &theme, "remove_circle", "Remove from playlist").clicked() { app.remove_from_playlist(&pid, &track.key); app.track_menu = None; }
        }
        ui.add_space(6.0);
        if track.artist_id.is_some() || !track.artist.trim().is_empty() {
            if widgets::soft_button(ui, &theme, "person", "Go to artist").clicked() { let name = track.artist.clone(); let id = track.artist_id.clone(); app.track_menu = None; app.open_artist_for(&name, id.as_deref()); }
        }
    });
}

fn toasts(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    let now = ui.input(|i| i.time);
    let mut y = ui.max_rect().bottom() - app.insets[3] - 90.0;
    for toast in app.toasts.iter().rev() {
        let age = (now - toast.created) as f32;
        let alpha = ((3.8 - age) / 0.5).clamp(0.0, 1.0);
        let bg = if toast.error { theme.alpha(theme.danger, (220.0*alpha) as u8) } else { theme.alpha(theme.surface_hi, (240.0*alpha) as u8) };
        let fg = if toast.error { Color32::WHITE } else { theme.text };
        let galley = ui.painter().layout_no_wrap(toast.text.clone(), FontId::proportional(13.0), fg);
        let size = galley.size() + Vec2::new(28.0, 16.0);
        let rect = egui::Rect::from_center_size(egui::pos2(ui.max_rect().center().x, y), size);
        ui.painter().rect_filled(rect, 18.0, bg);
        ui.painter().galley(rect.center() - galley.size()/2.0, galley, fg);
        y -= size.y + 8.0;
        if y < ui.max_rect().top() + 80.0 { break; }
    }
}

fn onboarding(app: &mut PolarBApp, ui: &mut egui::Ui) {
    let theme = app.theme;
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0.0, theme.bg);
    let center = rect.center();
    let panel = egui::Rect::from_center_size(center, Vec2::new((rect.width()-40.0).min(420.0), 420.0));
    ui.painter().rect_filled(panel, 30.0, theme.surface);
    ui.painter().rect_stroke(panel, 30.0, Stroke::new(1.0, theme.border), StrokeKind::Inside);
    ui.scope_builder(egui::UiBuilder::new().max_rect(panel.shrink(24.0)), |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(10.0);
            ui.label(RichText::new("☁").font(FontId::proportional(54.0)));
            ui.label(RichText::new("PolarB").font(display_font(34.0)).color(theme.text));
            ui.label(RichText::new("Your music. Yours.").size(14.0).color(theme.text_dim));
            ui.add_space(20.0);
            let (title, body) = match app.onboarding_page {
                0 => ("Local + YouTube Music", "Play device audio and stream from YouTube Music in one player."),
                1 => ("Lyrics that sing along", "Word-by-word synced lyrics from multiple providers, with translation and romanization."),
                _ => ("Private by default", "Your account cookie and tokens stay on your device. Stats are local."),
            };
            ui.label(RichText::new(title).font(bold_font(20.0)).color(theme.text));
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(body).size(14.0).color(theme.text_dim)).wrap());
            ui.add_space(30.0);
            ui.horizontal(|ui| {
                if app.onboarding_page > 0 {
                    if widgets::soft_button(ui, &theme, "", "Back").clicked() { app.onboarding_page -= 1; }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let next = if app.onboarding_page >= 2 { "Get started" } else { "Next" };
                    if widgets::accent_button(ui, &theme, "", next).clicked() {
                        if app.onboarding_page >= 2 { app.settings.onboarding_done = true; app.show_onboarding = false; app.persist_settings(); }
                        else { app.onboarding_page += 1; }
                    }
                });
            });
        });
    });
}
