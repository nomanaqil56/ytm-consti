//! Now-playing overlay: pure black constellation visual experience (Stage 1 album intro
//! -> Stage 2 word-synced constellation lyrics) in the standard Now Playing window and
//! fullscreen audio view, plus fullscreen video playback controls.

use std::time::{Duration, Instant};

use egui::{Color32, Rect, Sense, Ui, pos2, vec2};

use super::widgets::{self, icon_button, menu_divider, named, text_at};
use super::{Action, App, Sleep, karaoke};
use crate::lyrics::{Lyrics, SyncKind};
use crate::theme::{self, icon};

/// A video's glow: its colours now, where they're easing to, and its picture.
pub(super) struct Glow {
    #[allow(dead_code)]
    current: Vec<[f32; 3]>,
    #[allow(dead_code)]
    target: Vec<[f32; 3]>,
    #[allow(dead_code)]
    tex: egui::TextureHandle,
}

/// Now playing's layer. The player bar keeps its own layer just above it while it's up.
pub fn layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, egui::Id::unique("now-playing"))
}

pub fn overlay(app: &mut App, ctx: &egui::Context, now: f64) {
    // A spring's overshoot isn't for this: past its place it would leave a gap at the bottom.
    let t = theme::anim_bool_timed(ctx, "np-open", app.np_open && app.current().is_some(), app.look().app.np_open_secs).min(1.0);
    if t <= 0.001 {
        // Closed: nothing to decode for. It picks up from the music's place when opened.
        app.constellation.reset();
        app.drop_cover_clip(now);
        if app.video.take().is_some() {
            app.video_frame = None;
            app.glow = None;
            app.restore_art();
        }
        return;
    }
    let screen = ctx.content_rect();
    // One sheet the size of the window, coming up from its bottom edge. The player bar
    // stays over it (on its own layer, above this one), so it slides up behind the bar,
    // and around a floating bar it shows the whole way.
    let sheet = screen.translate(vec2(0.0, screen.height() * (1.0 - t)));
    // Its content, where it sits once the sheet is up: above the bar, moving with the sheet.
    let content_h = if app.fullscreen { screen.height() } else { screen.height() - app.bar_height() };
    let rect = Rect::from_min_size(sheet.min, vec2(sheet.width(), content_h));
    let video_only = app.fullscreen && app.video_full;
    let video_only = video_only.then(|| app.shown_video().cloned()).flatten();
    egui::Area::new(layer().id)
        .order(layer().order)
        .fixed_pos(sheet.min)
        // While it's moving, the pointer stays with what's under it, so a click doesn't
        // flash the hand of whatever slides past.
        .interactable(t >= 1.0)
        .show(ctx, |ui| {
            let shown = sheet.intersect(screen);
            ui.set_clip_rect(shown.intersect(ui.clip_rect()));
            // A soft shadow over the page it's covering, so its top edge isn't a hard cut.
            // Once it's all the way up that's above the window.
            if !app.fullscreen && t < 1.0 {
                let band = Rect::from_min_max(pos2(sheet.left(), sheet.top() - 28.0), pos2(sheet.right(), sheet.top()));
                super::shell::vgradient(&ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(screen), band, Color32::TRANSPARENT, theme::shade(0.3));
            }
            // Swallow input so the page underneath doesn't react.
            let sheet_id = ui.allocate_rect(shown, Sense::click_and_drag()).id;
            if let Some(video) = &video_only {
                app.constellation.reset();
                video_fullscreen(app, ui, rect, video, now);
                return;
            }
            if app.fullscreen {
                let top = Rect::from_min_size(rect.min, vec2(rect.width(), super::titlebar::HEIGHT));
                let strip = ui.interact(top, egui::Id::unique("np-full-top"), Sense::CLICK);
                if strip.double_clicked() {
                    app.set_fullscreen(ctx, false);
                } else if strip.is_pointer_button_down_on() && ui.input(|i| i.pointer.is_decidedly_dragging()) {
                    app.set_fullscreen(ctx, false);
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            } else {
                // Standard Now Playing window: preserve window dragging and pure #000000 under the bar.
                let top = Rect::from_min_size(rect.min, vec2(rect.width(), super::titlebar::HEIGHT));
                super::titlebar::drag_area(ui, top, "now-playing");
                ui.painter().rect_filled(shown, 0.0, Color32::BLACK);
            }

            if app.video.take().is_some() {
                app.video_frame = None;
                app.glow = None;
                app.restore_art();
            }

            super::nowplaying_constellation::show(app, ui, rect, now);

            if !app.fullscreen
                && let Some(track) = app.current().cloned()
            {
                let heard = app.playing_track().cloned().unwrap_or(track);
                let lyrics_menu = !app.no_lyrics();
                let header_rect = Rect::from_min_size(
                    pos2(rect.left() + 32.0, rect.top() + f32::from(super::titlebar::top_margin(20, 44.0))),
                    vec2((rect.width() - 64.0).max(0.0), 44.0),
                );
                constellation_header(app, ui, header_rect, &heard, lyrics_menu);
            }

            if t >= 1.0 {
                super::bar_swipe::swipe(app, ctx, rect, "now-playing", Some(sheet_id));
            }
        });
}

fn constellation_header(app: &mut App, ui: &mut Ui, header: Rect, heard: &crate::model::Track, lyrics_menu: bool) {
    if super::titlebar::notch_shown(ui.ctx()) {
        if app.np_open {
            constellation_notch_header(app, ui, heard, lyrics_menu);
        }
        return;
    }
    let mut hui = ui.new_child(egui::UiBuilder::new().scope_id(egui::Id::unique("np-header")).max_rect(header).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let gap = super::titlebar::left_gap(hui.ctx(), hui.max_rect(), 0.0);
    if gap > 0.0 {
        hui.add_space(gap);
    }
    if icon_button(&mut hui, icon::CHEVRON_DOWN, 22.0, crate::tr!("ui-close-now-playing"), false).clicked() {
        app.np_open = false;
    }
    hui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_space(super::titlebar::right_gap(ui.ctx(), ui.max_rect(), 0.0));
        options_menu(app, ui, heard, lyrics_menu, false);
    });
}

fn constellation_notch_header(app: &mut App, ui: &mut Ui, heard: &crate::model::Track, lyrics_menu: bool) {
    use super::titlebar::{NOTCH_BUTTON, Side, notch_button, notch_ui};
    if ui.is_sizing_pass() {
        return;
    }
    if let Some(mut n) = notch_ui(ui, Side::Start, NOTCH_BUTTON.x)
        && notch_button(&mut n, icon::CHEVRON_DOWN, 16.0, crate::tr!("ui-close-now-playing"), false).clicked()
    {
        app.np_open = false;
    }
    if let Some(mut n) = notch_ui(ui, Side::End, NOTCH_BUTTON.x) {
        options_menu(app, &mut n, heard, lyrics_menu, true);
    }
}

/// Since when the pointer has been still over full screen's cover.
fn cover_still_id() -> egui::Id {
    egui::Id::unique("np-cover-still-since")
}

/// Back to showing full screen's cover player, as if the pointer had just moved.
pub(super) fn wake_cover_player(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<f64>(cover_still_id()));
}

/// Since when the pointer has been still over the full-screen video.
fn still_since_id() -> egui::Id {
    egui::Id::unique("video-full-still-since")
}

/// Going into the video's full screen: its controls come up at first.
pub(super) fn wake_video_controls(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<f64>(still_since_id()));
}

/// How far into `track` it's playing, a seek being dragged counted, and its length, in seconds.
fn song_times(app: &App, track: &crate::model::Track) -> (f32, f32) {
    let status = app.audio.status.clone();
    let total = status.duration().map(|d| d.as_secs_f32()).or(track.duration.map(|d| d as f32)).unwrap_or(0.0);
    (app.seek_drag.unwrap_or(status.position_smooth().as_secs_f32()).min(total.max(0.0)), total)
}

/// A seek bar on dark, its line through the middle of `hit`, filled in `fill`, thickening
/// with a knob and the time under the pointer above it while pointed at or dragged.
fn seek_line(app: &mut App, ui: &mut Ui, hit: Rect, id: egui::Id, (pos, total): (f32, f32), fill: Color32) -> egui::Response {
    let line_y = hit.center().y;
    let seek = ui.interact(hit, id, Sense::click_and_drag());
    let seek = if total > 0.0 { seek.on_hover_cursor(egui::CursorIcon::PointingHand) } else { seek };
    seek.widget_info(|| egui::WidgetInfo::slider(total > 0.0, pos as f64, crate::tr!("ui-seek")));
    app.seek_wheel.hover(&seek);
    let lit = theme::anim_bool(ui.ctx(), id.with("h"), seek.hovered() || seek.dragged(), 0.15);
    let thick = 3.0 + 2.0 * lit;
    let track_r = Rect::from_center_size(pos2(hit.center().x, line_y), vec2(hit.width(), thick));
    ui.painter().rect_filled(track_r, thick / 2.0, theme::with_alpha(Color32::WHITE, 0.25));
    let frac = if total > 0.0 { pos / total } else { 0.0 };
    let filled = Rect::from_min_size(track_r.min, vec2(track_r.width() * frac, thick));
    ui.painter().rect_filled(filled, thick / 2.0, fill);
    super::ab_loop::paint_loop(app, ui, track_r, total, pos, thick / 2.0, Color32::WHITE);
    super::ab_loop::loop_menu(app, ui, &seek, track_r, total, pos);
    if lit > 0.0 && total > 0.0 {
        ui.painter().circle_filled(pos2(filled.right(), line_y), 6.5 * lit, fill);
        if let Some(p) = seek.hover_pos() {
            let t = ((p.x - track_r.left()) / track_r.width()).clamp(0.0, 1.0) * total;
            let g = widgets::time_galley(ui, &super::fmt_time(t as u32), theme::semibold(12.0), Color32::WHITE);
            let tip = widgets::keep_in_window(ui, Rect::from_center_size(pos2(p.x, line_y - 22.0), g.size() + vec2(12.0, 6.0)));
            ui.painter().rect_filled(tip, theme::menu_radius() as f32, theme::shade(0.75));
            ui.painter().galley(tip.min + vec2(6.0, 3.0), g, Color32::WHITE);
        }
    }
    if total > 0.0
        && let Some(p) = seek.interact_pointer_pos()
    {
        let t = ((p.x - track_r.left()) / track_r.width()).clamp(0.0, 1.0) * total;
        // Dragged with the left button: a right-click held or moved a little is the menu's.
        if seek.dragged_by(egui::PointerButton::Primary) {
            app.seek_drag = Some(t);
        }
        if seek.drag_stopped_by(egui::PointerButton::Primary) || seek.clicked() {
            app.seek_drag = None;
            app.actions.push(Action::Seek(t));
        }
    }
    seek
}

/// Full screen with just the video, on black, as on YouTube: the song's title and the
/// controls come up while the pointer moves, and go, the pointer with them, once it has
/// been still a moment away from them. A click plays or pauses, a double-click leaves.
fn video_fullscreen(app: &mut App, ui: &mut Ui, rect: Rect, track: &crate::model::Track, now: f64) {
    let ctx = ui.ctx().clone();
    ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
    let frame = video_frame(app, &ctx, track);
    let (w, h) = frame.as_ref().map_or((16.0, 9.0), |t| (t.size()[0] as f32, t.size()[1] as f32));
    // Not while typing: into the command palette, say.
    if !ctx.egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::Z) && !i.modifiers.any()) {
        set_video_fill(app, !app.video_fill);
    }
    // Filling: the picture inside its own bars, as large as covers the screen, its edges cut.
    let content = if app.video_fill { app.video_content.unwrap_or(Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))) } else { Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)) };
    let (cw, ch) = ((w * content.width()).max(1.0), (h * content.height()).max(1.0));
    let scale = if app.video_fill { (rect.width() / cw).max(rect.height() / ch) } else { (rect.width() / cw).min(rect.height() / ch) };
    let uv = Rect::from_center_size(content.center(), vec2((rect.width() / scale / w).min(content.width()), (rect.height() / scale / h).min(content.height())));
    let picture = Rect::from_center_size(rect.center(), vec2(uv.width() * w * scale, uv.height() * h * scale));
    match &frame {
        Some(tex) => {
            ui.painter().image(tex.id(), picture, uv, Color32::WHITE);
        }
        None => video_placeholder(ui, picture, track, 0.0),
    }
    let stage = named(ui.interact(rect, ui.scope_id().with("video-full-stage"), Sense::click()), if app.playing() { crate::tr!("ui-pause") } else { crate::tr!("ui-play") });
    if stage.double_clicked() {
        // The first of the two clicks paused it, or played it: back as it was.
        app.actions.push(Action::TogglePlay);
        app.set_fullscreen(&ctx, false);
        return;
    } else if stage.clicked() {
        app.actions.push(Action::TogglePlay);
    }
    let bar_h = 104.0;
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let on_controls = pointer.is_some_and(|p| p.y >= rect.bottom() - bar_h || p.y <= rect.top() + 88.0);
    // A held button counts, and a wheel turned for the volume, as for the pointer.
    let moved = super::pointer_hide::stirred(&ctx) || ui.input(|i| !i.events.is_empty());
    let since = ctx.data(|d| d.get_temp::<f64>(still_since_id()));
    let since = match since {
        Some(t) if !moved => t,
        _ => {
            ctx.data_mut(|d| d.insert_temp(still_since_id(), now));
            now
        }
    };
    let busy = on_controls || app.seek_drag.is_some() || egui::Popup::is_any_open(&ctx) || !app.playing();
    let quiet = !busy && now - since > super::pointer_hide::STILL_SECS;
    let shown = theme::anim_bool(&ctx, "video-full-controls", !quiet, 0.25);
    if !quiet {
        // To see the pointer has been still long enough.
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    // Full screen hides the pointer once it's still, but not on the controls kept up for it.
    if on_controls {
        super::pointer_hide::keep(&ctx);
    }
    if shown <= 0.02 {
        return;
    }
    let painter = ui.painter();
    let top = Rect::from_min_size(rect.min, vec2(rect.width(), 120.0));
    super::shell::vgradient(painter, top, theme::shade(0.6 * shown), Color32::TRANSPARENT);
    let bottom = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 160.0), rect.max);
    super::shell::vgradient(painter, bottom, Color32::TRANSPARENT, theme::shade(0.75 * shown));
    let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    cui.multiply_opacity(shown);
    let ui = &mut cui;
    let text_w = rect.width() - 56.0;
    widgets::title_at(ui, pos2(rect.left() + 28.0, rect.top() + 22.0), &track.title, track.explicit, theme::bold(20.0), Color32::WHITE, text_w);
    let line = track.artist_line();
    widgets::linked_text(ui, pos2(rect.left() + 28.0, rect.top() + 50.0), &line, &track.artists, theme::regular(15.0), theme::text_dim(), text_w, &mut app.actions);

    let (pos, total) = song_times(app, track);
    let line_y = rect.bottom() - 66.0;
    let hit = Rect::from_min_max(pos2(rect.left() + 20.0, line_y - 8.0), pos2(rect.right() - 20.0, line_y + 8.0));
    let accent = app.accent_color();
    seek_line(app, ui, hit, ui.scope_id().with("video-full-seek"), (pos, total), accent);

    // The buttons under it: playing and the volume on the left, the rest on the right.
    let row = Rect::from_min_max(pos2(rect.left() + 12.0, line_y + 10.0), pos2(rect.right() - 12.0, rect.bottom() - 6.0));
    let mut left = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)));
    left.spacing_mut().item_spacing.x = 2.0;
    if icon_button(&mut left, icon::SKIP_BACK, 20.0, crate::tr!("ui-previous"), false).clicked() {
        app.prev();
    }
    let playing = app.playing() || app.buffering;
    if icon_button(&mut left, if playing { icon::PAUSE } else { icon::PLAY }, 24.0, if playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") }, false).clicked() {
        app.actions.push(Action::TogglePlay);
    }
    if icon_button(&mut left, icon::SKIP_FORWARD, 20.0, crate::tr!("ui-next"), false).clicked() {
        app.next();
    }
    let vol = app.audio.volume();
    let vglyph = if vol == 0.0 { icon::VOLUME_X } else if vol < 0.5 { icon::VOLUME_1 } else { icon::VOLUME_2 };
    if icon_button(&mut left, vglyph, 19.0, if vol > 0.0 { crate::tr!("ui-mute") } else { crate::tr!("ui-unmute") }, false).clicked() {
        super::mini::toggle_mute(app, &left);
    }
    let (slider, _) = left.allocate_exact_size(vec2(90.0, 20.0), Sense::hover());
    super::shell::volume_slider(app, &mut left, slider, "video-full-vol");
    left.add_space(14.0);
    if total > 0.0 {
        let g = widgets::time_galley(&left, &super::fmt_running(pos, total, app.time_left), theme::regular(13.5), Color32::WHITE);
        // Room for the widest it gets (all the time left), so a second click doesn't land on
        // the video (pause).
        let w = widgets::time_galley(&left, &super::fmt_running(0.0, total, true), theme::regular(13.5), Color32::WHITE).size().x;
        let (r, _) = left.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
        widgets::time_toggle(&left, r, r.min, g, [Color32::WHITE; 2], &mut app.time_left);
    }
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::right_to_left(egui::Align::Center)));
    right.spacing_mut().item_spacing.x = 2.0;
    if icon_button(&mut right, icon::SHRINK, 20.0, &crate::tr!("player-with-shortcut", action = crate::tr!("player-exit-full-screen"), key = crate::tr!("settings-esc")), false).clicked() {
        app.set_fullscreen(&ctx, false);
    }
    if icon_button(&mut right, icon::PICTURE_IN_PICTURE, 19.0, &crate::tr!("player-with-shortcut", action = crate::tr!("player-pip"), key = "Ctrl+M"), false).clicked() {
        app.actions.push(Action::Mini(true));
    }
    let fill_action = if app.video_fill { crate::tr!("player-fit-video") } else { crate::tr!("player-fill-video") };
    let fill_tip = crate::tr!("player-with-shortcut", action = fill_action, key = "Z");
    if icon_button(&mut right, icon::MAXIMIZE_2, 18.0, &fill_tip, app.video_fill).clicked() {
        set_video_fill(app, !app.video_fill);
    }
    right.add_space(6.0);
    // What it plays at: a video may not come as sharp as asked.
    let playing_at = app.video.as_ref().and_then(|(_, p)| p.as_ref()).map(crate::video::Player::height).filter(|&h| h > 0);
    quality_button(app, &mut right, playing_at);
}

/// Full screen fills the screen with the video, or fits it whole. Looks for its bars afresh.
fn set_video_fill(app: &mut App, on: bool) {
    app.video_fill = on;
    app.video_content = None;
    app.video_content_at = 0.0;
}

/// The video's quality, a menu of the others above it.
fn quality_button(app: &mut App, ui: &mut Ui, playing_at: Option<u32>) {
    let label = format!("{}p", playing_at.unwrap_or(app.video_quality));
    let g = widgets::galley(ui, &label, theme::semibold(13.0), Color32::WHITE, 80.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 44.0, 32.0), Sense::click());
    let resp = named(resp, crate::tr!("settings-video-quality")).on_hover_text(crate::tr!("settings-video-quality")).on_hover_cursor(egui::CursorIcon::PointingHand);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered() || open, 0.12);
    ui.painter().rect_filled(rect, theme::corner(16.0), theme::glass(0.10 + 0.08 * h));
    widgets::icon_at(ui, pos2(rect.left() + 17.0, rect.center().y), icon::SETTINGS, 15.0, Color32::WHITE);
    ui.painter().galley(pos2(rect.left() + 30.0, rect.center().y - g.size().y / 2.0), g, Color32::WHITE);
    widgets::focus_ring(ui, &resp, rect, 16.0);
    widgets::menu_popup(&resp).align(egui::RectAlign::TOP_END).show(|ui| {
        widgets::menu_body(ui, 170.0);
        quality_rows(app, ui);
    });
}

/// The video qualities to pick from, in a menu. Settings › Music videos has the same.
fn quality_rows(app: &mut App, ui: &mut Ui) {
    menu_caption(ui, crate::tr!("settings-video-quality"));
    for q in super::VIDEO_QUALITIES {
        if super::pages::option_row(ui, &format!("{q}p"), q == app.video_quality).clicked() {
            set_video_quality(app, q);
            ui.close();
        }
    }
}

/// While a video is on its way, or can't be shown: its own thumbnail in its place, the
/// whole 16:9 of it, sharp once YouTube's biggest one has loaded.
pub(super) fn video_placeholder(ui: &Ui, picture: Rect, track: &crate::model::Track, radius: f32) {
    ui.painter().rect_filled(picture, radius, Color32::BLACK);
    if let Some(t) = track.thumbs.iter().max_by_key(|t| t.width) {
        let ratio = t.width as f32 / t.height.max(1) as f32;
        // 16:9 inside a 4:3 frame, as the smaller ones are: the middle three quarters.
        let uv = if (1.2..1.6).contains(&ratio) { Rect::from_min_max(pos2(0.0, 0.125), pos2(1.0, 0.875)) } else { Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)) };
        widgets::paint_remote(ui, &t.url, picture, radius, uv, Color32::WHITE);
        if let Some(big) = crate::model::ytimg_max(&t.url) {
            widgets::paint_when_ready(ui, &big, picture, radius, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
        }
    }
}

/// A new frame into a texture that's shown frame after frame. The same size, it's written
/// into the texture's storage; `set` would have the GPU driver make that anew for every
/// frame, which some keep the old storage of while frames in flight use it (#107, #324).
fn overwrite(tex: &mut egui::TextureHandle, image: egui::ColorImage) {
    if tex.size() == image.size {
        tex.set_partial([0, 0], image, egui::TextureOptions::LINEAR);
    } else {
        tex.set(image, egui::TextureOptions::LINEAR);
    }
}

/// A song's animated cover: asked for, then playing once found.
pub(super) struct CoverClip {
    pub id: String,
    /// The cover's size the clip plays at, which picks its rendition.
    #[allow(dead_code)]
    pub px: u32,
    /// The clip's playlist, once found.
    pub url: Option<String>,
    pub player: Option<crate::video::Loop>,
    frame: Option<(egui::TextureHandle, f64)>,
    /// Another size the cover has kept since (s), to play at once it has settled.
    #[allow(dead_code)]
    resized: Option<(u32, f64)>,
}

impl CoverClip {
    /// A frame of it is up.
    pub fn showing(&self) -> bool {
        self.frame.is_some()
    }
}

/// Play videos at most `height` tall, the one on show too: it carries on from where the
/// song is, at the new quality, once that has loaded.
pub(super) fn set_video_quality(app: &mut App, height: u32) {
    if app.video_quality == height {
        return;
    }
    app.video_quality = height;
    if let Some((id, player)) = &mut app.video {
        *player = None;
        app.backend.request(crate::backend::Req::VideoStream { video_id: id.clone(), max_height: height });
    }
}

/// The video's latest frame in a texture. Keeps the player, and the glow's colours, in
/// step with what's playing.
pub(super) fn video_frame(app: &mut App, ctx: &egui::Context, track: &crate::model::Track) -> Option<egui::TextureHandle> {
    // Nothing to show it on: `logic` has stopped the decoder and it stays stopped.
    if app.window_hidden || (app.mini.busy() && !super::mini::video_active()) {
        return None;
    }
    if app.video.as_ref().is_none_or(|(id, _)| *id != track.id) {
        app.video = Some((track.id.clone(), None));
        app.video_frame = None;
        app.video_content = None;
        app.glow = None;
        app.backend.request(crate::backend::Req::VideoStream { video_id: track.id.clone(), max_height: app.video_quality });
    }
    // On its way at another quality: the last picture stays up meanwhile.
    let Some(player) = app.video.as_ref()?.1.as_ref() else { return app.video_frame.clone() };
    if player.failed() {
        return None;
    }
    if let Some(frame) = player.take_due() {
        // The background following the picture, a few times a second.
        if app.look().background.video_backdrop && ctx.input(|i| i.time) - app.video_art_at > 0.25 {
            app.video_art_at = ctx.input(|i| i.time);
            if let (Some(bg), Some(mut art)) = (&app.bg, crate::art::from_frame(&frame.image)) {
                let v = crate::preset::active().background.video;
                // `from_frame` is about as soft as the art's usual six.
                crate::art::soften(&mut art, v.blur_passes.map_or(0, |n| n.saturating_sub(6)));
                if v.auto_dim.is_some() || app.dim_bright {
                    app.art_brightness = art.brightness;
                }
                bg.set_live(art);
            }
        }
        if app.ambient_light {
            let colors = crate::video::glow_colors(&frame.image);
            match &mut app.glow {
                Some(glow) => glow.target = colors,
                None => {
                    let [w, h] = crate::video::GLOW_SIZE;
                    let image = egui::ColorImage { size: [w, h], source_size: vec2(w as f32, h as f32), pixels: vec![Color32::BLACK; w * h] };
                    let tex = ctx.load_texture("video-glow", image, egui::TextureOptions::LINEAR);
                    app.glow = Some(Glow { current: colors.clone(), target: colors, tex });
                }
            }
        }
        // Where its own black bars are, for filling the screen: a few times a second, the
        // picture widening as brighter frames show more of it.
        let now = ctx.input(|i| i.time);
        if app.video_fill && app.video_full && now - app.video_content_at > 0.5 {
            app.video_content_at = now;
            if let Some(seen) = crate::video::content_uv(&frame.image) {
                app.video_content = Some(app.video_content.map_or(seen, |c| c.union(seen)));
            }
        }
        match &mut app.video_frame {
            Some(tex) => overwrite(tex, frame.image),
            None => app.video_frame = Some(ctx.load_texture("music-video", frame.image, egui::TextureOptions::LINEAR)),
        }
    }
    if app.playing() {
        super::pace::repaint_after(ctx, std::time::Duration::from_millis(16));
    } else if app.video_frame.is_none() {
        // Paused or still loading: the first frame shows when it's here, or after a seek.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    app.video_frame.clone()
}

/// Romanization and translation for each line, the way the extension picks them: what
/// the lyrics ship (Apple-style TTML) first, then Unison/Google.
pub(super) fn decorations<'a>(
    show_roman: bool,
    show_trans: bool,
    target: &'a str,
    extras: Option<&'a (String, String, String, crate::translate::Extras)>,
    id: &str,
    lyrics: &'a Lyrics,
) -> (Vec<Option<karaoke::Roman<'a>>>, Vec<Option<&'a str>>) {
    let extras = extras.filter(|(v, s, t, _)| v == id && s == lyrics.provider.key() && t == target).map(|(_, _, _, e)| e);
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let roman = lyrics
        .lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if !show_roman || l.instrumental {
                return None;
            }
            if let Some(r) = l.romanization.as_deref().filter(|r| !same(r, &l.text)) {
                return Some(if l.timed_roman.is_empty() { karaoke::Roman::Text(r) } else { karaoke::Roman::Timed(&l.timed_roman, r) });
            }
            let r = extras?.roman.get(i)?.as_deref()?;
            (!same(r, &l.text)).then_some(karaoke::Roman::Text(r))
        })
        .collect();
    let trans = lyrics
        .lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if !show_trans || l.instrumental {
                return None;
            }
            let t = super::lyric_prefs::shipped_translation(l, target).or_else(|| extras?.trans.get(i)?.as_deref())?;
            (!same(t, &l.text)).then_some(t)
        })
        .collect();
    (roman, trans)
}

/// Feeds the romanization into a lyrics view's key, so the view is laid out again when
/// it arrives or is switched off.
pub(super) fn hash_roman(roman: &[Option<karaoke::Roman<'_>>], h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    for r in roman {
        match r {
            Some(karaoke::Roman::Timed(_, s)) | Some(karaoke::Roman::Text(s)) => s.hash(h),
            None => 0u8.hash(h),
        }
    }
}

/// Sync-type colours from the extension's dock (syllable, word, line, unsynced).
fn sync_color(k: SyncKind) -> Color32 {
    match k {
        SyncKind::Syllable => Color32::from_rgb(196, 160, 255),
        SyncKind::Word => Color32::from_rgb(130, 200, 255),
        SyncKind::Line => Color32::from_rgb(255, 205, 110),
        SyncKind::Unsynced => Color32::from_rgb(170, 170, 170),
    }
}

fn sync_label(k: SyncKind) -> &'static str {
    match k {
        SyncKind::Syllable => crate::tr!("player-sync-syllable"),
        SyncKind::Word => crate::tr!("player-sync-word"),
        SyncKind::Line => crate::tr!("player-sync-line"),
        SyncKind::Unsynced => crate::tr!("player-sync-none"),
    }
}

/// Now playing's one options button, right of the chips: the song's actions, and with
/// lyrics showing, the source picker, translation and romanization toggles, and this
/// song's timing offset among them, so the header stays clean until you want them. A
/// round button, or one that fits the window buttons' notch (`compact`). Whether it's open.
pub(super) fn options_menu(app: &mut App, ui: &mut Ui, track: &crate::model::Track, lyrics: bool, compact: bool) -> bool {
    let size = if compact { super::titlebar::NOTCH_BUTTON } else { vec2(34.0, 34.0) };
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = named(resp, crate::tr!("ui-options")).on_hover_cursor(egui::CursorIcon::PointingHand);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered() || open, 0.12);
    if compact {
        super::titlebar::notch_highlight(ui, rect, h, resp.is_pointer_button_down_on() || open);
        widgets::focus_ring(ui, &resp, rect, super::titlebar::button_radius());
    } else {
        ui.painter().circle_filled(rect.center(), 17.0, theme::glass(0.09 + 0.07 * h));
    }
    let (gap, dot) = if compact { (5.0, 1.5) } else { (6.0, 1.9) };
    for dx in [-gap, 0.0, gap] {
        ui.painter().circle_filled(rect.center() + vec2(dx, 0.0), dot, theme::with_alpha(Color32::WHITE, 0.75 + 0.25 * h));
    }
    widgets::menu_popup(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        // Kept short: the song's first actions as icons, the lyrics sources behind one row.
        widgets::menu_body(ui, 256.0);
        heard_action_icons(app, ui, track);
        menu_divider(ui);
        if lyrics {
            lyric_options(app, ui);
            menu_divider(ui);
        }
        if app.shown_video().is_some() {
            quality_rows(app, ui);
            menu_divider(ui);
        }
        // Not in a jam: pausing would pause everyone in it.
        if !app.jam.active() {
            sleep_row(app, ui);
            menu_divider(ui);
        }
        widgets::song_actions_rest(ui, track, None, None, &mut app.actions);
    });
    open
}

/// The song's first actions as icons, for what's heard: its like goes to the song version
/// standing in for a music video too, as the player's heart does.
pub(super) fn heard_action_icons(app: &mut App, ui: &mut Ui, track: &crate::model::Track) {
    let liked = app.heard_liked();
    let asked = app.actions.len();
    widgets::song_action_icons(ui, track, liked, &mut app.actions);
    if let Some(index) = app.actions[asked..].iter().position(|action| matches!(action, Action::Like(..)))
        && let Some(rating) = app.heard_like_action(!liked)
    {
        app.actions[asked + index] = rating;
    }
}

/// The sleep timer on one row, with what's left on it; the choices open beside the menu.
fn sleep_row(app: &mut App, ui: &mut Ui) {
    let minutes = |m: u64| crate::tr!("player-sleep-minutes", minutes = m);
    let left = match app.sleep {
        None => crate::tr!("player-sleep-off").to_owned(),
        Some(Sleep::SongEnd) => crate::tr!("player-sleep-song-end").to_owned(),
        Some(Sleep::At(at)) => minutes(at.saturating_duration_since(Instant::now()).as_secs().div_ceil(60)),
    };
    let mut pick = None;
    submenu_row(ui, crate::tr!("player-sleep-timer"), &left, None, None, true, |ui| {
        widgets::menu_body(ui, 200.0);
        if widgets::menu_choice(ui, crate::tr!("player-sleep-off"), app.sleep.is_none()) {
            pick = Some(None);
        }
        for m in [15, 30, 45, 60] {
            if widgets::menu_choice(ui, &minutes(m), false) {
                pick = Some(Some(Sleep::At(Instant::now() + Duration::from_secs(m * 60))));
            }
        }
        if widgets::menu_choice(ui, crate::tr!("player-sleep-song-end"), app.sleep == Some(Sleep::SongEnd)) {
            pick = Some(Some(Sleep::SongEnd));
        }
    });
    if let Some(sleep) = pick {
        app.set_sleep(sleep);
    }
}

fn lyric_options(app: &mut App, ui: &mut Ui) {
    let Some((id, set)) = app.lyrics.as_ref() else { return };
    let id = id.clone();
    let available = app.lyric_prefs.available(set);
    let Some(shown) = app.lyric_prefs.choose(&id, set) else { return };
    let n = available.len();
    let mut pick = None;
    // One row, the source shown on it; the others open beside the menu.
    // With only one, the row says so in its tip, so the label stays short.
    let tip = (n == 1).then(|| crate::tr!("player-only-lyrics-source"));
    submenu_row(ui, crate::tr!("player-lyrics-source"), shown.name(), Some(sync_color(shown.sync())), tip, n > 1, |ui| {
        widgets::menu_body(ui, 300.0);
        for p in &available {
            if source_row(ui, p.name(), p.sync(), *p == shown) {
                pick = Some(*p);
                ui.close();
            }
        }
    });
    let name = crate::i18n::lyrics_name(&app.lyric_prefs.target);
    let tip = crate::tr!("player-translation-language", language = name.as_ref());
    switch_row(ui, &tip, &mut app.show_trans);
    switch_row(ui, crate::tr!("settings-romanization"), &mut app.show_roman);
    // This song's timing for the shown source: ‹ +0.0s ›
    let off = app.lyric_prefs.song_offset(&id, shown);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    ui.painter().text(pos2(row.left() + 12.0, row.center().y), egui::Align2::LEFT_CENTER, crate::tr!("player-timing"), theme::regular(14.0), theme::text());
    let mut sub = ui.new_child(egui::UiBuilder::new().max_rect(row.shrink2(vec2(8.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    sub.spacing_mut().item_spacing.x = 2.0;
    if mini_icon(&mut sub, icon::CHEVRON_RIGHT, crate::tr!("player-lyrics-later"), true).clicked() {
        app.lyric_prefs.set_song_offset(&id, shown, off + 0.1);
    }
    let label = format!("{off:+.1}s").replace("+0.0", "0.0");
    if mini_text(&mut sub, &label, false, crate::tr!("player-timing-reset")).double_clicked() {
        app.lyric_prefs.set_song_offset(&id, shown, 0.0);
    }
    if mini_icon(&mut sub, icon::CHEVRON_LEFT, crate::tr!("player-lyrics-earlier"), true).clicked() {
        app.lyric_prefs.set_song_offset(&id, shown, off - 0.1);
    }
    if let Some(p) = pick.filter(|p| *p != shown) {
        app.lyric_prefs.pick(&id, set, p);
        crate::downloads::lyrics_picked(&id);
        log::info!("lyrics: showing {} ({}/{}) by choice", p.key(), available.iter().position(|x| *x == p).map_or(0, |i| i + 1), n);
        app.lyric_view.reset();
    }
}

/// A row naming something and what it's at (`value`, after `dot` when there is one); when
/// `opens`, an arrow, and `contents` beside the menu on hover or click. The value keeps up
/// to half the row and the label what's left, each cut short (full text on hover) to fit.
fn submenu_row(ui: &mut Ui, label: &str, value: &str, dot: Option<Color32>, tip: Option<&str>, opens: bool, contents: impl FnOnce(&mut Ui)) {
    let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), if opens { Sense::click() } else { Sense::hover() });
    let resp = named(resp, label);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::containers::menu::SubMenu::id_from_widget_id(resp.id));
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), opens && (resp.hovered() || open), 0.12);
    if h > 0.0 {
        ui.painter().rect_filled(row, theme::menu_item_radius(), theme::glass(0.08 * h));
    }
    let arrow = if opens { 22.0 } else { 0.0 };
    let value_g = widgets::galley(ui, value, theme::regular(13.0), theme::text_dim(), row.width() * 0.5);
    let value_x = row.right() - 12.0 - arrow - value_g.size().x;
    let label_end = value_x - if dot.is_some() { 15.0 } else { 0.0 } - 8.0;
    let label_g = widgets::galley(ui, label, theme::regular(14.0), theme::text(), label_end - (row.left() + 12.0));
    let label_pos = pos2(row.left() + 12.0, row.center().y - label_g.size().y / 2.0);
    match tip {
        // Over the label only, so the value keeps its own tip; laid out like the app's text,
        // so right-to-left languages read in order.
        Some(t) => {
            ui.painter().galley(label_pos, label_g, theme::text());
            let area = Rect::from_x_y_ranges(row.left()..=label_end, row.y_range());
            ui.interact(area, resp.id.with("tip"), Sense::hover()).on_hover_ui(|ui| {
                ui.label(widgets::galley_based(ui, t, theme::regular(13.0), ui.visuals().text_color(), 600.0, widgets::ui_base()));
            });
        }
        None => widgets::galley_tipped(ui, label_pos, label_g, theme::text(), label),
    }
    if let Some(c) = dot {
        ui.painter().circle_filled(pos2(value_x - 9.0, row.center().y), 3.0, c);
    }
    let value_pos = pos2(value_x, row.center().y - value_g.size().y / 2.0);
    widgets::galley_tipped(ui, value_pos, value_g, theme::text_dim(), value);
    if opens {
        widgets::icon_at(ui, pos2(row.right() - 18.0, row.center().y), icon::CHEVRON_RIGHT, 14.0, theme::text_dim());
        egui::containers::menu::SubMenu::new().show(ui, &resp, contents);
    }
}

pub(super) fn menu_caption(ui: &mut Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    ui.painter().text(pos2(r.left() + 12.0, r.center().y + 2.0), egui::Align2::LEFT_CENTER, text.to_uppercase(), theme::semibold(11.0), theme::text_faint());
}

/// A lyrics source on one line: its sync type's dot, name and sync type, with a check
/// on the one shown.
fn source_row(ui: &mut Ui, name: &str, sync: SyncKind, current: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let resp = named(resp, &crate::tr!("player-lyrics-source-name", name = name)).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    if h > 0.0 || current {
        ui.painter().rect_filled(rect, theme::menu_item_radius(), theme::glass(0.05 * current as u8 as f32 + 0.08 * h));
    }
    ui.painter().circle_filled(pos2(rect.left() + 16.0, rect.center().y), 3.0, sync_color(sync));
    let kind = widgets::galley(ui, sync_label(sync), theme::regular(12.0), theme::text_faint(), 90.0);
    let kind_x = rect.right() - 34.0 - kind.size().x;
    ui.painter().galley(pos2(kind_x, rect.center().y - kind.size().y / 2.0), kind, theme::text_faint());
    let x = rect.left() + 30.0;
    text_at(ui, pos2(x, rect.center().y - 9.0), name, theme::regular(13.5), theme::text(), kind_x - x - 8.0);
    if current {
        widgets::icon_at(ui, pos2(rect.right() - 16.0, rect.center().y), icon::CHECK, 14.0, theme::text());
    }
    resp.clicked()
}

/// The height of the menu's lyrics rows.
const ROW: f32 = 32.0;

/// A label with an on/off switch; the whole row toggles.
fn switch_row(ui: &mut Ui, label: &str, on: &mut bool) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let resp = named(resp, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
    }
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    if h > 0.0 {
        ui.painter().rect_filled(rect, theme::menu_item_radius(), theme::glass(0.08 * h));
    }
    ui.painter().text(pos2(rect.left() + 12.0, rect.center().y), egui::Align2::LEFT_CENTER, label, theme::regular(14.0), theme::text());
    let t = theme::anim_bool(ui.ctx(), resp.id.with("t"), *on, 0.16);
    let track = Rect::from_center_size(pos2(rect.right() - 27.0, rect.center().y), vec2(32.0, 18.0));
    let accent = ui.ctx().data(|d| d.get_temp::<Color32>(egui::Id::unique("accent"))).unwrap_or(theme::RED);
    ui.painter().rect_filled(track, 9.0, theme::lerp_color(theme::glass(0.16 + 0.06 * h), accent, t));
    let knob = pos2(egui::lerp(track.left() + 9.0..=track.right() - 9.0, t), track.center().y);
    // On a pale accent a white knob would vanish into its track (as in Settings' toggles).
    let pale = accent.r() as u32 + accent.g() as u32 + accent.b() as u32 > 620;
    ui.painter().circle_filled(knob, 7.0, if pale && t >= 0.5 { Color32::from_gray(24) } else { Color32::WHITE });
}

/// A small icon button (24 × 24).
fn mini_icon(ui: &mut Ui, glyph: char, tip: &str, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 24.0), if enabled { Sense::click() } else { Sense::hover() });
    let resp = named(resp, tip).on_hover_text(tip);
    let resp = if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered() && enabled, 0.12);
    if h > 0.0 {
        ui.painter().rect_filled(rect, theme::corner(7.0), theme::glass(0.12 * h));
    }
    let a = if enabled { 0.6 + 0.35 * h } else { 0.25 };
    widgets::icon_at(ui, rect.center(), glyph, 14.0, theme::with_alpha(Color32::WHITE, a));
    resp
}

/// A small text toggle or label (24 px tall), highlighted when `on`.
fn mini_text(ui: &mut Ui, text: &str, on: bool, tip: &str) -> egui::Response {
    let font = theme::semibold(12.0);
    let g = ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, Color32::WHITE));
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 12.0, 24.0), Sense::click());
    let resp = named(resp, tip).on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    let gold = Color32::from_rgb(255, 214, 120);
    let fill = if on { theme::with_alpha(Color32::from_rgb(255, 196, 64), 0.16 + 0.06 * h) } else { theme::glass(0.12 * h) };
    if fill.a() > 0 {
        ui.painter().rect_filled(rect, theme::corner(7.0), fill);
    }
    let color = if on { gold } else { theme::with_alpha(Color32::WHITE, 0.6 + 0.35 * h) };
    ui.painter().galley_with_override_text_color(rect.center() - g.size() / 2.0, g, color);
    resp
}

#[cfg(test)]
const PORTRAIT_RATIO: [f32; 2] = [1.35, 1.3];

#[cfg(test)]
fn is_portrait(content: egui::Vec2, was: bool) -> bool {
    content.y >= content.x * PORTRAIT_RATIO[usize::from(was)]
}

#[cfg(test)]
fn lyrics_panel_wanted(loaded_lyrics: Option<bool>, wait_done: bool, prev_open: bool) -> bool {
    match loaded_lyrics {
        Some(true) => true,
        Some(false) => !wait_done,
        None => prev_open,
    }
}

#[cfg(test)]
mod tests {
    use super::{is_portrait, lyrics_panel_wanted, overwrite};
    use egui::{Vec2, vec2};

    /// Now playing's content in a window of `w`×`h` points: its padding, header and the
    /// player bar taken off. Snapped sizes leave out a 48-point taskbar.
    fn content(w: f32, h: f32) -> Vec2 {
        vec2(w - 64.0, h - 154.0)
    }

    #[test]
    fn half_a_landscape_screen_stays_side_by_side() {
        for (w, h) in [
            (960.0, 1032.0),  // 1080p
            (1280.0, 1392.0), // 1440p, and 4K at 150 %
            (1920.0, 2112.0), // 4K at 100 %
            (960.0, 1152.0),  // 1920×1200
            (1280.0, 1552.0), // 2560×1600
            (1128.0, 1456.0), // 3:2, 2256×1504
            (1920.0, 2512.0), // 3:2, 3840×2560 at 100 %
            (1536.0, 2000.0), // 3:2, 3840×2560 at 125 %
            (1720.0, 1392.0), // 3440×1440 ultrawide
            (1146.0, 1392.0), // a third of it
        ] {
            // Even coming from a taller window.
            assert!(!is_portrait(content(w, h), false) && !is_portrait(content(w, h), true), "{w}×{h}");
        }
    }

    #[test]
    fn portrait_monitors_and_tall_windows_stack() {
        for (w, h) in [
            (1080.0, 1872.0), // 1080×1920
            (864.0, 1488.0),  // 1080×1920 at 125 %
            (1440.0, 2512.0), // 1440×2560
            (1200.0, 1872.0), // 1200×1920
            (960.0, 1392.0),  // a 2880×1920 tablet stood up, at 200 %
            (960.0, 1659.0),  // 1440×2560 at 150 %
            (853.0, 1392.0),  // a third of a 1440p screen
        ] {
            assert!(is_portrait(content(w, h), false), "{w}×{h}");
        }
    }

    #[test]
    fn near_the_line_it_keeps_what_it_was() {
        let c = vec2(1000.0, 1320.0);
        assert!(is_portrait(c, true));
        assert!(!is_portrait(c, false));
    }

    /// A frame the texture's size is written into it; another size makes it anew.
    #[test]
    fn a_same_size_frame_overwrites_its_texture() {
        let ctx = egui::Context::default();
        let img = |w, h| egui::ColorImage::filled([w, h], egui::Color32::RED);
        let mut tex = ctx.load_texture("t", img(4, 4), egui::TextureOptions::LINEAR);
        let id = tex.id();
        let pos = |ctx: &egui::Context| {
            let mut delta = ctx.tex_manager().write().take_delta();
            let pos = delta.set.get(&id).and_then(|d| d.last()).map(|d| d.pos);
            delta.clear();
            pos
        };
        pos(&ctx);
        overwrite(&mut tex, img(4, 4));
        assert_eq!(pos(&ctx), Some(Some([0, 0])));
        overwrite(&mut tex, img(8, 4));
        assert_eq!(pos(&ctx), Some(None));
        assert_eq!(tex.size(), [8, 4]);
    }

    #[test]
    fn lyrics_panel_holds_state_while_loading_and_tracks_lyrics_availability() {
        // Switching between two songs without lyrics stays centered while loading.
        assert!(!lyrics_panel_wanted(None, true, false));
        assert!(!lyrics_panel_wanted(Some(false), true, false));
        // Once lyrics arrive, the panel opens.
        assert!(lyrics_panel_wanted(Some(true), true, false));
        // Switching away from a song with lyrics keeps the panel open while loading, then closes.
        assert!(lyrics_panel_wanted(None, true, true));
        assert!(lyrics_panel_wanted(Some(false), false, true));
        assert!(!lyrics_panel_wanted(Some(false), true, true));
    }
}
