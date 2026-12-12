//! Now Playing constellation experience (standard Now Playing window & fullscreen):
//! Stage 1: pure `#000000` cinematic album artwork + song title introduction (~3 s + fade-out).
//! Stage 2: pure `#000000` word-by-word synchronized constellation lyrics using album-derived
//! dark star dots, lighter animated connecting lines, and restrained readable lyric labels.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use egui::{Color32, CornerRadius, FontId, Galley, Pos2, Rect, Stroke, Ui, Vec2, pos2, vec2};

use super::widgets::{self, icon_button};
use super::{App, pace};
use crate::lyrics::{Line, Lyrics, Part, Sync};
use crate::theme::{self, icon};

const INTRO_FADE_IN_SECS: f64 = 0.50;
const INTRO_HOLD_END_SECS: f64 = 3.00;
const INTRO_FADE_OUT_SECS: f64 = 0.70;
const INTRO_TOTAL_SECS: f64 = INTRO_HOLD_END_SECS + INTRO_FADE_OUT_SECS; // 3.70 s
const STAGE2_ENTRY_FADE_SECS: f64 = 0.35;

/// Default quiet celestial palette used only while waiting for a cover or when a song has none.
const FALLBACK_BASE: [Color32; 3] = [
    Color32::from_rgb(132, 148, 178),
    Color32::from_rgb(116, 134, 168),
    Color32::from_rgb(152, 160, 186),
];

/// Derived color set for one stop of the constellation: dark dot, lighter line, restrained word.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ColorStop {
    dot: Color32,
    line: Color32,
    word: Color32,
    word_active: Color32,
}

#[derive(Clone, Copy, Debug)]
struct Palette {
    stops: [ColorStop; 3],
}

impl Default for Palette {
    fn default() -> Self {
        Self::from_bases(FALLBACK_BASE)
    }
}

impl Palette {
    fn from_bases(bases: [Color32; 3]) -> Self {
        Self { stops: bases.map(derive_stop) }
    }

    fn lerp(a: Self, b: Self, t: f32) -> Self {
        Self {
            stops: std::array::from_fn(|i| ColorStop {
                dot: theme::lerp_color(a.stops[i].dot, b.stops[i].dot, t),
                line: theme::lerp_color(a.stops[i].line, b.stops[i].line, t),
                word: theme::lerp_color(a.stops[i].word, b.stops[i].word, t),
                word_active: theme::lerp_color(a.stops[i].word_active, b.stops[i].word_active, t),
            }),
        }
    }

    fn at(&self, phase: f32) -> ColorStop {
        let p = phase.rem_euclid(3.0);
        let i0 = (p.floor() as usize) % 3;
        let i1 = (i0 + 1) % 3;
        let t = p - p.floor();
        let (a, b) = (self.stops[i0], self.stops[i1]);
        ColorStop {
            dot: theme::lerp_color(a.dot, b.dot, t),
            line: theme::lerp_color(a.line, b.line, t),
            word: theme::lerp_color(a.word, b.word, t),
            word_active: theme::lerp_color(a.word_active, b.word_active, t),
        }
    }
}

/// Word event extracted from synchronized lyrics before spatial layout.
#[derive(Clone, Debug)]
struct WordSpec {
    text: String,
    start: f64,
    end: f64,
    next_start: f64,
    line_idx: usize,
    line_dur: f64,
}

/// Laid-out constellation node with deterministic position and cached text galley.
struct Node {
    galley: Arc<Galley>,
    dot: Pos2,
    label_rect: Rect,
    start: f64,
    end: f64,
    next_start: f64,
    line_dur: f64,
    palette_phase: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LayoutKey {
    lyrics_hash: u64,
    canvas_w: i32,
    canvas_h: i32,
    font_bits: u32,
    fonts_gen: u32,
}

/// Theme-isolated fullscreen constellation state, reset on fullscreen exit.
#[derive(Default)]
pub struct State {
    active_track_id: Option<String>,
    intro_started_at: Option<f64>,
    palette_key: Option<(String, bool, [Color32; 3])>,
    current_palette: Palette,
    target_palette: Palette,
    palette_last_t: Option<f64>,
    layout_key: Option<LayoutKey>,
    nodes: Vec<Node>,
    pointer_moved_at: Option<f64>,
    last_pointer_pos: Option<Pos2>,
}

impl State {
    /// Releases constellation state and cached galleys when exiting fullscreen or closing Now Playing.
    pub fn reset(&mut self) {
        if self.active_track_id.is_some() || !self.nodes.is_empty() || self.intro_started_at.is_some() {
            *self = Self::default();
        }
    }
}

/// Renders the Now Playing constellation experience on pure `#000000` inside `rect`:
/// Stage 1 centered album artwork & title intro, followed by Stage 2 constellation sync lyrics.
pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, now: f64) {
    let Some(track) = app.current().cloned() else { return };
    let ctx = ui.ctx().clone();

    // RULE 1 & 14: Permanent absolute pure black background (#000000), zero gradients/textures.
    ui.painter().rect_filled(rect, 0.0, Color32::BLACK);

    let track_changed = app.constellation.active_track_id.as_deref() != Some(track.id.as_str());
    if track_changed {
        app.constellation.active_track_id = Some(track.id.clone());
        app.constellation.intro_started_at = Some(now);
        app.constellation.layout_key = None;
        app.constellation.nodes.clear();
        // If the cover colors for this track are already decoded, start directly from them.
        if !app.art_uncovered
            && let Some(bases) = app.cover_colours().map(|art| art.palette)
        {
            let p = Palette::from_bases(bases);
            app.constellation.current_palette = p;
            app.constellation.target_palette = p;
            app.constellation.palette_key = Some((track.id.clone(), false, bases));
        }
    }

    let intro_started = *app.constellation.intro_started_at.get_or_insert(now);
    let intro_elapsed = (now - intro_started).max(0.0);

    update_palette(app, &track.id, now);
    let palette_animating = advance_palette(&mut app.constellation, now);

    let (top_inset, stage_rect) = stage_bounds(rect, app.fullscreen);

    // Preload the cover image at the Stage 1 size so it displays crisply during the intro.
    let (art_side, title_px) = intro_dimensions(rect);
    let cover_px = (art_side * ctx.pixels_per_point()).round() as u32;
    widgets::preload_cover(&ctx, &track.thumbs, cover_px);

    let stage1_alpha = intro_alpha(intro_elapsed);
    if stage1_alpha > 0.001 {
        paint_intro(ui, rect, top_inset, &track, art_side, title_px, stage1_alpha);
    }

    if intro_elapsed < INTRO_TOTAL_SECS {
        schedule_intro_repaint(&ctx, intro_elapsed);
    } else {
        let stage2_alpha = ((intro_elapsed - INTRO_TOTAL_SECS) / STAGE2_ENTRY_FADE_SECS).clamp(0.0, 1.0) as f32;
        if stage2_alpha < 1.0 {
            pace::repaint_after(&ctx, Duration::from_millis(16));
        }
        paint_constellation(app, ui, stage_rect, &track, now, stage2_alpha);
    }

    if palette_animating {
        pace::repaint_after(&ctx, Duration::from_millis(16));
    }

    // Minimal top-edge hover controls only when in fullscreen (where the persistent titlebar is hidden).
    if app.fullscreen {
        top_hover_controls(app, ui, rect, &track, now);
    }
}

fn stage_bounds(rect: Rect, fullscreen: bool) -> (f32, Rect) {
    let top_inset = if fullscreen {
        0.0
    } else {
        (super::titlebar::HEIGHT * 0.78).min((rect.height() * 0.14).max(0.0))
    };
    let min_y = (rect.top() + top_inset).min((rect.bottom() - 40.0).max(rect.top()));
    (top_inset, rect.with_min_y(min_y))
}

fn intro_alpha(elapsed: f64) -> f32 {
    if elapsed < 0.0 {
        0.0
    } else if elapsed < INTRO_FADE_IN_SECS {
        theme::ease_out((elapsed / INTRO_FADE_IN_SECS) as f32)
    } else if elapsed <= INTRO_HOLD_END_SECS {
        1.0
    } else if elapsed < INTRO_TOTAL_SECS {
        1.0 - theme::ease_in_out(((elapsed - INTRO_HOLD_END_SECS) / INTRO_FADE_OUT_SECS) as f32)
    } else {
        0.0
    }
}

fn schedule_intro_repaint(ctx: &egui::Context, elapsed: f64) {
    if elapsed < INTRO_FADE_IN_SECS || elapsed >= INTRO_HOLD_END_SECS {
        pace::repaint_after(ctx, Duration::from_millis(16));
    } else {
        let remaining = (INTRO_HOLD_END_SECS - elapsed).max(0.01);
        ctx.request_repaint_after(Duration::from_secs_f64(remaining.min(0.15)));
    }
}

fn intro_dimensions(rect: Rect) -> (f32, f32) {
    let min_dim = rect.width().min(rect.height());
    let max_h = (rect.height() - 130.0).max(96.0);
    let art_side = (min_dim * 0.40).clamp(120.0, 400.0).min(max_h).min(rect.width() * 0.75);
    let title_px = (art_side * 0.068).clamp(15.0, 26.0);
    (art_side, title_px)
}

fn paint_intro(ui: &mut Ui, rect: Rect, top_inset: f32, track: &crate::model::Track, art_side: f32, title_px: f32, alpha: f32) {
    let max_title_w = (art_side * 1.55).min(rect.width() * 0.84).max(160.0);
    let font = theme::weighted(crate::preset::Weight::Semibold, title_px);
    let title_color = theme::with_alpha(Color32::from_rgb(244, 244, 246), alpha);
    let mut title_galley = widgets::galley_wrapped(ui, &track.title, font, Color32::WHITE, max_title_w, 3);
    let gap = (art_side * 0.065).clamp(14.0, 26.0);
    let total_h = art_side + gap + title_galley.size().y;
    let group_top = (rect.center().y - total_h * 0.5).max(rect.top() + top_inset + 6.0);
    let art_rect = Rect::from_center_size(pos2(rect.center().x, group_top + art_side * 0.5), Vec2::splat(art_side));

    paint_intro_cover(ui, art_rect, &track.thumbs, alpha);

    // Center every wrapped row horizontally around the artwork center.
    let title_top = art_rect.bottom() + gap;
    let gw = title_galley.size().x;
    for row in &mut Arc::make_mut(&mut title_galley).rows {
        let used = row
            .row
            .glyphs
            .iter()
            .rev()
            .find(|gl| !gl.chr.is_whitespace())
            .map_or(0.0, |gl| gl.pos.x + gl.advance_width);
        let row_gap = (gw - used).max(0.0);
        row.pos.x += row_gap * 0.5;
    }
    ui.painter().galley_with_override_text_color(
        pos2(rect.center().x - gw * 0.5, title_top),
        title_galley,
        title_color,
    );
}

fn paint_intro_cover(ui: &Ui, rect: Rect, thumbs: &[crate::model::Thumb], alpha: f32) {
    let radius = (rect.width() * 0.018).clamp(4.0, 8.0);
    let cr = CornerRadius::same(radius.round() as u8);
    let px = (rect.width() * ui.ctx().pixels_per_point()).round() as u32;
    let fetch_px = [120u32, 180, 240, 360, 544, 720, 960, 1200]
        .into_iter()
        .find(|&s| s >= px)
        .unwrap_or(1200);

    let Some(t) = crate::model::pick_thumb(thumbs, fetch_px.min(544)) else {
        paint_cover_placeholder(ui, rect, cr, alpha);
        return;
    };

    let want_url = crate::model::sized(&t.url, fetch_px);
    let shown_id = egui::Id::unique(("constellation-cover-shown", t.url.as_str()));
    let ready_want = matches!(
        egui::Image::new(want_url.as_str()).load_for_size(ui.ctx(), rect.size()),
        Ok(egui::load::TexturePoll::Ready { .. })
    );
    let url = if ready_want {
        ui.ctx().data_mut(|d| d.insert_temp(shown_id, fetch_px));
        want_url
    } else {
        match ui.ctx().data(|d| d.get_temp::<u32>(shown_id)) {
            Some(prev_px) if prev_px != fetch_px => crate::model::sized(&t.url, prev_px),
            _ => want_url,
        }
    };
    let maxres = if fetch_px > t.height {
        crate::model::ytimg_max(&t.url).and_then(|big| {
            match egui::Image::new(big.as_str()).load_for_size(ui.ctx(), rect.size()) {
                Ok(egui::load::TexturePoll::Ready { texture }) => Some(texture),
                _ => None,
            }
        })
    } else {
        None
    };

    if let Some(texture) = maxres {
        let wide = crate::model::Thumb { url: String::new(), width: 1280, height: 720 }.square_uv();
        egui::Image::from_texture(texture)
            .uv(wide)
            .corner_radius(cr)
            .tint(Color32::WHITE.gamma_multiply(alpha))
            .paint_at(ui, rect);
        return;
    }

    if let Ok(egui::load::TexturePoll::Ready { texture }) = egui::Image::new(url.as_str()).load_for_size(ui.ctx(), rect.size()) {
        egui::Image::from_texture(texture)
            .uv(t.square_uv())
            .corner_radius(cr)
            .tint(Color32::WHITE.gamma_multiply(alpha))
            .paint_at(ui, rect);
    } else {
        paint_cover_placeholder(ui, rect, cr, alpha);
    }
}

fn paint_cover_placeholder(ui: &Ui, rect: Rect, cr: CornerRadius, alpha: f32) {
    ui.painter().rect_filled(rect, cr, theme::with_alpha(Color32::from_gray(14), alpha));
    widgets::icon_at(ui, rect.center(), icon::MUSIC, rect.width() * 0.28, theme::with_alpha(Color32::from_gray(88), alpha));
}

fn update_palette(app: &mut App, track_id: &str, now: f64) {
    let (uncovered, bases) = if app.art_key.as_deref() == Some(track_id) && app.art_uncovered {
        (true, FALLBACK_BASE)
    } else if let Some(art) = app.cover_colours() {
        (false, art.palette)
    } else {
        return;
    };

    let key = (track_id.to_owned(), uncovered, bases);
    if app.constellation.palette_key.as_ref() == Some(&key) {
        return;
    }

    let first = app.constellation.palette_key.is_none();
    app.constellation.palette_key = Some(key);
    let target = Palette::from_bases(bases);
    app.constellation.target_palette = target;
    if first {
        app.constellation.current_palette = target;
    }
    app.constellation.palette_last_t = Some(now);
}

fn advance_palette(state: &mut State, now: f64) -> bool {
    let dt = state.palette_last_t.map_or(0.0, |last| (now - last).clamp(0.0, 0.1)) as f32;
    state.palette_last_t = Some(now);
    if state.current_palette.stops == state.target_palette.stops {
        return false;
    }
    let blend = (1.0 - (-dt * 3.5).exp()).clamp(0.02, 1.0);
    state.current_palette = Palette::lerp(state.current_palette, state.target_palette, blend);
    if palette_close(&state.current_palette, &state.target_palette) {
        state.current_palette = state.target_palette;
        return false;
    }
    true
}

fn palette_close(a: &Palette, b: &Palette) -> bool {
    let near = |x: Color32, y: Color32| {
        x.r().abs_diff(y.r()) <= 1 && x.g().abs_diff(y.g()) <= 1 && x.b().abs_diff(y.b()) <= 1
    };
    a.stops.iter().zip(&b.stops).all(|(x, y)| {
        near(x.dot, y.dot) && near(x.line, y.line) && near(x.word, y.word) && near(x.word_active, y.word_active)
    })
}

fn paint_constellation(app: &mut App, ui: &mut Ui, rect: Rect, track: &crate::model::Track, now: f64, stage2_alpha: f32) {
    let Some((id, set)) = app.lyrics.take() else {
        // Lyrics still loading: stay on the calm pure-black night sky.
        return;
    };
    let result = paint_constellation_with_lyrics(app, ui, rect, track, &id, &set, now, stage2_alpha);
    app.lyrics = Some((id, set));
    if result && !app.window_hidden {
        if app.lyrics_full_rate {
            app.full_rate_frame = true;
            ui.ctx().request_repaint();
        } else {
            pace::repaint_after(ui.ctx(), Duration::from_millis(16));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_constellation_with_lyrics(
    app: &mut App,
    ui: &mut Ui,
    rect: Rect,
    track: &crate::model::Track,
    lyrics_id: &str,
    set: &crate::lyrics::LyricsSet,
    now: f64,
    stage2_alpha: f32,
) -> bool {
    if lyrics_id != track.id {
        return false;
    }
    let hide_break_only = app.lyric_prefs.style(app.look()).hide_instrumental_only;
    let chosen = app
        .lyric_prefs
        .choose(lyrics_id, set)
        .and_then(|p| set.get(p))
        .filter(|l| !hide_break_only || !l.lines.iter().all(|x| x.instrumental));

    let Some(lyrics) = chosen else {
        paint_quiet_notice(ui, rect, crate::tr!("player-no-lyrics"), &app.constellation.current_palette, stage2_alpha * 0.48);
        return false;
    };
    if lyrics.sync == Sync::None {
        paint_quiet_notice(ui, rect, crate::tr!("player-lyrics-unsynced"), &app.constellation.current_palette, stage2_alpha * 0.48);
        return false;
    }

    let playing = app.playing();
    let raw_pos = app.audio.status.position_smooth().as_secs_f64() - app.audio.status.lyric_latency().as_secs_f64();
    let pos = app.lyric_clock.tick(raw_pos, playing, now, app.audio.status.speed() as f64);
    let t = pos - app.lyric_prefs.offset(lyrics_id, lyrics.provider, lyrics.sync == Sync::Word);

    let min_dim = rect.width().min(rect.height());
    let font_px = (min_dim * 0.021 + 3.0).clamp(13.0, 24.0);
    let lyrics_hash = hash_lyrics(lyrics_id, lyrics);
    let key = LayoutKey {
        lyrics_hash,
        canvas_w: rect.width().round() as i32,
        canvas_h: rect.height().round() as i32,
        font_bits: font_px.to_bits(),
        fonts_gen: theme::fonts_generation(),
    };

    if app.constellation.layout_key != Some(key) {
        let specs = extract_words(lyrics);
        app.constellation.nodes = build_nodes(ui, rect, lyrics_hash, font_px, &specs);
        app.constellation.layout_key = Some(key);
    }

    let nodes = &app.constellation.nodes;
    if nodes.is_empty() {
        return false;
    }

    let active_idx = nodes.iter().rposition(|n| n.start <= t);
    let palette = app.constellation.current_palette;
    let stroke_w = (min_dim * 0.0011).clamp(0.85, 1.35);
    let base_dot_r = (min_dim * 0.0025).clamp(2.0, 2.5);
    let active_dot_r = (base_dot_r + 0.6).min(3.2);
    let painter = ui.painter();
    let mut animating = false;

    // Pass 1: connecting lines (edge-trimmed to preserve dark dot contrast at endpoints).
    for i in 1..nodes.len() {
        let node = &nodes[i];
        if t < node.start {
            break;
        }
        let elapsed = (t - node.start).max(0.0);
        let raw_line = (elapsed / node.line_dur).clamp(0.0, 1.0) as f32;
        if raw_line < 1.0 {
            animating = true;
        }
        let line_t = theme::ease_in_out(raw_line);
        if line_t <= 0.001 {
            continue;
        }

        let dot_start = node.line_dur * 0.72;
        let dot_dur = (node.line_dur * 0.45).max(0.08);
        let dot_t = theme::ease_out(((elapsed - dot_start) / dot_dur).clamp(0.0, 1.0) as f32);

        let from = nodes[i - 1].dot;
        let to = node.dot;
        let delta = to - from;
        let dist = delta.length();
        if dist <= 1.0 {
            continue;
        }
        let dir = delta / dist;
        let prev_r = if active_idx == Some(i - 1) { active_dot_r } else { base_dot_r };
        let cur_r = if active_idx == Some(i) { active_dot_r } else { base_dot_r };

        let trim_start = (prev_r + 0.6).min(dist * 0.25);
        let full_end = to - dir * (cur_r * dot_t + 0.5).min(dist * 0.25);
        let start_pt = from + dir * trim_start;
        let end_pt = start_pt.lerp(full_end, line_t);
        if start_pt.distance_sq(end_pt) <= 0.25 {
            continue;
        }

        let age = active_idx.map_or(0, |a| a.saturating_sub(i));
        let recency_alpha = age_factor(age, 26, 56, 0.84, 0.46);
        let stop = palette.at(node.palette_phase);
        painter.line_segment([start_pt, end_pt], Stroke::new(stroke_w, theme::with_alpha(stop.line, recency_alpha * stage2_alpha)));
    }

    // Pass 2: dark constellation dots and lyric word labels.
    for (i, node) in nodes.iter().enumerate() {
        if t < node.start {
            break;
        }
        let elapsed = (t - node.start).max(0.0);
        let (dot_t, word_t) = if i == 0 {
            (
                theme::ease_out((elapsed / 0.28).clamp(0.0, 1.0) as f32),
                theme::ease_out(((elapsed - 0.05) / 0.26).clamp(0.0, 1.0) as f32),
            )
        } else {
            let dot_start = node.line_dur * 0.72;
            let dot_dur = (node.line_dur * 0.45).max(0.08);
            let word_start = node.line_dur * 0.78;
            let word_dur = ((node.next_start - node.start) * 0.35).clamp(0.10, 0.26);
            (
                theme::ease_out(((elapsed - dot_start) / dot_dur).clamp(0.0, 1.0) as f32),
                theme::ease_out(((elapsed - word_start) / word_dur).clamp(0.0, 1.0) as f32),
            )
        };
        if dot_t < 1.0 || word_t < 1.0 {
            animating = true;
        }

        let is_active = active_idx == Some(i);
        let age = active_idx.map_or(0, |a| a.saturating_sub(i));
        let stop = palette.at(node.palette_phase);

        if dot_t > 0.001 {
            let target_r = if is_active { active_dot_r } else { base_dot_r };
            let r = target_r * (0.45 + 0.55 * dot_t);
            let dot_alpha = age_factor(age, 28, 64, 1.0, 0.66) * dot_t * stage2_alpha;
            painter.circle_filled(node.dot, r, theme::with_alpha(stop.dot, dot_alpha));
        }

        if word_t > 0.001 {
            let hold_bright = if is_active {
                1.0
            } else {
                let since_end = (t - node.end.max(node.start)).max(0.0);
                (1.0 - (since_end / 0.55) as f32).clamp(0.0, 1.0)
            };
            if hold_bright > 0.0 && hold_bright < 1.0 {
                animating = true;
            }
            let word_color = theme::lerp_color(stop.word, stop.word_active, hold_bright);
            let word_alpha = age_factor(age, 20, 52, 0.94, 0.42) * word_t * stage2_alpha;
            let rise = vec2(0.0, 3.0 * (1.0 - word_t));
            painter.galley_with_override_text_color(
                node.label_rect.min + rise,
                node.galley.clone(),
                theme::with_alpha(word_color, word_alpha),
            );
        }
    }

    // While playing, wake just in time when the next lyric word begins after an instrumental gap.
    if playing
        && !animating
        && let Some(next_node) = nodes.get(active_idx.map_or(0, |i| i + 1))
    {
        let wait = (next_node.start - t).max(0.01);
        ui.ctx().request_repaint_after(Duration::from_secs_f64(wait.min(0.5)));
    }

    animating
}

fn age_factor(age: usize, full_until: usize, settled_at: usize, fresh: f32, aged: f32) -> f32 {
    if age <= full_until {
        fresh
    } else if age >= settled_at {
        aged
    } else {
        let k = (age - full_until) as f32 / (settled_at - full_until).max(1) as f32;
        egui::lerp(fresh..=aged, theme::ease_in_out(k))
    }
}

fn paint_quiet_notice(ui: &Ui, rect: Rect, text: &str, palette: &Palette, alpha: f32) {
    if alpha <= 0.001 {
        return;
    }
    let font_px = (rect.width().min(rect.height()) * 0.020).clamp(14.0, 20.0);
    let font = theme::weighted(crate::preset::Weight::Medium, font_px);
    let color = theme::with_alpha(palette.stops[0].word, alpha);
    let g = widgets::galley_wrapped(ui, text, font, color, rect.width() * 0.72, 2);
    ui.painter().galley_with_override_text_color(rect.center() - g.size() * 0.5, g, color);
}

fn top_hover_controls(app: &mut App, ui: &mut Ui, rect: Rect, track: &crate::model::Track, now: f64) {
    let ctx = ui.ctx().clone();
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let moved = match (pointer, app.constellation.last_pointer_pos) {
        (Some(p), Some(prev)) => p.distance_sq(prev) > 1.0,
        _ => super::pointer_hide::stirred(&ctx),
    };
    app.constellation.last_pointer_pos = pointer;
    if moved {
        app.constellation.pointer_moved_at = Some(now);
    }

    let in_top_strip = pointer.is_some_and(|p| p.y <= rect.top() + 56.0 && rect.contains(p));
    let recently_moved = app.constellation.pointer_moved_at.is_some_and(|t| now - t < 2.2);
    let popup_open = egui::Popup::is_any_open(&ctx);
    let show = popup_open || (in_top_strip && recently_moved);

    if in_top_strip && recently_moved && !popup_open {
        let rem = (2.2 - (now - app.constellation.pointer_moved_at.unwrap_or(now))).max(0.05);
        ctx.request_repaint_after(Duration::from_secs_f64(rem));
    }

    let vis = theme::anim_bool(&ctx, "np-constellation-controls", show, 0.22);
    if vis <= 0.01 {
        return;
    }

    let bar_rect = Rect::from_min_size(pos2(rect.left() + 20.0, rect.top() + 12.0), vec2((rect.width() - 40.0).max(40.0), 38.0));
    let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(bar_rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
    rui.multiply_opacity(vis);
    rui.spacing_mut().item_spacing.x = 8.0;

    let exit = icon_button(&mut rui, icon::SHRINK, 18.0, crate::tr!("player-exit-full-screen"), false);
    if exit.clicked() {
        app.set_fullscreen(&ctx, false);
    }

    let heard = app.playing_track().cloned().unwrap_or_else(|| track.clone());
    let lyrics_menu = !app.no_lyrics();
    super::nowplaying::options_menu(app, &mut rui, &heard, lyrics_menu, false);
}

// ------------------------------------------------------------------ lyrics extraction

fn hash_lyrics(id: &str, l: &Lyrics) -> u64 {
    let mut h = DefaultHasher::new();
    id.hash(&mut h);
    l.provider.key().hash(&mut h);
    l.lines.len().hash(&mut h);
    for line in &l.lines {
        line.start.hash(&mut h);
        line.dur.hash(&mut h);
        line.instrumental.hash(&mut h);
        line.text.hash(&mut h);
        line.parts.len().hash(&mut h);
    }
    h.finish()
}

#[derive(Clone)]
struct RawTok {
    text: String,
    start: f64,
    end: f64,
    space: bool,
}

fn split_part_tokens(p: &Part) -> Vec<RawTok> {
    let mut chunks: Vec<(String, bool)> = Vec::new();
    for c in p.text.chars() {
        let ws = c.is_whitespace();
        match chunks.last_mut() {
            Some((s, w)) if *w == ws => s.push(c),
            _ => chunks.push((c.to_string(), ws)),
        }
    }
    let total: usize = chunks.iter().filter(|(_, w)| !*w).map(|(s, _)| s.chars().count()).sum();
    let mut cursor = 0usize;
    let p_start = p.start as f64;
    let p_dur = p.dur.max(0) as f64;

    chunks
        .into_iter()
        .map(|(text, space)| {
            if space {
                return RawTok { text, start: 0.0, end: 0.0, space: true };
            }
            let n = text.chars().count();
            let (s_ms, e_ms) = if total == 0 {
                (p_start, p_start + p_dur)
            } else {
                (
                    p_start + p_dur * cursor as f64 / total as f64,
                    p_start + p_dur * (cursor + n) as f64 / total as f64,
                )
            };
            cursor += n;
            RawTok { text, start: s_ms / 1000.0, end: e_ms / 1000.0, space: false }
        })
        .collect()
}

fn is_cjk_or_spaceless(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x30FF // Hiragana & Katakana
        | 0x3400..=0x4DBF // CJK Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0x0E00..=0x0E7F // Thai
        | 0x1780..=0x17FF // Khmer
        | 0x1000..=0x109F // Myanmar
    )
}

fn is_punctuation_only(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(char::is_alphanumeric)
}

/// Attaches punctuation-only tokens onto neighboring words so punctuation never becomes a standalone star.
fn merge_punctuation(words: Vec<(String, f64, f64)>) -> Vec<(String, f64, f64)> {
    let mut out: Vec<(String, f64, f64)> = Vec::with_capacity(words.len());
    let mut carry: Option<String> = None;
    for (text, start, end) in words {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if is_punctuation_only(trimmed) {
            if let Some(prev) = out.last_mut() {
                prev.0.push_str(trimmed);
                prev.2 = prev.2.max(end);
            } else {
                let prefix = carry.get_or_insert_with(String::new);
                prefix.push_str(trimmed);
            }
            continue;
        }
        let mut combined = trimmed.to_owned();
        if let Some(p) = carry.take() {
            combined = format!("{p}{combined}");
        }
        out.push((combined, start, end));
    }
    out
}

fn split_spaceless_word(text: &str, start: f64, end: f64) -> Vec<(String, f64, f64)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 2 || !chars.iter().any(|&c| is_cjk_or_spaceless(c)) {
        return vec![(text.to_owned(), start, end)];
    }
    let dur = (end - start).max(0.0);
    let n = chars.len() as f64;
    let raw = chars
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let s = start + dur * i as f64 / n;
            let e = start + dur * (i + 1) as f64 / n;
            (c.to_string(), s, e)
        })
        .collect();
    merge_punctuation(raw)
}

fn extract_line_words(line: &Line, next_line_start_ms: Option<i32>) -> Vec<(String, f64, f64)> {
    if !line.parts.is_empty() {
        let has_main = line.parts.iter().any(|p| !p.bg && !p.text.trim().is_empty());
        let stream: Vec<&Part> = line.parts.iter().filter(|p| p.bg == !has_main).collect();
        let toks: Vec<RawTok> = stream.into_iter().flat_map(split_part_tokens).collect();
        let has_spaces = toks.iter().any(|t| t.space);
        let spaceless_script = !has_spaces && toks.iter().any(|t| t.text.chars().any(is_cjk_or_spaceless));

        let mut words: Vec<(String, f64, f64)> = Vec::new();
        if spaceless_script {
            for t in toks {
                if !t.space {
                    words.extend(split_spaceless_word(&t.text, t.start, t.end));
                }
            }
        } else {
            let mut cur_text = String::new();
            let mut cur_start = 0.0f64;
            let mut cur_end = 0.0f64;
            for t in toks {
                if t.space {
                    if !cur_text.is_empty() {
                        words.push((std::mem::take(&mut cur_text), cur_start, cur_end));
                    }
                    continue;
                }
                if cur_text.is_empty() {
                    cur_start = t.start;
                    cur_end = t.end;
                } else {
                    cur_start = cur_start.min(t.start);
                    cur_end = cur_end.max(t.end);
                }
                cur_text.push_str(&t.text);
            }
            if !cur_text.is_empty() {
                words.push((cur_text, cur_start, cur_end));
            }
        }
        let merged = merge_punctuation(words);
        if !merged.is_empty() {
            return merged;
        }
    }

    // Line-synced fallback: distribute words across the line's singing duration,
    // bounded by the next line's timestamp and natural cadence over long instrumental gaps.
    let raw_words: Vec<String> = line.text.split_whitespace().map(str::to_owned).collect();
    if raw_words.is_empty() {
        return Vec::new();
    }
    let line_start = line.start as f64 / 1000.0;
    let next_start = next_line_start_ms
        .map(|ms| ms as f64 / 1000.0)
        .unwrap_or_else(|| (line.start + line.dur.max(800)) as f64 / 1000.0);
    let raw_dur = if line.dur > 0 {
        (line.dur as f64 / 1000.0).min((next_start - line_start).max(0.25))
    } else {
        (next_start - line_start).max(0.8)
    };

    let mut units: Vec<String> = Vec::new();
    for w in raw_words {
        if w.chars().count() > 2 && w.chars().any(is_cjk_or_spaceless) {
            for (piece, _, _) in split_spaceless_word(&w, 0.0, 0.0) {
                units.push(piece);
            }
        } else {
            units.push(w);
        }
    }
    let units = merge_punctuation(units.into_iter().map(|u| (u, 0.0, 0.0)).collect());
    if units.is_empty() {
        return Vec::new();
    }

    let est_sung = (units.len() as f64 * 0.44 + 0.30).clamp(0.50, 5.5);
    let usable = raw_dur.min(est_sung).max(0.25);
    let span = usable * 0.88;
    let total_weight: usize = units.iter().map(|(w, _, _)| w.chars().count().max(2)).sum();
    let mut cursor = 0usize;

    units
        .into_iter()
        .map(|(w, _, _)| {
            let weight = w.chars().count().max(2);
            let s = line_start + span * (cursor as f64 / total_weight.max(1) as f64);
            cursor += weight;
            let e = line_start + span * (cursor as f64 / total_weight.max(1) as f64);
            (w, s, e.max(s + 0.06))
        })
        .collect()
}

fn extract_words(lyrics: &Lyrics) -> Vec<WordSpec> {
    if lyrics.sync == Sync::None {
        return Vec::new();
    }
    let mut raw: Vec<(String, f64, f64, usize)> = Vec::new();
    for (li, line) in lyrics.lines.iter().enumerate() {
        if line.instrumental || line.text.trim().is_empty() {
            continue;
        }
        let next_ms = lyrics.lines.get(li + 1).map(|l| l.start);
        for (text, start, end) in extract_line_words(line, next_ms) {
            raw.push((text, start, end, li));
        }
    }

    // Guarantee monotonically increasing start timestamps so the sequential star chain never backtracks.
    let mut prev_start = f64::NEG_INFINITY;
    for item in &mut raw {
        if item.1 <= prev_start {
            item.1 = prev_start + 0.002;
        }
        if item.2 < item.1 {
            item.2 = item.1 + 0.05;
        }
        prev_start = item.1;
    }

    let n = raw.len();
    (0..n)
        .map(|i| {
            let (ref text, start, end, line_idx) = raw[i];
            let next_start = raw.get(i + 1).map_or_else(|| end.max(start + 0.4), |nxt| nxt.1);
            let line_dur = if i == 0 {
                0.0
            } else {
                let avail = (next_start - start).max(0.06);
                (avail * 0.42).clamp(0.06, 0.38)
            };
            WordSpec {
                text: text.clone(),
                start,
                end,
                next_start,
                line_idx,
                line_dur,
            }
        })
        .collect()
}

// ------------------------------------------------------------------ layout & spatial placement

fn layout_word_galley(ui: &Ui, text: &str, font: &FontId) -> Arc<Galley> {
    if crate::bidi::has_rtl(text) {
        ui.fonts_mut(|f| f.layout_job(crate::bidi::job(text, font.clone(), Color32::WHITE)))
    } else {
        ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE))
    }
}

fn build_nodes(ui: &Ui, rect: Rect, seed: u64, font_px: f32, specs: &[WordSpec]) -> Vec<Node> {
    if specs.is_empty() {
        return Vec::new();
    }
    let font = theme::lyric_font("", crate::preset::Weight::Medium, font_px);
    let galleys: Vec<Arc<Galley>> = specs.iter().map(|s| layout_word_galley(ui, &s.text, &font)).collect();
    let sizes: Vec<Vec2> = galleys.iter().map(|g| g.size()).collect();
    let placements = place_constellation(rect, seed, specs, &sizes);

    specs
        .iter()
        .zip(galleys)
        .zip(placements)
        .map(|((spec, galley), (dot, label_rect))| Node {
            galley,
            dot,
            label_rect,
            start: spec.start,
            end: spec.end,
            next_start: spec.next_start,
            line_dur: spec.line_dur,
            palette_phase: (spec.line_idx as f32 * 0.37) % 3.0,
        })
        .collect()
}

/// Deterministic seeded PRNG (`SplitMix64`) so positions remain identical across redraws, pause, and seek.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }
}

fn place_constellation(rect: Rect, seed: u64, specs: &[WordSpec], word_sizes: &[Vec2]) -> Vec<(Pos2, Rect)> {
    let margin_x = (rect.width() * 0.065).clamp(24.0, 120.0).min(rect.width() * 0.25);
    let margin_y = (rect.height() * 0.10).clamp(28.0, 110.0).min(rect.height() * 0.25);
    let canvas = rect.shrink2(vec2(margin_x, margin_y));
    let safe_label_bounds = rect.shrink2(vec2((margin_x * 0.45).max(12.0), (margin_y * 0.45).max(14.0)));
    let min_dim = canvas.width().min(canvas.height()).max(80.0);

    const GX: usize = 8;
    const GY: usize = 5;
    let mut density = [[0u16; GX]; GY];
    let cell_of = |p: Pos2| -> (usize, usize) {
        let nx = ((p.x - canvas.left()) / canvas.width().max(1.0)).clamp(0.0, 0.999);
        let ny = ((p.y - canvas.top()) / canvas.height().max(1.0)).clamp(0.0, 0.999);
        ((nx * GX as f32) as usize, (ny * GY as f32) as usize)
    };

    let mut rng = Rng(seed ^ 0x517C_C1B7_2722_0A95);
    let mut out: Vec<(Pos2, Rect)> = Vec::with_capacity(specs.len());
    let mut prev_dir: Option<Vec2> = None;

    for (i, (spec, &wsize)) in specs.iter().zip(word_sizes).enumerate() {
        let dot_gap = 10.5;
        let clamped_dot = |p: Pos2| pos2(p.x.clamp(canvas.left(), canvas.right()), p.y.clamp(canvas.top(), canvas.bottom()));

        let best = if i == 0 {
            let p = pos2(
                canvas.left() + canvas.width() * rng.range(0.18, 0.82),
                canvas.top() + canvas.height() * rng.range(0.18, 0.82),
            );
            let lr = best_label_for_dot(p, wsize, dot_gap, &safe_label_bounds, None, &out, &mut rng);
            (p, lr)
        } else {
            let prev_dot = out[i - 1].0;
            let new_line = spec.line_idx != specs[i - 1].line_idx;
            let (step_min, step_max) = if new_line {
                ((min_dim * 0.14).max(76.0), (min_dim * 0.48).max(150.0))
            } else {
                let min_s = (min_dim * 0.085).max(52.0).max(wsize.x * 0.45 + 24.0);
                let max_s = (min_dim * 0.30).max(min_s + 56.0);
                (min_s, max_s)
            };

            let mut best_score = f32::INFINITY;
            let mut best_pair = (prev_dot, Rect::from_min_size(prev_dot, wsize));

            for c in 0..64 {
                let candidate_dot = if c < 42 {
                    let angle = rng.range(0.0, std::f32::consts::TAU);
                    let extra = if c % 7 == 0 { 1.32 } else { 1.0 };
                    let dist = rng.range(step_min, step_max) * extra;
                    clamped_dot(prev_dot + Vec2::angled(angle) * dist)
                } else {
                    clamped_dot(pos2(
                        canvas.left() + canvas.width() * rng.f32(),
                        canvas.top() + canvas.height() * rng.f32(),
                    ))
                };

                let seg = candidate_dot - prev_dot;
                let seg_len = seg.length();
                if seg_len < 22.0 && c < 60 {
                    continue;
                }
                let seg_dir = if seg_len > 1.0 { seg / seg_len } else { Vec2::X };

                let label_rect = best_label_for_dot(
                    candidate_dot,
                    wsize,
                    dot_gap,
                    &safe_label_bounds,
                    Some((prev_dot, candidate_dot)),
                    &out,
                    &mut rng,
                );

                let mut score = 0.0f32;
                // Keep labels inside safe screen margins.
                if !safe_label_bounds.contains_rect(label_rect) {
                    score += 18_000.0;
                }

                // Prefer organic step sizes and avoid sharp backtracking onto the previous segment.
                if seg_len < step_min * 0.75 {
                    score += (step_min * 0.75 - seg_len) * 28.0;
                }
                if let Some(pd) = prev_dir {
                    let dot = pd.dot(seg_dir);
                    if dot < -0.82 {
                        score += 700.0 * (-dot - 0.82);
                    }
                }

                // Avoid clustering too densely in one sky cell.
                let (cx, cy) = cell_of(candidate_dot);
                score += f32::from(density[cy][cx]) * 190.0;

                // Score dot spacing, word-word overlap, word-dot overlap, and word-line crossings.
                let recent_start = out.len().saturating_sub(65);
                let mid_start = out.len().saturating_sub(180);
                let expanded_label = label_rect.expand(6.0);

                for (j, &(od, olr)) in out.iter().enumerate() {
                    let dd = candidate_dot.distance(od);
                    if dd < 26.0 {
                        let w = if j >= recent_start { 420.0 } else { 180.0 };
                        score += (26.0 - dd) * w;
                    }
                    if expanded_label.contains(od) {
                        score += if j >= recent_start { 4_500.0 } else { 1_600.0 };
                    }
                    let inter = expanded_label.intersect(olr.expand(5.0));
                    if inter.is_positive() {
                        let area = inter.width() * inter.height();
                        let weight = if j >= recent_start {
                            12_000.0 + area * 12.0
                        } else if j >= mid_start {
                            2_400.0 + area * 3.0
                        } else {
                            520.0 + area * 0.5
                        };
                        score += weight;
                    }
                    // Penalize the new connecting segment cutting directly across recent words.
                    if j >= recent_start && segment_intersects_rect(prev_dot, candidate_dot, olr.expand(2.0)) {
                        score += 950.0;
                    }
                }

                // Penalize placing the new label on top of recent connecting lines.
                let line_check_start = out.len().saturating_sub(42).max(1);
                for k in line_check_start..out.len() {
                    if segment_intersects_rect(out[k - 1].0, out[k].0, label_rect.expand(2.0)) {
                        score += 1_100.0;
                    }
                }
                if segment_intersects_rect(prev_dot, candidate_dot, label_rect.expand(2.0)) {
                    score += 2_200.0;
                }

                if score < best_score {
                    best_score = score;
                    best_pair = (candidate_dot, label_rect);
                }
            }

            let seg = best_pair.0 - prev_dot;
            if seg.length() > 1.0 {
                prev_dir = Some(seg.normalized());
            }
            best_pair
        };

        let (cx, cy) = cell_of(best.0);
        density[cy][cx] = density[cy][cx].saturating_add(1);
        out.push(best);
    }

    out
}

fn best_label_for_dot(
    dot: Pos2,
    size: Vec2,
    gap: f32,
    bounds: &Rect,
    incoming: Option<(Pos2, Pos2)>,
    existing: &[(Pos2, Rect)],
    rng: &mut Rng,
) -> Rect {
    let diag = gap * 0.78;
    let jx = rng.range(-2.0, 2.0);
    let jy = rng.range(-2.0, 2.0);
    let candidates = [
        pos2(dot.x - size.x * 0.5 + jx, dot.y - gap - size.y),      // Above
        pos2(dot.x - size.x * 0.5 + jx, dot.y + gap),               // Below
        pos2(dot.x + gap + 2.0, dot.y - size.y * 0.5 + jy),         // Right
        pos2(dot.x - gap - 2.0 - size.x, dot.y - size.y * 0.5 + jy),// Left
        pos2(dot.x + diag, dot.y - diag - size.y),                  // Above-Right
        pos2(dot.x - diag - size.x, dot.y - diag - size.y),         // Above-Left
        pos2(dot.x + diag, dot.y + diag),                           // Below-Right
        pos2(dot.x - diag - size.x, dot.y + diag),                  // Below-Left
    ];

    let start_rot = (rng.next_u64() as usize) % candidates.len();
    let recent_start = existing.len().saturating_sub(60);
    let check_start = existing.len().saturating_sub(160);
    let mut best_rect = Rect::from_min_size(candidates[start_rot], size);
    let mut best_pen = f32::INFINITY;

    for step in 0..candidates.len() {
        let idx = (start_rot + step) % candidates.len();
        let r = Rect::from_min_size(candidates[idx], size);
        let mut pen = step as f32 * 4.0;
        if !bounds.contains_rect(r) {
            pen += 12_000.0;
        }
        if let Some((a, b)) = incoming
            && segment_intersects_rect(a, b, r.expand(2.0))
        {
            pen += 2_500.0;
        }
        for (j, &(od, olr)) in existing.iter().enumerate().skip(check_start) {
            let recent = j >= recent_start;
            if r.expand(4.0).contains(od) {
                pen += if recent { 3_500.0 } else { 1_200.0 };
            }
            let inter = r.expand(5.0).intersect(olr.expand(4.0));
            if inter.is_positive() {
                let area = inter.width() * inter.height();
                pen += if recent { 8_000.0 + area * 8.0 } else { 1_800.0 + area * 2.5 };
            }
        }
        if pen < best_pen {
            best_pen = pen;
            best_rect = r;
        }
    }
    best_rect
}

fn segment_intersects_rect(a: Pos2, b: Pos2, rect: Rect) -> bool {
    if rect.contains(a) || rect.contains(b) {
        return true;
    }
    let min_x = a.x.min(b.x);
    let max_x = a.x.max(b.x);
    let min_y = a.y.min(b.y);
    let max_y = a.y.max(b.y);
    if max_x < rect.left() || min_x > rect.right() || max_y < rect.top() || min_y > rect.bottom() {
        return false;
    }
    // Liang-Barsky clip against [rect.left..rect.right] × [rect.top..rect.bottom].
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    for (p, q) in [
        (-dx, a.x - rect.left()),
        (dx, rect.right() - a.x),
        (-dy, a.y - rect.top()),
        (dy, rect.bottom() - a.y),
    ] {
        if p.abs() < 1e-6 {
            if q < 0.0 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return false;
                }
                t0 = t0.max(r);
            } else {
                if r < t0 {
                    return false;
                }
                t1 = t1.min(r);
            }
        }
    }
    t0 <= t1
}

// ------------------------------------------------------------------ album-derived color math

fn derive_stop(base: Color32) -> ColorStop {
    let (h, s, _) = rgb_to_hsl(base);
    let is_neutral = s < 0.10;
    let s_dot = if is_neutral { s.min(0.08) } else { s.clamp(0.42, 0.76) };
    let s_line = if is_neutral { s.min(0.08) } else { s.clamp(0.32, 0.66) };
    let s_word = if is_neutral { s.min(0.06) } else { s.clamp(0.16, 0.42) };

    ColorStop {
        dot: color_with_luminance(h, s_dot, 0.080),
        line: color_with_luminance(h, s_line, 0.28),
        word: color_with_luminance(h, s_word, 0.47),
        word_active: color_with_luminance(h, (s_word * 0.85).min(0.35), 0.72),
    }
}

fn relative_luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let s = v as f32 / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

fn color_with_luminance(h: f32, s: f32, target_y: f32) -> Color32 {
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        let c = hsl_to_rgb(h, s, mid);
        if relative_luminance(c) < target_y {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hsl_to_rgb(h, s, 0.5 * (lo + hi))
}

fn rgb_to_hsl(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let d = max - min;
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Color32 {
    if s <= 1e-5 {
        let v = (l * 255.0).clamp(0.0, 255.0).round() as u8;
        return Color32::from_rgb(v, v, v);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hk = h.rem_euclid(360.0) / 360.0;
    let ch = |t: f32| -> u8 {
        let t = t.rem_euclid(1.0);
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).clamp(0.0, 255.0).round() as u8
    };
    Color32::from_rgb(ch(hk + 1.0 / 3.0), ch(hk), ch(hk - 1.0 / 3.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::{Line, Lyrics, Part, Provider, Sync};

    #[test]
    fn derived_colors_always_keep_dots_darker_than_lines_and_visible_on_black() {
        let samples = [
            Color32::from_rgb(35, 90, 230),   // blue
            Color32::from_rgb(150, 50, 220),  // purple
            Color32::from_rgb(220, 40, 55),   // red
            Color32::from_rgb(35, 185, 85),   // green
            Color32::from_rgb(235, 200, 35),  // yellow
            Color32::from_rgb(140, 140, 140), // greyscale
            Color32::from_rgb(255, 0, 255),   // extreme neon
        ];
        for c in samples {
            let stop = derive_stop(c);
            let yd = relative_luminance(stop.dot);
            let yl = relative_luminance(stop.line);
            let yw = relative_luminance(stop.word);
            let ya = relative_luminance(stop.word_active);
            assert!((0.035..=0.085).contains(&yd), "dot out of range for {c:?}: {yd}");
            assert!(yl > yd * 2.5, "line must be much lighter than dot for {c:?}: dot={yd}, line={yl}");
            assert!(yw > yl, "word must be higher luminance than line: line={yl}, word={yw}");
            assert!(ya > yw, "active word must be brighter than rest word");
            // Line should not collapse to pure white.
            assert!(yl < 0.45, "line too close to white for {c:?}: {yl}");
        }
    }

    #[test]
    fn intro_alpha_matches_timeline() {
        assert_eq!(intro_alpha(0.0), 0.0);
        assert!(intro_alpha(0.25) > 0.3 && intro_alpha(0.25) < 0.99);
        assert_eq!(intro_alpha(0.50), 1.0);
        assert_eq!(intro_alpha(2.99), 1.0);
        assert!(intro_alpha(3.35) > 0.2 && intro_alpha(3.35) < 0.8);
        assert_eq!(intro_alpha(3.70), 0.0);
        assert_eq!(intro_alpha(10.0), 0.0);
    }

    #[test]
    fn word_extraction_merges_syllables_keeps_punctuation_and_skips_instrumentals() {
        let lyrics = Lyrics {
            lines: vec![
                Line {
                    start: 1000,
                    dur: 2000,
                    text: "We're under?".into(),
                    parts: vec![
                        Part { start: 1000, dur: 400, text: "We're ".into(), bg: false },
                        Part { start: 1400, dur: 400, text: "un".into(), bg: false },
                        Part { start: 1800, dur: 600, text: "der?".into(), bg: false },
                        Part { start: 1500, dur: 500, text: "(oh)".into(), bg: true },
                    ],
                    ..Default::default()
                },
                Line {
                    start: 3500,
                    dur: 6000,
                    text: String::new(),
                    instrumental: true,
                    ..Default::default()
                },
                Line {
                    start: 9500,
                    dur: 1500,
                    text: "stars , tonight!".into(),
                    parts: vec![],
                    ..Default::default()
                },
            ],
            sync: Sync::Word,
            provider: Provider::BLyricsRich,
            language: None,
            songwriters: vec![],
            unison: None,
        };
        let words = extract_words(&lyrics);
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, vec!["We're", "under?", "stars,", "tonight!"]);
        assert!((words[0].start - 1.0).abs() < 1e-6);
        assert!((words[1].start - 1.4).abs() < 1e-6);
        assert!((words[1].end - 2.4).abs() < 1e-6);
        assert!(words[2].start >= 9.5 && words[3].start > words[2].start);
    }

    #[test]
    fn placement_is_deterministic_in_bounds_and_non_overlapping_for_song_phrase() {
        let specs: Vec<WordSpec> = ["We", "are", "under", "the", "same", "stars", "tonight", "drifting", "slow"]
            .iter()
            .enumerate()
            .map(|(i, w)| WordSpec {
                text: (*w).to_owned(),
                start: i as f64 * 0.5,
                end: i as f64 * 0.5 + 0.4,
                next_start: (i + 1) as f64 * 0.5,
                line_idx: i / 4,
                line_dur: if i == 0 { 0.0 } else { 0.2 },
            })
            .collect();
        let sizes: Vec<Vec2> = specs.iter().map(|s| vec2(s.text.len() as f32 * 12.0, 24.0)).collect();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));
        let p1 = place_constellation(screen, 42, &specs, &sizes);
        let p2 = place_constellation(screen, 42, &specs, &sizes);
        assert_eq!(p1, p2, "constellation placement must be deterministic");
        for (i, (dot, lr)) in p1.iter().enumerate() {
            assert!(screen.contains(*dot), "dot {i} out of screen");
            assert!(screen.contains_rect(*lr), "label {i} out of screen");
            for (j, (od, olr)) in p1.iter().enumerate() {
                if i == j {
                    continue;
                }
                assert!(dot.distance(*od) > 20.0, "dots {i} and {j} too close");
                assert!(!lr.intersects(*olr), "labels {i} and {j} overlapped: {lr:?} vs {olr:?}");
            }
        }
    }

    #[test]
    fn standard_window_stage_bounds_leave_top_chrome_headroom() {
        let content = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 724.0));
        let (win_inset, win_stage) = stage_bounds(content, false);
        assert!(win_inset >= 40.0);
        assert_eq!(win_stage.top(), win_inset);
        assert_eq!(win_stage.bottom(), content.bottom());

        let (fs_inset, fs_stage) = stage_bounds(content, true);
        assert_eq!(fs_inset, 0.0);
        assert_eq!(fs_stage, content);

        let tiny = Rect::from_min_size(Pos2::ZERO, vec2(200.0, 20.0));
        let (_, tiny_stage) = stage_bounds(tiny, false);
        assert!(tiny_stage.top() >= tiny.top() && tiny_stage.height() >= 0.0);
    }
}
