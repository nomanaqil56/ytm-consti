//! Now Playing constellation experience (standard Now Playing window & fullscreen):
//! Stage 1: pure `#000000` cinematic album artwork + song title introduction (~3 s + fade-out).
//! Stage 2: pure `#000000` compact centered lyric constellations in a restrained warm gold/amber
//! palette with tiny four-point stars, deep crimson active star accent, subtle dark amber lines,
//! typographic size hierarchy, generous negative space, and smooth phrase fades.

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

/// Restrained reference colors anchoring the constellation palette regardless of album art hue.
const REF_GOLD_PROMINENT: Color32 = Color32::from_rgb(0xC9, 0xA4, 0x5C); // #C9A45C
const REF_GOLD_MUTED: Color32 = Color32::from_rgb(0x92, 0x75, 0x43);     // #927543
const REF_LINE_AMBER: Color32 = Color32::from_rgb(0x5D, 0x48, 0x2A);     // #5D482A
const REF_STAR_GOLD: Color32 = Color32::from_rgb(0xC6, 0xA4, 0x5A);      // #C6A45A
const REF_STAR_ACTIVE: Color32 = Color32::from_rgb(0xA8, 0x00, 0x12);    // #A80012
const REF_GOLD_ACTIVE: Color32 = Color32::from_rgb(0xD2, 0xB1, 0x6D);    // #D2B16D
const REF_BORDER_CRIMSON: Color32 = Color32::from_rgb(0x5A, 0x07, 0x10); // subtle dark red perimeter

/// Default warm neutral base used when no cover art is decoded yet.
const FALLBACK_BASE: [Color32; 3] = [REF_GOLD_PROMINENT, REF_GOLD_MUTED, REF_STAR_GOLD];

/// Derived color set for one stop of the constellation: warm gold stars, dark crimson active star,
/// dark amber hairlines, and hierarchical warm golden typography.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ColorStop {
    star: Color32,
    star_active: Color32,
    line: Color32,
    word_muted: Color32,
    word_prominent: Color32,
    word_active: Color32,
    border: Color32,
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
                star: theme::lerp_color(a.stops[i].star, b.stops[i].star, t),
                star_active: theme::lerp_color(a.stops[i].star_active, b.stops[i].star_active, t),
                line: theme::lerp_color(a.stops[i].line, b.stops[i].line, t),
                word_muted: theme::lerp_color(a.stops[i].word_muted, b.stops[i].word_muted, t),
                word_prominent: theme::lerp_color(a.stops[i].word_prominent, b.stops[i].word_prominent, t),
                word_active: theme::lerp_color(a.stops[i].word_active, b.stops[i].word_active, t),
                border: theme::lerp_color(a.stops[i].border, b.stops[i].border, t),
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
            star: theme::lerp_color(a.star, b.star, t),
            star_active: theme::lerp_color(a.star_active, b.star_active, t),
            line: theme::lerp_color(a.line, b.line, t),
            word_muted: theme::lerp_color(a.word_muted, b.word_muted, t),
            word_prominent: theme::lerp_color(a.word_prominent, b.word_prominent, t),
            word_active: theme::lerp_color(a.word_active, b.word_active, t),
            border: theme::lerp_color(a.border, b.border, t),
        }
    }
}

/// Visual hierarchy role for one word in a lyrical batch, stable across the entire batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordRole {
    Anchor,
    Supporting,
    Minor,
}

/// Word event extracted from synchronized lyrics before spatial layout.
#[derive(Clone, Debug)]
struct WordSpec {
    text: String,
    start: f64,
    end: f64,
    next_start: f64,
    line_dur: f64,
}

/// Sequential lyric phrase batch before layout, carrying exact hold and fade timings.
#[derive(Clone, Debug)]
struct BatchSpec {
    words: Vec<WordSpec>,
    first_start: f64,
    fade_start: f64,
    fade_end: f64,
}

/// Laid-out constellation node with deterministic position, role, and cached text galley.
struct Node {
    galley: Arc<Galley>,
    role: WordRole,
    dot: Pos2,
    label_rect: Rect,
    start: f64,
    end: f64,
    next_start: f64,
    line_dur: f64,
}

/// Precomputed single lyrical batch with its composed non-overlapping constellation geometry.
struct Batch {
    nodes: Vec<Node>,
    first_start: f64,
    fade_start: f64,
    fade_end: f64,
    palette_phase: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LayoutKey {
    lyrics_hash: u64,
    canvas_w: i32,
    canvas_h: i32,
    fonts_gen: u32,
}

/// Theme-isolated Now Playing constellation state, reset on exit.
#[derive(Default)]
pub struct State {
    active_track_id: Option<String>,
    intro_started_at: Option<f64>,
    palette_key: Option<(String, bool, [Color32; 3])>,
    current_palette: Palette,
    target_palette: Palette,
    palette_last_t: Option<f64>,
    layout_key: Option<LayoutKey>,
    batches: Vec<Batch>,
    pointer_moved_at: Option<f64>,
    last_pointer_pos: Option<Pos2>,
}

impl State {
    /// Releases constellation state and cached galleys when closing Now Playing.
    pub fn reset(&mut self) {
        if self.active_track_id.is_some() || !self.batches.is_empty() || self.intro_started_at.is_some() {
            *self = Self::default();
        }
    }
}

/// Renders the Now Playing constellation experience on pure `#000000` inside `rect`:
/// Stage 1 centered album artwork & title intro, followed by Stage 2 composed constellation batches.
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
        app.constellation.batches.clear();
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
        near(x.star, y.star)
            && near(x.star_active, y.star_active)
            && near(x.line, y.line)
            && near(x.word_muted, y.word_muted)
            && near(x.word_prominent, y.word_prominent)
            && near(x.word_active, y.word_active)
            && near(x.border, y.border)
    })
}

fn paint_constellation(app: &mut App, ui: &mut Ui, rect: Rect, track: &crate::model::Track, now: f64, stage2_alpha: f32) {
    paint_stage_border(ui, rect, &app.constellation.current_palette, stage2_alpha);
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
    let lyrics_hash = hash_lyrics(lyrics_id, lyrics);
    let key = LayoutKey {
        lyrics_hash,
        canvas_w: rect.width().round() as i32,
        canvas_h: rect.height().round() as i32,
        fonts_gen: theme::fonts_generation(),
    };

    if app.constellation.layout_key != Some(key) {
        let specs = extract_batches(lyrics);
        app.constellation.batches = build_batches(ui, rect, lyrics_hash, &specs);
        app.constellation.layout_key = Some(key);
    }

    let batches = &app.constellation.batches;
    if batches.is_empty() {
        return false;
    }

    let Some(batch_idx) = active_batch_index(batches, t) else {
        // Pre-lyric intro or instrumental gap: stay dark and wake cleanly when the next batch begins.
        if playing && let Some(next_b) = batches.iter().find(|b| b.first_start > t) {
            let wait = (next_b.first_start - t).max(0.01);
            ui.ctx().request_repaint_after(Duration::from_secs_f64(wait.min(0.4)));
        }
        return false;
    };

    let batch = &batches[batch_idx];
    let nodes = &batch.nodes;
    if nodes.is_empty() {
        return false;
    }

    let batch_fade = batch_opacity(batch.fade_start, batch.fade_end, t);
    let alpha_scale = (stage2_alpha * batch_fade).clamp(0.0, 1.0);
    if alpha_scale <= 0.001 {
        return playing && t < batch.fade_end;
    }

    let active_idx = nodes.iter().rposition(|n| n.start <= t);
    let palette = app.constellation.current_palette;
    let stop = palette.at(batch.palette_phase);
    let stroke_w = (min_dim * 0.0010).clamp(0.60, 0.90);
    let base_star_r = (min_dim * 0.0033).clamp(2.0, 2.7);
    let active_star_r = (base_star_r * 1.30).clamp(2.6, 3.4);
    let painter = ui.painter();
    let mut animating = t >= batch.fade_start && t < batch.fade_end;

    // Pass 1: thin, subtle dark amber connecting lines within the current batch only.
    for i in 1..nodes.len() {
        let node = &nodes[i];
        if t < node.start {
            break;
        }
        let elapsed = (t - node.start).max(0.0);
        let raw_line = if node.line_dur > 0.001 {
            (elapsed / node.line_dur).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        if raw_line < 1.0 {
            animating = true;
        }
        let line_t = theme::ease_in_out(raw_line);
        if line_t <= 0.001 {
            continue;
        }

        let dot_start = node.line_dur * 0.35;
        let dot_dur = (node.line_dur * 0.44).max(0.09);
        let dot_t = theme::ease_out(((elapsed - dot_start) / dot_dur).clamp(0.0, 1.0) as f32);

        let from = nodes[i - 1].dot;
        let to = node.dot;
        let delta = to - from;
        let dist = delta.length();
        if dist <= 1.0 {
            continue;
        }
        let dir = delta / dist;
        let prev_r = if active_idx == Some(i - 1) { active_star_r } else { base_star_r };
        let cur_r = if active_idx == Some(i) { active_star_r } else { base_star_r };

        let trim_start = (prev_r + 1.1).min(dist * 0.22);
        let full_end = to - dir * (cur_r * dot_t + 1.0).min(dist * 0.22);
        let start_pt = from + dir * trim_start;
        let end_pt = start_pt.lerp(full_end, line_t);
        if start_pt.distance_sq(end_pt) <= 0.25 {
            continue;
        }

        painter.line_segment([start_pt, end_pt], Stroke::new(stroke_w, theme::with_alpha(stop.line, 0.56 * alpha_scale)));
    }

    // Pass 2: tiny four-point stars and warm golden hierarchical lyric words of the active batch.
    for (i, node) in nodes.iter().enumerate() {
        if t < node.start {
            break;
        }
        let elapsed = (t - node.start).max(0.0);
        let (dot_t, word_t) = if i == 0 {
            (
                theme::ease_out((elapsed / 0.22).clamp(0.0, 1.0) as f32),
                theme::ease_out(((elapsed - 0.02) / 0.24).clamp(0.0, 1.0) as f32),
            )
        } else {
            let dot_start = node.line_dur * 0.35;
            let dot_dur = (node.line_dur * 0.44).max(0.09);
            let word_start = node.line_dur * 0.22;
            let word_dur = ((node.next_start - node.start) * 0.38).clamp(0.12, 0.22);
            (
                theme::ease_out(((elapsed - dot_start) / dot_dur).clamp(0.0, 1.0) as f32),
                theme::ease_out(((elapsed - word_start) / word_dur).clamp(0.0, 1.0) as f32),
            )
        };
        if dot_t < 1.0 || word_t < 1.0 {
            animating = true;
        }

        let is_active = active_idx == Some(i);
        if dot_t > 0.001 {
            let target_r = if is_active { active_star_r } else { base_star_r };
            let r = target_r * (0.55 + 0.45 * dot_t);
            let star_a = if is_active { 0.98 } else { 0.88 } * dot_t * alpha_scale;
            let (outer_c, core_c) = if is_active {
                let c = theme::with_alpha(stop.star_active, star_a);
                let inner = theme::with_alpha(theme::lerp_color(stop.star_active, Color32::from_rgb(225, 76, 86), 0.50), star_a);
                (c, inner)
            } else {
                let c = theme::with_alpha(stop.star, star_a);
                let inner = theme::with_alpha(theme::lerp_color(stop.star, stop.word_active, 0.35), star_a);
                (c, inner)
            };
            paint_star(painter, node.dot, r, outer_c, core_c);
        }

        if word_t > 0.001 {
            let hold_bright = if is_active {
                1.0
            } else {
                let since_end = (t - node.end.max(node.start)).max(0.0);
                (1.0 - (since_end / 0.22) as f32).clamp(0.0, 1.0)
            };
            if hold_bright > 0.0 && hold_bright < 1.0 {
                animating = true;
            }
            let (base_c, role_alpha) = match node.role {
                WordRole::Anchor => (stop.word_prominent, 0.95f32),
                WordRole::Supporting => (stop.word_muted, 0.90f32),
                WordRole::Minor => (stop.word_muted, 0.82f32),
            };
            let word_color = theme::lerp_color(base_c, stop.word_active, hold_bright);
            let final_alpha = (role_alpha + (0.98 - role_alpha) * hold_bright) * word_t * alpha_scale;
            let settle = vec2(0.0, 2.0 * (1.0 - word_t));
            painter.galley_with_override_text_color(
                node.label_rect.min + settle,
                node.galley.clone(),
                theme::with_alpha(word_color, final_alpha),
            );
        }
    }

    // Wake cleanly when the next word arrives or the current batch begins fading out.
    if playing && !animating {
        let next_event = nodes
            .get(active_idx.map_or(0, |i| i + 1))
            .map(|n| n.start)
            .filter(|&s| s > t)
            .into_iter()
            .chain((batch.fade_start > t).then_some(batch.fade_start))
            .reduce(f64::min);
        if let Some(ev) = next_event {
            let wait = (ev - t).max(0.01);
            ui.ctx().request_repaint_after(Duration::from_secs_f64(wait.min(0.4)));
        }
    }

    animating
}

fn active_batch_index(batches: &[Batch], t: f64) -> Option<usize> {
    let idx = batches.partition_point(|b| b.first_start <= t);
    let cand = idx.checked_sub(1)?;
    (t < batches[cand].fade_end).then_some(cand)
}

fn batch_opacity(fade_start: f64, fade_end: f64, t: f64) -> f32 {
    if t <= fade_start {
        1.0
    } else if t >= fade_end {
        0.0
    } else {
        1.0 - theme::ease_in_out(((t - fade_start) / (fade_end - fade_start).max(0.01)) as f32)
    }
}

/// Renders a tiny restrained 4-point celestial star polygon without glow or oversized bloom.
fn paint_star(painter: &egui::Painter, center: Pos2, radius: f32, outer_color: Color32, core_color: Color32) {
    let waist = radius * 0.28;
    let pts = [
        pos2(center.x, center.y - radius),        // Top tip
        pos2(center.x + waist, center.y - waist), // Top-Right waist
        pos2(center.x + radius, center.y),        // Right tip
        pos2(center.x + waist, center.y + waist), // Bottom-Right waist
        pos2(center.x, center.y + radius),        // Bottom tip
        pos2(center.x - waist, center.y + waist), // Bottom-Left waist
        pos2(center.x - radius, center.y),        // Left tip
        pos2(center.x - waist, center.y - waist), // Top-Left waist
    ];
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, core_color);
    for p in pts {
        mesh.colored_vertex(p, outer_color);
    }
    for i in 0..8u32 {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 8);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Subtle dark-red rectangular perimeter framing the visual lyric panel without bright neon glow.
fn paint_stage_border(ui: &Ui, rect: Rect, palette: &Palette, stage2_alpha: f32) {
    if stage2_alpha <= 0.01 || rect.width() < 80.0 || rect.height() < 60.0 {
        return;
    }
    let frame = rect.shrink2(vec2(
        (rect.width() * 0.022).clamp(10.0, 28.0),
        (rect.height() * 0.022).clamp(8.0, 20.0),
    ));
    let border_c = palette.stops[0].border;
    let cr = CornerRadius::same(4);
    let painter = ui.painter();
    painter.rect_stroke(frame, cr, Stroke::new(2.2, theme::with_alpha(border_c, 0.14 * stage2_alpha)), egui::StrokeKind::Inside);
    painter.rect_stroke(frame, cr, Stroke::new(0.85, theme::with_alpha(border_c, 0.44 * stage2_alpha)), egui::StrokeKind::Inside);
}

fn paint_quiet_notice(ui: &Ui, rect: Rect, text: &str, palette: &Palette, alpha: f32) {
    if alpha <= 0.001 {
        return;
    }
    let font_px = (rect.width().min(rect.height()) * 0.020).clamp(14.0, 20.0);
    let font = theme::weighted(crate::preset::Weight::Medium, font_px);
    let color = theme::with_alpha(palette.stops[0].word_muted, alpha);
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

fn extract_batches(lyrics: &Lyrics) -> Vec<BatchSpec> {
    if lyrics.sync == Sync::None {
        return Vec::new();
    }

    // Step 1: Collect monotonic words inside each complete lyrical phrase.
    let mut phrases: Vec<Vec<(String, f64, f64)>> = Vec::new();
    let mut prev_start = f64::NEG_INFINITY;
    for (li, line) in lyrics.lines.iter().enumerate() {
        if line.instrumental || (line.text.trim().is_empty() && line.parts.is_empty()) {
            continue;
        }
        let next_ms = lyrics.lines.get(li + 1).map(|l| l.start);
        let mut phrase = Vec::new();
        for (text, mut start, mut end) in extract_line_words(line, next_ms) {
            if start <= prev_start {
                start = prev_start + 0.004;
            }
            if end < start + 0.06 {
                end = start + 0.06;
            }
            prev_start = start;
            phrase.push((text, start, end));
        }
        if !phrase.is_empty() {
            phrases.push(phrase);
        }
    }

    // Step 2: Split overly long phrases gracefully at punctuation or pauses (default 1..=10, max 15).
    let mut split_phrases: Vec<Vec<(String, f64, f64)>> = Vec::with_capacity(phrases.len());
    for phrase in phrases {
        split_long_phrase(phrase, &mut split_phrases);
    }

    // Step 3: Coalesce consecutive micro-phrases (<= 2 words closely following) into balanced batches.
    let mut grouped: Vec<Vec<(String, f64, f64)>> = Vec::with_capacity(split_phrases.len());
    for p in split_phrases {
        let can_merge = grouped.last().is_some_and(|prev| {
            let gap = p.first().map_or(f64::INFINITY, |w| w.1) - prev.last().map_or(0.0, |w| w.2);
            let span = p.last().map_or(0.0, |w| w.2) - prev.first().map_or(0.0, |w| w.1);
            prev.len() <= 2 && prev.len() + p.len() <= 7 && gap <= 0.60 && span <= 4.2
        });
        if can_merge && let Some(prev) = grouped.last_mut() {
            prev.extend(p);
        } else {
            grouped.push(p);
        }
    }

    // Step 4: Build BatchSpecs with synchronized word line durations and strictly disjoint batch fades.
    let total_batches = grouped.len();
    let mut out = Vec::with_capacity(total_batches);
    for (bi, items) in grouped.iter().enumerate() {
        let first_start = items[0].1;
        let last_start = items.last().map_or(first_start, |w| w.1);
        let last_end = items.last().map_or(first_start + 0.35, |w| w.2);
        let next_batch_start = grouped.get(bi + 1).and_then(|nxt| nxt.first().map(|w| w.1));

        let next_limit = next_batch_start.unwrap_or(f64::INFINITY);
        let min_show_until = (last_start + 0.14).max(last_end);
        let ideal_hold_end = (last_end + 0.55).max(last_start + 0.42);
        let ideal_fade = 0.62;
        let fade_end = if next_limit.is_finite() {
            (ideal_hold_end + ideal_fade).min(next_limit).max(first_start + 0.08)
        } else {
            ideal_hold_end + ideal_fade
        };
        let avail_after_last = (fade_end - (last_start + 0.06)).max(0.06);
        let fade_dur = ideal_fade
            .min(avail_after_last * 0.66)
            .clamp(0.14, (fade_end - first_start).max(0.04));
        let fade_start = (fade_end - fade_dur).max(min_show_until.min(fade_end - 0.04));

        let n = items.len();
        let words: Vec<WordSpec> = (0..n)
            .map(|i| {
                let (ref text, start, end) = items[i];
                let next_start = items.get(i + 1).map_or_else(|| end.max(start + 0.35), |nxt| nxt.1);
                let line_dur = if i == 0 {
                    0.0
                } else {
                    let avail = (next_start - start).max(0.08);
                    (avail * 0.58).clamp(0.10, 0.32)
                };
                WordSpec {
                    text: text.clone(),
                    start,
                    end,
                    next_start,
                    line_dur,
                }
            })
            .collect();

        out.push(BatchSpec {
            words,
            first_start,
            fade_start,
            fade_end,
        });
    }
    out
}

fn split_long_phrase(mut phrase: Vec<(String, f64, f64)>, out: &mut Vec<Vec<(String, f64, f64)>>) {
    while phrase.len() > 10 {
        let n = phrase.len();
        let max_chunk = if n <= 15 { n } else { 10 };
        // Look for a natural clause break or singing pause inside balanced range 4..=10.
        let lo = 4usize.min(n.saturating_sub(2));
        let hi = 10usize.min(n.saturating_sub(2));
        let mut best_split: Option<(usize, f64)> = None;
        for cut in lo..=hi {
            let tail = phrase[cut - 1].0.trim();
            let punct_bonus = if tail.ends_with([',', ';', '—', '-', '?', '!', '.']) { 1.0 } else { 0.0 };
            let pause = (phrase[cut].1 - phrase[cut - 1].2).max(0.0);
            let balance = 1.0 - ((cut as f64 - (n as f64 * 0.5)).abs() / n as f64);
            let score = punct_bonus * 3.0 + pause * 2.5 + balance;
            if best_split.is_none_or(|(_, s)| score > s) {
                best_split = Some((cut, score));
            }
        }
        // Keep 11..=15 word continuous phrases intact when there's no strong pause/clause split.
        if n <= 15 && best_split.is_some_and(|(cut, _)| {
            let tail = phrase[cut - 1].0.trim();
            let pause = (phrase[cut].1 - phrase[cut - 1].2).max(0.0);
            !tail.ends_with([',', ';', '—', '?', '!', '.']) && pause < 0.28
        }) {
            out.push(phrase);
            return;
        }
        let split_at = best_split.map(|(c, _)| c).unwrap_or(max_chunk.min(8));
        let rest = phrase.split_off(split_at);
        out.push(phrase);
        phrase = rest;
    }
    if !phrase.is_empty() {
        out.push(phrase);
    }
}

// ------------------------------------------------------------------ layout & spatial placement

fn layout_word_galley(ui: &Ui, text: &str, font: &FontId) -> Arc<Galley> {
    if crate::bidi::has_rtl(text) {
        ui.fonts_mut(|f| f.layout_job(crate::bidi::job(text, font.clone(), Color32::WHITE)))
    } else {
        ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE))
    }
}

fn is_minor_connector(text: &str) -> bool {
    let clean: String = text
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    if clean.is_empty() {
        return true;
    }
    matches!(
        clean.as_str(),
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "but"
            | "nor"
            | "of"
            | "to"
            | "in"
            | "on"
            | "at"
            | "by"
            | "for"
            | "from"
            | "with"
            | "as"
            | "is"
            | "am"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "so"
            | "if"
            | "it"
            | "its"
            | "my"
            | "me"
            | "we"
            | "us"
            | "our"
            | "he"
            | "she"
            | "his"
            | "her"
            | "they"
            | "them"
            | "you"
            | "your"
            | "i"
            | "i'm"
            | "no"
            | "not"
            | "up"
            | "out"
            | "off"
            | "oh"
            | "ooh"
            | "yeah"
    )
}

fn assign_word_roles(words: &[WordSpec], seed: u64, batch_idx: usize) -> Vec<WordRole> {
    let n = words.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![WordRole::Anchor];
    }

    let scores: Vec<(usize, i32)> = words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let core_len = w
                .text
                .chars()
                .filter(|c| c.is_alphanumeric())
                .count() as i32;
            let minor = is_minor_connector(&w.text);
            let tie = ((seed ^ (batch_idx as u64).wrapping_mul(31) ^ (i as u64).wrapping_mul(17)) % 5) as i32;
            let s = (if minor { -40 } else { 40 }) + core_len * 8 + tie;
            (i, s)
        })
        .collect();

    let mut ranked = scores.clone();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let target_anchors = if n >= 6 { 2 } else { 1 };
    let mut anchor_indices: Vec<usize> = Vec::with_capacity(target_anchors);
    for &(idx, _) in &ranked {
        if anchor_indices.len() >= target_anchors {
            break;
        }
        // Keep two anchors separated cleanly inside the cluster instead of adjacent giants.
        if anchor_indices.iter().all(|&a| a.abs_diff(idx) >= 2) {
            anchor_indices.push(idx);
        }
    }
    if anchor_indices.is_empty() {
        anchor_indices.push(ranked[0].0);
    }

    (0..n)
        .map(|i| {
            if anchor_indices.contains(&i) {
                WordRole::Anchor
            } else if n >= 3 && is_minor_connector(&words[i].text) {
                WordRole::Minor
            } else {
                WordRole::Supporting
            }
        })
        .collect()
}

fn hierarchy_font_sizes(rect: Rect, roles: &[WordRole]) -> Vec<f32> {
    let w = rect.width().max(240.0);
    let h = rect.height().max(180.0);
    let scale = ((w * 0.65).min(h * 1.15) / 720.0).clamp(0.62, 1.12);
    let n = roles.len();

    let (anchor_base, sup_base, minor_base) = if n <= 5 {
        (25.5f32, 17.0f32, 14.0f32)
    } else if n <= 8 {
        (24.0f32, 16.0f32, 13.4f32)
    } else {
        (22.0f32, 14.8f32, 12.6f32)
    };

    let (min_a, min_s, min_m) = if w >= 900.0 && h >= 580.0 {
        (20.0f32, 14.0f32, 12.0f32)
    } else {
        (15.5f32, 12.0f32, 11.2f32)
    };

    roles
        .iter()
        .map(|r| match r {
            WordRole::Anchor => (anchor_base * scale).clamp(min_a, 29.0),
            WordRole::Supporting => (sup_base * scale).clamp(min_s, 19.5),
            WordRole::Minor => (minor_base * scale).clamp(min_m, 15.5),
        })
        .collect()
}

fn build_batches(ui: &Ui, rect: Rect, seed: u64, specs: &[BatchSpec]) -> Vec<Batch> {
    specs
        .iter()
        .enumerate()
        .map(|(bi, bspec)| build_single_batch(ui, rect, seed, bi, bspec))
        .collect()
}

fn build_single_batch(ui: &Ui, rect: Rect, seed: u64, batch_idx: usize, bspec: &BatchSpec) -> Batch {
    let roles = assign_word_roles(&bspec.words, seed, batch_idx);
    let base_sizes = hierarchy_font_sizes(rect, &roles);
    let rtl = bspec.words.iter().any(|w| crate::bidi::rtl_base(&w.text));
    let mut scale_mul = 1.0f32;
    let mut galleys = Vec::new();
    let mut placements = Vec::new();

    for attempt in 0..3 {
        let mut step_sizes = Vec::with_capacity(bspec.words.len());
        galleys.clear();
        for (i, w) in bspec.words.iter().enumerate() {
            let weight = match roles[i] {
                WordRole::Anchor => crate::preset::Weight::Medium,
                WordRole::Supporting | WordRole::Minor => crate::preset::Weight::Regular,
            };
            let px = (base_sizes[i] * scale_mul).max(11.0);
            step_sizes.push(px);
            let font = theme::lyric_font("", weight, px);
            galleys.push(layout_word_galley(ui, &w.text, &font));
        }
        let sizes: Vec<Vec2> = galleys.iter().map(|g| g.size()).collect();
        let avg_px = step_sizes.iter().sum::<f32>() / step_sizes.len().max(1) as f32;
        let (placed, has_overlap) = compose_batch(rect, seed, batch_idx, &sizes, avg_px, rtl);
        placements = placed;
        if !has_overlap || attempt == 2 {
            break;
        }
        scale_mul *= 0.91;
    }

    let nodes = bspec
        .words
        .iter()
        .zip(roles)
        .zip(galleys)
        .zip(placements)
        .map(|(((w, role), galley), (dot, label_rect))| Node {
            galley,
            role,
            dot,
            label_rect,
            start: w.start,
            end: w.end,
            next_start: w.next_start,
            line_dur: w.line_dur,
        })
        .collect();

    Batch {
        nodes,
        first_start: bspec.first_start,
        fade_start: bspec.fade_start,
        fade_end: bspec.fade_end,
        palette_phase: (batch_idx as f32 * 0.55) % 3.0,
    }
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

#[derive(Clone, Copy)]
enum Pattern {
    CompactChain,    // Template A: 2..5 words irregular celestial chain
    GentleArc,       // Template B: 3..7 words shallow arc
    LoosePolygon,    // Template C: 4..8 words open non-crossing constellation polygon
    FlowingDiagonal, // Template D: 4..9 words compact tilted path
    OrganicCompact,  // Template E: 7..10 words compact organic S/wave cluster
    ExtendedPhrase,  // Template F: 10..15 words compact multi-segment formation
}

fn candidate_patterns(n: usize) -> &'static [Pattern] {
    match n {
        0..=4 => &[
            Pattern::CompactChain,
            Pattern::GentleArc,
            Pattern::LoosePolygon,
            Pattern::FlowingDiagonal,
        ],
        5..=7 => &[
            Pattern::GentleArc,
            Pattern::LoosePolygon,
            Pattern::FlowingDiagonal,
            Pattern::CompactChain,
        ],
        8..=10 => &[
            Pattern::OrganicCompact,
            Pattern::LoosePolygon,
            Pattern::FlowingDiagonal,
            Pattern::GentleArc,
        ],
        _ => &[Pattern::ExtendedPhrase, Pattern::OrganicCompact],
    }
}

fn compose_batch(rect: Rect, seed: u64, batch_idx: usize, word_sizes: &[Vec2], avg_font_px: f32, rtl: bool) -> (Vec<(Pos2, Rect)>, bool) {
    let n = word_sizes.len();
    if n == 0 {
        return (Vec::new(), false);
    }

    let pad_x = (rect.width() * 0.08).clamp(24.0, 96.0).min(rect.width() * 0.20);
    let pad_y = (rect.height() * 0.11).clamp(22.0, 84.0).min(rect.height() * 0.22);
    let safe_labels = rect.shrink2(vec2(pad_x, pad_y));
    let label_gap = (avg_font_px * 0.30).clamp(5.0, 8.5);

    let batch_seed = seed
        ^ (batch_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ 0x517C_C1B7_2722_0A95;

    if n == 1 {
        let mut rng = Rng(batch_seed);
        let p = pos2(
            rect.center().x + rect.width() * rng.range(-0.04, 0.04),
            rect.center().y + rect.height() * rng.range(-0.03, 0.03),
        );
        let lr = place_label_fit(p, word_sizes[0], label_gap, &safe_labels, None, None, &[]);
        return (vec![(p, lr)], !safe_labels.contains_rect(lr));
    }

    // Weight normalized progression along curve by word widths so adjacent labels keep clean space.
    let mut param_t = vec![0.0f32; n];
    let mut accum = 0.0f32;
    for i in 1..n {
        let w = (word_sizes[i - 1].x * 0.45 + word_sizes[i].x * 0.45 + 16.0).max(28.0);
        accum += w;
        param_t[i] = accum;
    }
    if accum > 0.0 {
        for v in &mut param_t {
            *v /= accum;
        }
    }

    // Target compact centered footprints inside the generous black canvas:
    // default phrases use ~25-45% width & ~12-30% height; longer clauses expand modestly to ~55-64%.
    let (base_wf, base_hf, max_wf, max_hf) = match n {
        2..=3 => (0.24f32, 0.14f32, 0.36f32, 0.22f32),
        4..=5 => (0.33, 0.18, 0.46, 0.27),
        6..=8 => (0.42, 0.23, 0.56, 0.32),
        9..=10 => (0.48, 0.26, 0.62, 0.35),
        _ => (0.55, 0.29, 0.65, 0.38),
    };

    // Respect real label extents when very compact windows or long German/compound words need breathing room.
    let total_label_w: f32 = word_sizes.iter().map(|s| s.x).sum();
    let min_span_w = (total_label_w * 0.52 + n as f32 * 8.0).min(safe_labels.width() * max_wf);
    let patterns = candidate_patterns(n);
    let start_pat = (batch_idx + (batch_seed as usize)) % patterns.len();

    let mut best_score = f32::INFINITY;
    let mut best_result: Vec<(Pos2, Rect)> = Vec::new();
    let mut best_has_overlap = true;

    for expand_step in 0..3 {
        let expand = match expand_step {
            0 => 1.0f32,
            1 => 1.18,
            _ => 1.35,
        };
        let wf = (base_wf * expand).max(min_span_w / rect.width().max(1.0)).min(max_wf);
        let hf = (base_hf * (1.0 + (expand - 1.0) * 0.65)).min(max_hf);
        let span_w = (rect.width() * wf).min(safe_labels.width() * 0.92).max(110.0);
        let span_h = (rect.height() * hf).min(safe_labels.height() * 0.88).max(58.0);
        let cluster_bounds = Rect::from_center_size(
            rect.center(),
            vec2(
                (span_w * 1.18).min(safe_labels.width() * 0.94),
                (span_h * 1.32).min(safe_labels.height() * 0.90),
            ),
        );

        for attempt in 0..patterns.len() {
            let pat = patterns[(start_pat + attempt) % patterns.len()];
            let mut rng = Rng(
                batch_seed
                    .wrapping_add((attempt as u64) * 0xBF58_476D_1CE4_E5B9)
                    .wrapping_add((expand_step as u64) * 0x94D0_49BB_1331_11EB),
            );
            let mut dots = generate_pattern_dots(pat, &param_t, rect.center(), span_w, span_h, cluster_bounds, rtl, &mut rng);
            relax_dot_spacing(&mut dots, cluster_bounds, avg_font_px * 1.45);
            let mut labels = assign_batch_labels(&dots, word_sizes, label_gap, &safe_labels);
            relax_label_positions(&mut dots, &mut labels, word_sizes, cluster_bounds, &safe_labels, label_gap);

            let (score, has_overlap) = score_batch_composition(&dots, &labels, &safe_labels);
            if score < best_score {
                best_score = score;
                best_result = dots.into_iter().zip(labels).collect();
                best_has_overlap = has_overlap;
            }
            if !has_overlap && score < 50.0 {
                return (best_result, false);
            }
        }
        if !best_has_overlap {
            break;
        }
    }

    (best_result, best_has_overlap)
}

#[allow(clippy::too_many_arguments)]
fn generate_pattern_dots(
    pat: Pattern,
    param_t: &[f32],
    canvas_center: Pos2,
    span_w: f32,
    span_h: f32,
    bounds: Rect,
    rtl: bool,
    rng: &mut Rng,
) -> Vec<Pos2> {
    let n = param_t.len();
    // Stay gently anchored near center so vast black space surrounds the compact constellation.
    let shift_x = span_w * rng.range(-0.10, 0.10);
    let shift_y = span_h * rng.range(-0.12, 0.12);
    let center = canvas_center + vec2(shift_x, shift_y);
    let flip_x = if rtl { -1.0 } else { 1.0 };
    let flip_y = if rng.f32() < 0.5 { -1.0 } else { 1.0 };
    let ring_dir = if rng.f32() < 0.5 { -1.0 } else { 1.0 };
    let tilt = rng.range(-0.18, 0.18);
    let (st, ct) = tilt.sin_cos();

    let mut raw: Vec<Vec2> = Vec::with_capacity(n);
    match pat {
        Pattern::CompactChain => {
            let amp = (span_h * rng.range(0.20, 0.36)).max(16.0);
            for (i, &u) in param_t.iter().enumerate() {
                let x = (u - 0.5) * span_w * flip_x + rng.range(-span_w * 0.03, span_w * 0.03);
                let step_dir = if i % 2 == 0 { -1.0 } else { 1.0 } * flip_y;
                let y = step_dir * amp * rng.range(0.55, 1.05);
                raw.push(vec2(x * ct - y * st, x * st + y * ct));
            }
        }
        Pattern::GentleArc => {
            let bow = span_h * rng.range(0.36, 0.56) * flip_y;
            for &u in param_t {
                let x = (u - 0.5) * span_w * flip_x;
                let y = -bow * (std::f32::consts::PI * u).sin() + bow * 0.36;
                let wob = rng.range(-span_h * 0.04, span_h * 0.04);
                raw.push(vec2(x * ct - (y + wob) * st, x * st + (y + wob) * ct));
            }
        }
        Pattern::FlowingDiagonal => {
            let wave = span_h * rng.range(0.18, 0.28);
            for &u in param_t {
                let x = (u - 0.5) * span_w * flip_x;
                let y = (u - 0.5) * span_h * 0.72 * flip_y + wave * (std::f32::consts::TAU * u).sin() * flip_y;
                raw.push(vec2(x, y));
            }
        }
        Pattern::LoosePolygon => {
            // Pair start angle with sweep sign so the irregular celestial polygon reads naturally without crossings.
            let a0 = if rtl {
                std::f32::consts::PI * rng.range(0.08, 0.28) * ring_dir
            } else if ring_dir > 0.0 {
                std::f32::consts::PI * rng.range(1.10, 1.32)
            } else {
                std::f32::consts::PI * rng.range(0.68, 0.90)
            };
            let sweep = rng.range(2.5, 3.6) * ring_dir;
            let rx = span_w * 0.46;
            let ry = span_h * 0.46;
            for &u in param_t {
                let a = a0 + sweep * u;
                let rad_jit = rng.range(0.84, 1.12);
                raw.push(vec2(a.cos() * rx * rad_jit, a.sin() * ry * rad_jit));
            }
        }
        Pattern::OrganicCompact => {
            let amp = span_h * rng.range(0.28, 0.44);
            let drift = span_h * 0.26 * flip_y;
            for &u in param_t {
                let x = (u - 0.5) * span_w * flip_x;
                let y = drift * (u - 0.5) + amp * (std::f32::consts::PI * 1.45 * u).sin() * flip_y;
                raw.push(vec2(x * ct - y * st, x * st + y * ct));
            }
        }
        Pattern::ExtendedPhrase => {
            // Compact double-arc ribbon for 10..15 word phrases without spanning the entire viewport.
            let amp = span_h * rng.range(0.32, 0.46);
            for &u in param_t {
                let x = (u - 0.5) * span_w * flip_x;
                let y = amp * (std::f32::consts::PI * 1.85 * u).sin() * flip_y
                    + rng.range(-span_h * 0.04, span_h * 0.04);
                raw.push(vec2(x * ct - y * st, x * st + y * ct));
            }
        }
    }

    let (mut min_p, mut max_p) = (raw[0], raw[0]);
    for &p in &raw {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    let mid = (min_p + max_p) * 0.5;
    raw.into_iter()
        .map(|p| {
            let pt = center + (p - mid);
            pos2(
                pt.x.clamp(bounds.left(), bounds.right()),
                pt.y.clamp(bounds.top(), bounds.bottom()),
            )
        })
        .collect()
}

fn relax_dot_spacing(dots: &mut [Pos2], bounds: Rect, min_dist: f32) {
    let n = dots.len();
    for _ in 0..8 {
        for i in 0..n {
            for j in (i + 1)..n {
                let d = dots[j] - dots[i];
                let dist = d.length();
                if dist < min_dist {
                    let dir = if dist > 0.5 { d / dist } else { Vec2::X };
                    let push = (min_dist - dist) * 0.45;
                    dots[i] -= dir * push;
                    dots[j] += dir * push;
                }
            }
        }
        for p in dots.iter_mut() {
            p.x = p.x.clamp(bounds.left(), bounds.right());
            p.y = p.y.clamp(bounds.top(), bounds.bottom());
        }
    }
}

fn assign_batch_labels(dots: &[Pos2], word_sizes: &[Vec2], gap: f32, bounds: &Rect) -> Vec<Rect> {
    let n = dots.len();
    let mut placed: Vec<Rect> = Vec::with_capacity(n);
    for i in 0..n {
        let prev = i.checked_sub(1).map(|k| dots[k]);
        let next = dots.get(i + 1).copied();
        let lr = place_label_fit(dots[i], word_sizes[i], gap, bounds, prev, next, &placed);
        placed.push(lr);
    }
    // Second pass re-evaluates earlier words once the entire constellation's labels are known.
    for i in 0..n {
        let prev = i.checked_sub(1).map(|k| dots[k]);
        let next = dots.get(i + 1).copied();
        let others: Vec<Rect> = placed
            .iter()
            .enumerate()
            .filter_map(|(k, &r)| (k != i).then_some(r))
            .collect();
        placed[i] = place_label_fit_with_segments(dots[i], word_sizes[i], gap, bounds, prev, next, dots, &others);
    }
    placed
}

fn place_label_fit(
    dot: Pos2,
    size: Vec2,
    gap: f32,
    bounds: &Rect,
    prev: Option<Pos2>,
    next: Option<Pos2>,
    existing: &[Rect],
) -> Rect {
    place_label_fit_with_segments(dot, size, gap, bounds, prev, next, &[], existing)
}

#[allow(clippy::too_many_arguments)]
fn place_label_fit_with_segments(
    dot: Pos2,
    size: Vec2,
    gap: f32,
    bounds: &Rect,
    prev: Option<Pos2>,
    next: Option<Pos2>,
    all_dots: &[Pos2],
    other_labels: &[Rect],
) -> Rect {
    let diag = gap * 0.78;
    let candidates = [
        pos2(dot.x - size.x * 0.5, dot.y - gap - size.y),       // Above
        pos2(dot.x - size.x * 0.5, dot.y + gap),                // Below
        pos2(dot.x + gap + 3.0, dot.y - size.y * 0.5),          // Right
        pos2(dot.x - gap - 3.0 - size.x, dot.y - size.y * 0.5), // Left
        pos2(dot.x + diag, dot.y - diag - size.y),              // Above-Right
        pos2(dot.x - diag - size.x, dot.y - diag - size.y),     // Above-Left
        pos2(dot.x + diag, dot.y + diag),                       // Below-Right
        pos2(dot.x - diag - size.x, dot.y + diag),              // Below-Left
    ];

    // Prefer placing the word on the open side away from incoming/outgoing segments.
    let mut spine = Vec2::ZERO;
    if let Some(p) = prev {
        spine += (p - dot).normalized();
    }
    if let Some(nx) = next {
        spine += (nx - dot).normalized();
    }

    let mut best_rect = Rect::from_min_size(candidates[0], size);
    let mut best_pen = f32::INFINITY;

    for (idx, &min_pos) in candidates.iter().enumerate() {
        let r = Rect::from_min_size(min_pos, size);
        let mut pen = idx as f32 * 2.0;

        if spine.length_sq() > 0.05 {
            let dir = (r.center() - dot).normalized();
            pen += dir.dot(spine.normalized()) * 140.0;
        }
        if !bounds.contains_rect(r) {
            let dx = (bounds.left() - r.left()).max(0.0) + (r.right() - bounds.right()).max(0.0);
            let dy = (bounds.top() - r.top()).max(0.0) + (r.bottom() - bounds.bottom()).max(0.0);
            pen += 80_000.0 + (dx + dy) * 600.0;
        }
        if let Some(p) = prev
            && segment_intersects_rect(p, dot, r.expand(3.0))
        {
            pen += 6_000.0;
        }
        if let Some(nx) = next
            && segment_intersects_rect(dot, nx, r.expand(3.0))
        {
            pen += 6_000.0;
        }
        for k in 1..all_dots.len() {
            if segment_intersects_rect(all_dots[k - 1], all_dots[k], r.expand(2.0)) {
                pen += 4_500.0;
            }
        }
        for &od in all_dots {
            if r.expand(5.0).contains(od) && od.distance_sq(dot) > 1.0 {
                pen += 14_000.0;
            }
        }
        for olr in other_labels {
            let inter = r.expand(8.0).intersect(olr.expand(6.0));
            if inter.is_positive() {
                pen += 30_000.0 + inter.width() * inter.height() * 25.0;
            }
        }

        if pen < best_pen {
            best_pen = pen;
            best_rect = r;
        }
    }

    best_rect
}

fn relax_label_positions(
    dots: &mut [Pos2],
    labels: &mut [Rect],
    word_sizes: &[Vec2],
    dot_bounds: Rect,
    safe_labels: &Rect,
    label_gap: f32,
) {
    let n = dots.len();
    for _ in 0..8 {
        let mut any_moved = false;
        for i in 0..n {
            for j in (i + 1)..n {
                let inter = labels[i].expand(7.0).intersect(labels[j].expand(7.0));
                if inter.is_positive() {
                    let d = labels[j].center() - labels[i].center();
                    let dir = if d.length_sq() > 1.0 { d.normalized() } else { Vec2::Y };
                    let shift = dir * (inter.width().min(inter.height()) * 0.5 + 8.0);
                    dots[i] -= shift;
                    dots[j] += shift;
                    any_moved = true;
                }
            }
        }
        if !any_moved {
            break;
        }
        for p in dots.iter_mut() {
            p.x = p.x.clamp(dot_bounds.left(), dot_bounds.right());
            p.y = p.y.clamp(dot_bounds.top(), dot_bounds.bottom());
        }
        labels.copy_from_slice(&assign_batch_labels(dots, word_sizes, label_gap, safe_labels));
    }
}

fn score_batch_composition(dots: &[Pos2], labels: &[Rect], safe_labels: &Rect) -> (f32, bool) {
    let mut score = 0.0f32;
    let mut has_overlap = false;
    let n = dots.len();

    for (i, lr) in labels.iter().enumerate() {
        if !safe_labels.contains_rect(*lr) {
            has_overlap = true;
            score += 40_000.0;
        }
        for olr in labels.iter().skip(i + 1) {
            let padded = lr.expand(4.0).intersect(olr.expand(4.0));
            if padded.is_positive() {
                has_overlap = true;
                score += 18_000.0 + padded.width() * padded.height() * 15.0;
            }
        }
        for (j, &od) in dots.iter().enumerate() {
            if j != i && lr.expand(4.0).contains(od) {
                score += 4_500.0;
            }
        }
    }

    // Count connecting segment self-intersections inside this batch.
    for i in 1..n {
        for j in (i + 2)..n {
            if segments_intersect(dots[i - 1], dots[i], dots[j - 1], dots[j]) {
                score += 9_500.0;
            }
        }
        // Check segment against labels not adjacent to this edge.
        for (k, lr) in labels.iter().enumerate() {
            if k != i - 1 && k != i && segment_intersects_rect(dots[i - 1], dots[i], lr.expand(2.0)) {
                score += 1_200.0;
            }
        }
    }

    (score, has_overlap)
}

fn segments_intersect(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> bool {
    let cross = |o: Pos2, p: Pos2, q: Pos2| (p.x - o.x) * (q.y - o.y) - (p.y - o.y) * (q.x - o.x);
    let d1 = cross(c, d, a);
    let d2 = cross(c, d, b);
    let d3 = cross(a, b, c);
    let d4 = cross(a, b, d);
    (d1 > 0.0 && d2 < 0.0 || d1 < 0.0 && d2 > 0.0) && (d3 > 0.0 && d4 < 0.0 || d3 < 0.0 && d4 > 0.0)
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

/// Derives a palette stop anchored in the reference warm gold / dark amber / deep crimson aesthetic,
/// allowing album artwork to nudge temperature subtly without ever shifting to cyan, purple, or neon.
fn derive_stop(base: Color32) -> ColorStop {
    let (h, s, _) = rgb_to_hsl(base);
    // Project album hue onto a restrained warm temperature offset (-5° amber .. +6° champagne gold).
    let rad = h.to_radians();
    let warmth = rad.cos(); // +1 near red/amber (0°), -1 near cyan (180°)
    let sat_influence = s.clamp(0.0, 0.75);
    let gold_hue = 39.5 - warmth * 4.2 * sat_influence; // strictly inside [35.3°, 43.7°]
    let sat_nudge = warmth * 0.045 * sat_influence;

    let shift = |target: Color32| {
        let (_, ts, _) = rgb_to_hsl(target);
        let ty = relative_luminance(target);
        color_with_luminance(gold_hue, (ts + sat_nudge).clamp(0.18, 0.56), ty)
    };

    let border_hue = (354.5 + warmth * 2.5 * sat_influence).rem_euclid(360.0);
    ColorStop {
        star: shift(REF_STAR_GOLD),
        star_active: REF_STAR_ACTIVE,
        line: shift(REF_LINE_AMBER),
        word_muted: shift(REF_GOLD_MUTED),
        word_prominent: shift(REF_GOLD_PROMINENT),
        word_active: shift(REF_GOLD_ACTIVE),
        border: color_with_luminance(border_hue, 0.78, relative_luminance(REF_BORDER_CRIMSON)),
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
    fn derived_colors_preserve_warm_gold_identity_dark_amber_lines_and_crimson_active_star() {
        let samples = [
            Color32::from_rgb(35, 90, 230),   // bright blue
            Color32::from_rgb(0, 200, 255),   // cyan (Shape of You style)
            Color32::from_rgb(150, 50, 220),  // purple
            Color32::from_rgb(220, 40, 55),   // red
            Color32::from_rgb(35, 185, 85),   // green
            Color32::from_rgb(235, 200, 35),  // yellow
            Color32::from_rgb(140, 140, 140), // greyscale
            Color32::from_rgb(255, 0, 255),   // extreme neon
        ];
        for c in samples {
            let stop = derive_stop(c);
            let (h_gold, _, _) = rgb_to_hsl(stop.word_prominent);
            assert!(
                (30.0..=48.0).contains(&h_gold),
                "cover {c:?} shifted constellation away from warm gold: hue={h_gold}"
            );
            assert_eq!(stop.star_active, REF_STAR_ACTIVE);

            let y_line = relative_luminance(stop.line);
            let y_muted = relative_luminance(stop.word_muted);
            let y_star = relative_luminance(stop.star);
            let y_prom = relative_luminance(stop.word_prominent);
            let y_act = relative_luminance(stop.word_active);

            assert!(y_line < y_muted, "line must remain darker than muted words for {c:?}");
            assert!(y_line < y_star, "line must remain darker than warm gold stars for {c:?}");
            assert!(y_muted < y_prom && y_prom < y_act, "golden word hierarchy broken for {c:?}");
            assert!(y_line < 0.14, "line luminance too bright for subtle dark amber: {y_line}");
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
    fn batch_extraction_merges_syllables_splits_long_lines_and_keeps_disjoint_fades() {
        let long_parts: Vec<Part> = "This is a really long lyrical sentence that should split cleanly, right after a natural clause pause tonight"
            .split(' ')
            .enumerate()
            .map(|(i, w)| Part {
                start: 10_000 + i as i32 * 250,
                dur: 200,
                text: format!("{w} "),
                bg: false,
            })
            .collect();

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
                    start: 2700,
                    dur: 1200,
                    text: "stars , tonight!".into(),
                    parts: vec![],
                    ..Default::default()
                },
                Line {
                    start: 5000,
                    dur: 4000,
                    text: String::new(),
                    instrumental: true,
                    ..Default::default()
                },
                Line {
                    start: 10_000,
                    dur: 5000,
                    text: "This is a really long lyrical sentence that should split cleanly, right after a natural clause pause tonight".into(),
                    parts: long_parts,
                    ..Default::default()
                },
            ],
            sync: Sync::Word,
            provider: Provider::BLyricsRich,
            language: None,
            songwriters: vec![],
            unison: None,
        };

        let batches = extract_batches(&lyrics);
        assert!(batches.len() >= 3, "expected micro coalesce + long split: {batches:?}");
        // First two micro lines merged cleanly: ["We're", "under?", "stars,", "tonight!"]
        let b0_texts: Vec<&str> = batches[0].words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(b0_texts, vec!["We're", "under?", "stars,", "tonight!"]);
        // Long sentence split cleanly respecting 15-word maximum and <= 10 default chunks.
        for b in &batches {
            assert!(!b.words.is_empty() && b.words.len() <= 15);
            assert!(b.fade_start >= b.first_start);
            assert!(b.fade_end > b.fade_start);
        }
        // Previous batch always fades completely out before the next batch begins.
        for pair in batches.windows(2) {
            assert!(pair[0].fade_end <= pair[1].first_start + 1e-6, "batches overlapped: {:?} vs {:?}", pair[0], pair[1]);
        }
        // Opacity curve is 1.0 during hold, smoothly drops to 0.0 at fade_end.
        assert_eq!(batch_opacity(batches[0].fade_start, batches[0].fade_end, batches[0].fade_start), 1.0);
        assert_eq!(batch_opacity(batches[0].fade_start, batches[0].fade_end, batches[0].fade_end), 0.0);
    }

    #[test]
    fn composed_batches_are_compact_centered_deterministic_and_crossing_free() {
        let phrases = [
            vec!["I've", "been", "tryna", "call"],
            vec!["The", "club", "isn't", "the", "best", "place", "to", "find", "a", "lover"],
            vec!["So", "the", "bar", "is", "where", "I", "go"],
            vec!["Me", "and", "my", "friends", "at", "the", "table", "doing", "shots"],
            vec!["Drinking", "fast", "and", "then", "we", "talk", "slow"],
            vec!["Come", "over", "and", "start", "up", "a", "conversation"],
        ];
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 680.0));
        for (bi, words) in phrases.iter().enumerate() {
            let dummy_specs: Vec<WordSpec> = words
                .iter()
                .map(|w| WordSpec { text: (*w).to_owned(), start: 0.0, end: 0.5, next_start: 0.5, line_dur: 0.2 })
                .collect();
            let roles = assign_word_roles(&dummy_specs, 42, bi);
            let fonts = hierarchy_font_sizes(screen, &roles);
            let avg_px = fonts.iter().sum::<f32>() / fonts.len() as f32;
            let sizes: Vec<Vec2> = words
                .iter()
                .zip(&fonts)
                .map(|(w, &px)| vec2(w.chars().count() as f32 * px * 0.54, px * 1.15))
                .collect();

            let (p1, ov1) = compose_batch(screen, 42, bi, &sizes, avg_px, false);
            let (p2, ov2) = compose_batch(screen, 42, bi, &sizes, avg_px, false);
            assert_eq!(p1, p2, "batch {bi} layout must be deterministic");
            assert!(!ov1 && !ov2, "batch {bi} unexpectedly overlapped");

            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            let dots: Vec<Pos2> = p1.iter().map(|(d, _)| *d).collect();
            for i in 0..p1.len() {
                min_x = min_x.min(p1[i].1.left());
                max_x = max_x.max(p1[i].1.right());
                min_y = min_y.min(p1[i].1.top());
                max_y = max_y.max(p1[i].1.bottom());
                assert!(screen.contains(p1[i].0), "batch {bi} star {i} out of bounds");
                assert!(screen.contains_rect(p1[i].1), "batch {bi} label {i} out of bounds");
                for j in (i + 1)..p1.len() {
                    assert!(p1[i].0.distance(p1[j].0) > 16.0, "batch {bi} stars {i} & {j} too close");
                    assert!(!p1[i].1.intersects(p1[j].1), "batch {bi} labels {i} & {j} overlapped");
                }
            }
            // Verify compact centered footprint leaving generous black negative space.
            let cluster_w = max_x - min_x;
            let cluster_h = max_y - min_y;
            let cluster_center_x = 0.5 * (min_x + max_x);
            let cluster_center_y = 0.5 * (min_y + max_y);
            assert!(
                cluster_w <= screen.width() * 0.68,
                "batch {bi} too wide ({cluster_w} / {})",
                screen.width()
            );
            assert!(
                cluster_h <= screen.height() * 0.50,
                "batch {bi} too tall ({cluster_h} / {})",
                screen.height()
            );
            assert!(
                (cluster_center_x - screen.center().x).abs() <= screen.width() * 0.16,
                "batch {bi} shifted off center horizontally"
            );
            assert!(
                (cluster_center_y - screen.center().y).abs() <= screen.height() * 0.16,
                "batch {bi} shifted off center vertically"
            );
            for i in 1..dots.len() {
                for j in (i + 2)..dots.len() {
                    assert!(!segments_intersect(dots[i - 1], dots[i], dots[j - 1], dots[j]), "batch {bi} segments crossed");
                }
            }
        }
    }

    #[test]
    fn word_hierarchy_sizes_match_reference_tiers_and_scale_responsively() {
        let desktop = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 724.0));
        let make_specs = |words: &[&str]| -> Vec<WordSpec> {
            words
                .iter()
                .map(|w| WordSpec { text: (*w).to_owned(), start: 0.0, end: 0.5, next_start: 0.5, line_dur: 0.2 })
                .collect()
        };
        let words = make_specs(&["The", "club", "isn't", "the", "best", "place", "to", "find"]);
        let roles = assign_word_roles(&words, 7, 1);
        assert_eq!(assign_word_roles(&words, 7, 1), roles, "word roles must be deterministic");

        let anchor_count = roles.iter().filter(|&&r| r == WordRole::Anchor).count();
        assert_eq!(anchor_count, 2, "medium-long phrase should have 2 anchor words");
        assert_eq!(roles[0], WordRole::Minor); // "The"
        assert_eq!(roles[6], WordRole::Minor); // "to"

        let sizes = hierarchy_font_sizes(desktop, &roles);
        for (&role, &px) in roles.iter().zip(&sizes) {
            match role {
                WordRole::Anchor => assert!((20.0..=30.0).contains(&px), "anchor out of 20..30: {px}"),
                WordRole::Supporting => assert!((14.0..=20.0).contains(&px), "supporting out of 14..20: {px}"),
                WordRole::Minor => assert!((12.0..=16.0).contains(&px), "minor out of 12..16: {px}"),
            }
        }

        let small = Rect::from_min_size(Pos2::ZERO, vec2(680.0, 440.0));
        let small_sizes = hierarchy_font_sizes(small, &roles);
        assert!(small_sizes[0] <= sizes[0] && small_sizes[0] >= 11.0);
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
