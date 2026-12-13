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

/// Connection between two word-stars inside one batch constellation graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EdgeSpec {
    a: usize,
    b: usize,
    primary: bool,
}

/// Laid-out constellation node with deterministic position, role, twinkle phase, and cached galley.
struct Node {
    galley: Arc<Galley>,
    role: WordRole,
    dot: Pos2,
    label_rect: Rect,
    start: f64,
    end: f64,
    next_start: f64,
    line_dur: f64,
    twinkle_phase: f32,
    twinkle_freq: f32,
    twinkle_depth: f32,
}

/// Precomputed single lyrical batch with its composed multi-branch constellation geometry.
struct Batch {
    nodes: Vec<Node>,
    edges: Vec<EdgeSpec>,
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
    ambient_time: f64,
    ambient_last_t: Option<f64>,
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
    let playing = app.playing();
    if playing {
        let dt = app.constellation.ambient_last_t.map_or(0.0, |last| (now - last).clamp(0.0, 0.1));
        app.constellation.ambient_time += dt;
        app.constellation.ambient_last_t = Some(now);
    } else {
        app.constellation.ambient_last_t = None;
    }
    let ambient_t = app.constellation.ambient_time;

    paint_stage_border(ui, rect, &app.constellation.current_palette, stage2_alpha, ambient_t);
    let Some((id, set)) = app.lyrics.take() else {
        if playing && !app.window_hidden && stage2_alpha > 0.001 {
            pace::repaint_after(ui.ctx(), Duration::from_millis(16));
        }
        return;
    };
    let animating = paint_constellation_with_lyrics(app, ui, rect, track, &id, &set, now, stage2_alpha, ambient_t);
    app.lyrics = Some((id, set));
    // Keep continuous twinkle and cyclic border moving smoothly while playing; pause cleanly stops frames.
    if (animating || (playing && stage2_alpha > 0.001)) && !app.window_hidden {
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
    ambient_t: f64,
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
    let stroke_w = (min_dim * 0.00105).clamp(0.62, 0.92);
    let base_star_r = (min_dim * 0.0036).clamp(2.1, 2.8);
    let active_star_r = (base_star_r * 1.36).clamp(2.8, 3.7);
    let painter = ui.painter();
    let mut animating = t >= batch.fade_start && t < batch.fade_end;

    // Pass 1: primary lyrical edges and structural constellation chords within the current batch.
    for &edge in &batch.edges {
        let na = &nodes[edge.a];
        let nb = &nodes[edge.b];
        let edge_start = if edge.primary {
            nb.start
        } else {
            na.start.max(nb.start)
        };
        if t < edge_start {
            continue;
        }
        let elapsed = (t - edge_start).max(0.0);
        let dur = if edge.primary { nb.line_dur } else { 0.36 };
        let raw_line = if dur > 0.001 {
            (elapsed / dur).clamp(0.0, 1.0) as f32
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

        let from = na.dot;
        let to = nb.dot;
        let delta = to - from;
        let dist = delta.length();
        if dist <= 1.0 {
            continue;
        }
        let dir = delta / dist;
        let prev_r = if active_idx == Some(edge.a) { active_star_r } else { base_star_r };
        let cur_r = if active_idx == Some(edge.b) { active_star_r } else { base_star_r };
        let dot_start = nb.line_dur * 0.28;
        let dot_dur = (nb.line_dur * 0.42).max(0.09);
        let target_dot_t = theme::ease_out(((t - nb.start - dot_start) / dot_dur).clamp(0.0, 1.0) as f32);

        let trim_start = (prev_r + 1.2).min(dist * 0.22);
        let full_end = to - dir * (cur_r * target_dot_t + 1.1).min(dist * 0.22);
        let start_pt = from + dir * trim_start;
        let end_pt = start_pt.lerp(full_end, line_t);
        if start_pt.distance_sq(end_pt) <= 0.25 {
            continue;
        }

        let (w, edge_alpha) = if edge.primary {
            (stroke_w, 0.58 * alpha_scale)
        } else {
            (stroke_w * 0.85, 0.36 * alpha_scale)
        };
        painter.line_segment([start_pt, end_pt], Stroke::new(w, theme::with_alpha(stop.line, edge_alpha)));
    }

    // Pass 2: individually twinkling four-point stars with delicate glow layers and hierarchical words.
    for (i, node) in nodes.iter().enumerate() {
        if t < node.start {
            break;
        }
        let elapsed = (t - node.start).max(0.0);
        let delay = if i == 0 { 0.0 } else { node.line_dur * 0.24 };
        let arrive = (elapsed - delay).max(0.0);
        let core_t = theme::ease_out((arrive / 0.16).clamp(0.0, 1.0) as f32);
        let star_t = theme::ease_out(((arrive - 0.025) / 0.21).clamp(0.0, 1.0) as f32);
        let halo_t = theme::ease_out(((arrive - 0.055) / 0.26).clamp(0.0, 1.0) as f32);
        let word_start = if i == 0 { 0.02 } else { node.line_dur * 0.22 };
        let word_dur = if i == 0 {
            0.24
        } else {
            ((node.next_start - node.start) * 0.38).clamp(0.12, 0.22)
        };
        let word_t = theme::ease_out(((elapsed - word_start) / word_dur).clamp(0.0, 1.0) as f32);
        if halo_t < 1.0 || word_t < 1.0 {
            animating = true;
        }

        let is_active = active_idx == Some(i);
        // Smooth organic twinkle phase unique per star: some shimmer gently, others stay serene.
        let w1 = (ambient_t as f32 * node.twinkle_freq + node.twinkle_phase).sin();
        let w2 = (ambient_t as f32 * node.twinkle_freq * 0.57 + node.twinkle_phase * 1.9).sin();
        let twinkle_wave = (0.65 * w1 + 0.35 * w2) * node.twinkle_depth;

        // Smooth active highlight transition: brightens gently and eases back after completion.
        let active_mix = if is_active {
            1.0
        } else {
            let since_end = (t - node.end.max(node.start)).max(0.0);
            theme::ease_out((1.0 - (since_end / 0.35) as f32).clamp(0.0, 1.0))
        };
        if active_mix > 0.0 && active_mix < 1.0 {
            animating = true;
        }

        if core_t > 0.001 {
            let role_scale = match node.role {
                WordRole::Anchor => 1.12f32,
                WordRole::Supporting => 1.0,
                WordRole::Minor => 0.90,
            };
            let twinkle_scale = 1.0 + 0.11 * twinkle_wave;
            let active_scale = 1.0 + 0.34 * active_mix;
            let star_r = base_star_r * role_scale * twinkle_scale * active_scale * (0.58 + 0.42 * star_t);
            let twinkle_alpha = (1.0 + 0.16 * twinkle_wave).clamp(0.76, 1.14);
            let base_alpha = (0.86 + 0.12 * active_mix) * twinkle_alpha * alpha_scale;

            let star_outer = theme::lerp_color(stop.star, stop.star_active, active_mix);
            let star_warm_bright = theme::lerp_color(star_outer, stop.word_active, (0.35 + 0.18 * twinkle_wave).clamp(0.15, 0.55));
            let active_core = theme::lerp_color(star_warm_bright, Color32::from_rgb(232, 86, 94), active_mix * 0.65);

            paint_star(
                painter,
                node.dot,
                star_r,
                star_outer,
                active_core,
                star_t * base_alpha,
                core_t * base_alpha,
                halo_t * base_alpha,
                active_mix,
                twinkle_wave,
            );
        }

        if word_t > 0.001 {
            let hold_bright = if is_active {
                1.0
            } else {
                let since_end = (t - node.end.max(node.start)).max(0.0);
                (1.0 - (since_end / 0.24) as f32).clamp(0.0, 1.0)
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

/// Renders a tiny celestial 4-point star with delicate multi-layer halo, crisp rays, and luminous core.
#[allow(clippy::too_many_arguments)]
fn paint_star(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    outer_color: Color32,
    core_color: Color32,
    star_alpha: f32,
    core_alpha: f32,
    halo_alpha: f32,
    active_mix: f32,
    twinkle_wave: f32,
) {
    // 1. Subtle feathered outer halo (restrained atmospheric aura, never an opaque orb).
    let halo_strength = (0.045 + 0.055 * active_mix + 0.018 * twinkle_wave.max(0.0)).clamp(0.02, 0.13);
    if halo_alpha > 0.001 {
        painter.circle_filled(center, radius * 2.9, theme::with_alpha(outer_color, halo_strength * 0.55 * halo_alpha));
        painter.circle_filled(center, radius * 1.75, theme::with_alpha(core_color, halo_strength * halo_alpha));
    }

    // 2. Tiny crisp 4-point celestial star geometry.
    if star_alpha > 0.001 {
        let waist = radius * 0.25;
        let tip = theme::with_alpha(outer_color, star_alpha);
        let inner = theme::with_alpha(core_color, star_alpha);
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
        mesh.colored_vertex(center, inner);
        for p in pts {
            mesh.colored_vertex(p, tip);
        }
        for i in 0..8u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 8);
        }
        painter.add(egui::Shape::mesh(mesh));
    }

    // 3. Small luminous central pinpoint core emerging first on reveal.
    if core_alpha > 0.001 {
        let core_r = (radius * 0.34).clamp(0.75, 1.35);
        painter.circle_filled(center, core_r, theme::with_alpha(core_color, (0.80 + 0.18 * active_mix) * core_alpha));
    }
}

/// Samples a closed rounded-rectangle perimeter continuously across `[0.0, 1.0]` with C1 corner continuity.
fn sample_rounded_perimeter(rect: Rect, radius: f32, s_norm: f32) -> Pos2 {
    let r = radius.min(rect.width() * 0.45).min(rect.height() * 0.45).max(0.0);
    let w = (rect.width() - 2.0 * r).max(0.0);
    let h = (rect.height() - 2.0 * r).max(0.0);
    let q = std::f32::consts::FRAC_PI_2 * r;
    let total = 2.0 * w + 2.0 * h + 4.0 * q;
    if total <= 1.0 {
        return rect.center();
    }

    let mut d = s_norm.rem_euclid(1.0) * total;
    if d < w {
        return pos2(rect.left() + r + d, rect.top());
    }
    d -= w;
    if d < q && r > 0.0 {
        let a = -std::f32::consts::FRAC_PI_2 + d / r;
        return pos2(rect.right() - r + a.cos() * r, rect.top() + r + a.sin() * r);
    }
    d -= q;
    if d < h {
        return pos2(rect.right(), rect.top() + r + d);
    }
    d -= h;
    if d < q && r > 0.0 {
        let a = d / r;
        return pos2(rect.right() - r + a.cos() * r, rect.bottom() - r + a.sin() * r);
    }
    d -= q;
    if d < w {
        return pos2(rect.right() - r - d, rect.bottom());
    }
    d -= w;
    if d < q && r > 0.0 {
        let a = std::f32::consts::FRAC_PI_2 + d / r;
        return pos2(rect.left() + r + a.cos() * r, rect.bottom() - r + a.sin() * r);
    }
    d -= q;
    if d < h {
        return pos2(rect.left(), rect.bottom() - r - d);
    }
    d -= h;
    if r > 0.0 {
        let a = std::f32::consts::PI + (d / r).min(std::f32::consts::FRAC_PI_2);
        return pos2(rect.left() + r + a.cos() * r, rect.top() + r + a.sin() * r);
    }
    rect.left_top()
}

/// Paints the restrained dark border with continuous cyclic warm luminous segments gliding smoothly around all four corners.
fn paint_stage_border(ui: &Ui, rect: Rect, palette: &Palette, stage2_alpha: f32, ambient_t: f64) {
    if stage2_alpha <= 0.01 || rect.width() < 80.0 || rect.height() < 60.0 {
        return;
    }
    let frame = rect.shrink2(vec2(
        (rect.width() * 0.022).clamp(10.0, 28.0),
        (rect.height() * 0.022).clamp(8.0, 20.0),
    ));
    let corner_r = 10.0f32;
    let stop = palette.stops[0];
    let painter = ui.painter();

    // Very thin, barely visible dark crimson base perimeter.
    painter.rect_stroke(
        frame,
        CornerRadius::same(corner_r as u8),
        Stroke::new(0.75, theme::with_alpha(stop.border, 0.24 * stage2_alpha)),
        egui::StrokeKind::Inside,
    );

    // 7.0 s continuous lap phase modulo 1.0 around the unified rounded perimeter loop.
    let phase = ((ambient_t / 7.0) % 1.0) as f32;
    let paint_comet = |head_phase: f32, arc_len: f32, steps: usize, intensity: f32| {
        let mut pts = Vec::with_capacity(steps + 1);
        for k in 0..=steps {
            let u = k as f32 / steps as f32;
            let s = head_phase - (1.0 - u) * arc_len;
            pts.push((u, sample_rounded_perimeter(frame, corner_r, s)));
        }
        for k in 0..steps {
            let u = 0.5 * (pts[k].0 + pts[k + 1].0);
            // Graceful comet envelope peaking near head (`u ≈ 0.78`) and feathering smoothly to 0 at both ends.
            let env = (u.powf(0.8) * std::f32::consts::PI).sin().max(0.0).powf(1.35) * intensity;
            if env <= 0.005 {
                continue;
            }
            let seg = [pts[k].1, pts[k + 1].1];
            let outer_c = theme::lerp_color(stop.star_active, stop.line, 0.45);
            let inner_c = theme::lerp_color(stop.star_active, stop.word_prominent, 0.52);
            let core_c = theme::lerp_color(stop.word_prominent, stop.word_active, u.clamp(0.0, 1.0));

            painter.line_segment(seg, Stroke::new(3.6, theme::with_alpha(outer_c, 0.12 * env * stage2_alpha)));
            painter.line_segment(seg, Stroke::new(1.8, theme::with_alpha(inner_c, 0.34 * env * stage2_alpha)));
            painter.line_segment(seg, Stroke::new(0.90, theme::with_alpha(core_c, 0.84 * env * stage2_alpha)));
        }
    };

    paint_comet(phase, 0.145, 76, 1.0);
    paint_comet(phase + 0.50, 0.085, 48, 0.42);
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

type TimedWord = (String, f64, f64);
type PhraseGroup = (Vec<TimedWord>, bool);

fn extract_batches(lyrics: &Lyrics) -> Vec<BatchSpec> {
    if lyrics.sync == Sync::None {
        return Vec::new();
    }

    // Step 1: Collect monotonic words inside each complete lyrical phrase while tracking instrumental breaks.
    let mut phrases: Vec<PhraseGroup> = Vec::new();
    let mut prev_start = f64::NEG_INFINITY;
    let mut saw_break = false;
    for (li, line) in lyrics.lines.iter().enumerate() {
        if line.instrumental || (line.text.trim().is_empty() && line.parts.is_empty()) {
            if line.instrumental {
                saw_break = true;
            }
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
            phrases.push((phrase, saw_break));
            saw_break = false;
        }
    }

    // Step 2: Split overly long clauses gracefully at punctuation or pauses (prefer <= 12 words, max 15).
    let mut split_phrases: Vec<PhraseGroup> = Vec::with_capacity(phrases.len());
    for (phrase, brk) in phrases {
        let before = split_phrases.len();
        split_long_phrase(phrase, &mut split_phrases);
        if let Some(first_new) = split_phrases.get_mut(before) {
            first_new.1 = brk;
        }
    }

    // Step 3: Coalesce adjacent close clauses into richer 8-12 word batches (up to 15 max) unless separated.
    let mut grouped: Vec<Vec<(String, f64, f64)>> = Vec::with_capacity(split_phrases.len());
    for (p, sep_before) in split_phrases {
        let can_merge = !sep_before
            && grouped.last().is_some_and(|prev| {
                let gap = p.first().map_or(f64::INFINITY, |w| w.1) - prev.last().map_or(0.0, |w| w.2);
                let span = p.last().map_or(0.0, |w| w.2) - prev.first().map_or(0.0, |w| w.1);
                let combined = prev.len() + p.len();
                let wants_grow = prev.len() < 8 && combined <= 13 && gap <= 1.05;
                let crisp_pair = prev.len() <= 7 && combined <= 12 && gap <= 0.85;
                let tail_attach = p.len() <= 3 && combined <= 14 && gap <= 0.50;
                let short_merge = prev.len() <= 2 && combined <= 9 && gap <= 1.15;
                (wants_grow || crisp_pair || tail_attach || short_merge) && span <= 7.8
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
        let ideal_hold_end = (last_end + 0.58).max(last_start + 0.44);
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

fn split_long_phrase(mut phrase: Vec<TimedWord>, out: &mut Vec<PhraseGroup>) {
    while phrase.len() > 12 {
        let n = phrase.len();
        let max_chunk = if n <= 15 { n } else { 12 };
        let lo = 5usize.min(n.saturating_sub(3));
        let hi = 12usize.min(n.saturating_sub(3));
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
        // Keep 13..=15 word continuous phrases intact when there's no strong pause or punctuation break.
        if n <= 15
            && best_split.is_some_and(|(cut, _)| {
                let tail = phrase[cut - 1].0.trim();
                let pause = (phrase[cut].1 - phrase[cut - 1].2).max(0.0);
                !tail.ends_with([',', ';', '—', '?', '!', '.']) && pause < 0.28
            })
        {
            out.push((phrase, false));
            return;
        }
        let split_at = best_split.map(|(c, _)| c).unwrap_or(max_chunk.min(10));
        let rest = phrase.split_off(split_at);
        out.push((phrase, false));
        phrase = rest;
    }
    if !phrase.is_empty() {
        out.push((phrase, false));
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
    let mut edges = Vec::new();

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
        let (placed, graph_edges, has_overlap) = compose_batch(rect, seed, batch_idx, &roles, &sizes, avg_px, rtl);
        placements = placed;
        edges = graph_edges;
        if !has_overlap || attempt == 2 {
            break;
        }
        scale_mul *= 0.91;
    }

    let nodes = bspec
        .words
        .iter()
        .enumerate()
        .zip(roles)
        .zip(galleys)
        .zip(placements)
        .map(|((((i, w), role), galley), (dot, label_rect))| {
            let mut trng = Rng(
                seed ^ ((batch_idx as u64 + 1).wrapping_mul(0xD6E8_FEB8_6659_FD93))
                    ^ ((i as u64 + 1).wrapping_mul(0xA5A3_564E_27F8_865D)),
            );
            let twinkle_phase = trng.range(0.0, std::f32::consts::TAU);
            let twinkle_freq = std::f32::consts::TAU / trng.range(2.2, 4.8);
            // ~25% of stars hold a serene steady gleam; others breathe smoothly at organic depths.
            let twinkle_depth = if trng.f32() < 0.25 {
                trng.range(0.18, 0.36)
            } else {
                trng.range(0.55, 1.0)
            };
            Node {
                galley,
                role,
                dot,
                label_rect,
                start: w.start,
                end: w.end,
                next_start: w.next_start,
                line_dur: w.line_dur,
                twinkle_phase,
                twinkle_freq,
                twinkle_depth,
            }
        })
        .collect();

    Batch {
        nodes,
        edges,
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
    MultiBranch,      // Template 1: Anchor hub with asymmetric radiating branches
    IrregularPolygon, // Template 2: Connected asymmetric polygon + outer cosmic tail
    DualCluster,      // Template 3: Two distinct nearby clusters joined by a clean bridge
    AsymmetricCrown,  // Template 4: Multi-altitude forked star formation around anchor stars
    MultiDirectional, // Template 5: Crisp multi-vector celestial turns with brace triangles
    OrganicLattice,   // Template 6: Sparse bi-level irregular constellation network
}

fn candidate_patterns(n: usize) -> &'static [Pattern] {
    match n {
        0..=5 => &[
            Pattern::IrregularPolygon,
            Pattern::AsymmetricCrown,
            Pattern::MultiDirectional,
            Pattern::MultiBranch,
        ],
        6..=8 => &[
            Pattern::MultiBranch,
            Pattern::IrregularPolygon,
            Pattern::DualCluster,
            Pattern::AsymmetricCrown,
            Pattern::MultiDirectional,
            Pattern::OrganicLattice,
        ],
        _ => &[
            Pattern::MultiBranch,
            Pattern::DualCluster,
            Pattern::IrregularPolygon,
            Pattern::OrganicLattice,
            Pattern::MultiDirectional,
            Pattern::AsymmetricCrown,
        ],
    }
}

fn compose_batch(
    rect: Rect,
    seed: u64,
    batch_idx: usize,
    roles: &[WordRole],
    word_sizes: &[Vec2],
    avg_font_px: f32,
    rtl: bool,
) -> (Vec<(Pos2, Rect)>, Vec<EdgeSpec>, bool) {
    let n = word_sizes.len();
    if n == 0 {
        return (Vec::new(), Vec::new(), false);
    }

    let pad_x = (rect.width() * 0.065).clamp(22.0, 84.0).min(rect.width() * 0.18);
    let pad_y = (rect.height() * 0.095).clamp(20.0, 72.0).min(rect.height() * 0.20);
    let safe_labels = rect.shrink2(vec2(pad_x, pad_y));
    let label_gap = (avg_font_px * 0.34).clamp(6.0, 9.5);

    let batch_seed = seed
        ^ (batch_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ 0x517C_C1B7_2722_0A95;

    if n == 1 {
        let mut rng = Rng(batch_seed);
        let p = pos2(
            rect.center().x + rect.width() * rng.range(-0.04, 0.04),
            rect.center().y + rect.height() * rng.range(-0.03, 0.03),
        );
        let lr = place_label_fit(p, word_sizes[0], label_gap, &safe_labels, &[], &[]);
        return (vec![(p, lr)], Vec::new(), !safe_labels.contains_rect(lr));
    }

    // Weight normalized progression by word widths so long words gain spacious star clearance.
    let mut param_t = vec![0.0f32; n];
    let mut accum = 0.0f32;
    for i in 1..n {
        let w = (word_sizes[i - 1].x * 0.45 + word_sizes[i].x * 0.45 + 22.0).max(34.0);
        accum += w;
        param_t[i] = accum;
    }
    if accum > 0.0 {
        for v in &mut param_t {
            *v /= accum;
        }
    }

    // Target richer centerpiece footprints: 45-65% width & 30-50% height for normal phrases, up to ~70% width.
    let (base_wf, base_hf, max_wf, max_hf) = match n {
        2..=4 => (0.40f32, 0.28f32, 0.52f32, 0.38f32),
        5..=7 => (0.50, 0.35, 0.62, 0.45),
        8..=11 => (0.57, 0.40, 0.67, 0.49),
        _ => (0.62, 0.44, 0.71, 0.52),
    };

    let total_label_w: f32 = word_sizes.iter().map(|s| s.x).sum();
    let min_span_w = (total_label_w * 0.44 + n as f32 * 8.0).min(safe_labels.width() * max_wf);
    let patterns = candidate_patterns(n);
    let start_pat = (batch_idx + (batch_seed as usize)) % patterns.len();

    let mut best_score = f32::INFINITY;
    let mut best_result: Vec<(Pos2, Rect)> = Vec::new();
    let mut best_edges: Vec<EdgeSpec> = Vec::new();
    let mut best_has_overlap = true;

    for expand_step in 0..3 {
        let expand = match expand_step {
            0 => 1.0f32,
            1 => 1.14,
            _ => 1.28,
        };
        let wf = (base_wf * expand).max(min_span_w / rect.width().max(1.0)).min(max_wf);
        let hf = (base_hf * (1.0 + (expand - 1.0) * 0.65)).min(max_hf);
        let span_w = (rect.width() * wf).min(safe_labels.width() * 0.90).max(130.0);
        let span_h = (rect.height() * hf).min(safe_labels.height() * 0.86).max(88.0);
        let cluster_bounds = Rect::from_center_size(
            rect.center(),
            vec2(
                (span_w * 1.14).min(safe_labels.width() * 0.92),
                (span_h * 1.18).min(safe_labels.height() * 0.88),
            ),
        );

        for attempt in 0..patterns.len() {
            let pat = patterns[(start_pat + attempt) % patterns.len()];
            let mut rng = Rng(
                batch_seed
                    .wrapping_add((attempt as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
                    .wrapping_add((expand_step as u64).wrapping_mul(0x94D0_49BB_1331_11EB)),
            );
            let mut dots = generate_pattern_dots(pat, &param_t, roles, rect.center(), span_w, span_h, cluster_bounds, rtl, &mut rng);
            relax_dot_spacing(&mut dots, cluster_bounds, (avg_font_px * 1.85).max(36.0));
            let mut edges = build_constellation_edges(&dots, roles, pat, span_w, span_h);
            let mut labels = assign_batch_labels(&dots, &edges, word_sizes, label_gap, &safe_labels);
            relax_label_positions(&mut dots, &mut labels, &edges, word_sizes, cluster_bounds, &safe_labels, label_gap);
            edges = build_constellation_edges(&dots, roles, pat, span_w, span_h);
            labels = assign_batch_labels(&dots, &edges, word_sizes, label_gap, &safe_labels);

            let (score, has_overlap) = score_batch_composition(&dots, &edges, &labels, &safe_labels);
            if score < best_score {
                best_score = score;
                best_result = dots.into_iter().zip(labels).collect();
                best_edges = edges;
                best_has_overlap = has_overlap;
            }
            if !has_overlap && score < 80.0 {
                return (best_result, best_edges, false);
            }
        }
        if !best_has_overlap {
            break;
        }
    }

    (best_result, best_edges, best_has_overlap)
}

fn vlerp(a: Vec2, b: Vec2, t: f32) -> Vec2 {
    a + (b - a) * t
}

#[allow(clippy::too_many_arguments)]
fn generate_pattern_dots(
    pat: Pattern,
    param_t: &[f32],
    roles: &[WordRole],
    canvas_center: Pos2,
    span_w: f32,
    span_h: f32,
    bounds: Rect,
    rtl: bool,
    rng: &mut Rng,
) -> Vec<Pos2> {
    let n = param_t.len();
    let shift_x = span_w * rng.range(-0.07, 0.07);
    let shift_y = span_h * rng.range(-0.08, 0.08);
    let center = canvas_center + vec2(shift_x, shift_y);
    let flip_x = if rtl { -1.0 } else { 1.0 };
    let flip_y = if rng.f32() < 0.5 { -1.0 } else { 1.0 };
    let tilt = rng.range(-0.16, 0.16);
    let (st, ct) = tilt.sin_cos();

    let mut raw: Vec<Vec2> = Vec::with_capacity(n);
    match pat {
        Pattern::MultiBranch => {
            // Hub anchor near inner center with West entry arm, elevated upper wing, and lower South-East arm.
            let hub_i = roles
                .iter()
                .position(|&r| r == WordRole::Anchor)
                .unwrap_or(n / 3)
                .clamp(1.min(n - 1), (n - 2).max(1));
            let split_2 = (hub_i + (n - hub_i) / 2).clamp(hub_i + 1, n - 1);
            let hub_pt = vec2(rng.range(-0.10, 0.06) * span_w * flip_x, rng.range(-0.06, 0.08) * span_h * flip_y);
            let w_start = vec2(-0.50 * span_w * flip_x, rng.range(-0.26, 0.30) * span_h * flip_y);
            let upper_tip = vec2(rng.range(0.06, 0.34) * span_w * flip_x, -0.46 * span_h * flip_y);
            let lower_tip = vec2(0.50 * span_w * flip_x, rng.range(0.24, 0.48) * span_h * flip_y);

            for i in 0..n {
                let p = if i <= hub_i {
                    let u = i as f32 / hub_i.max(1) as f32;
                    let arch = vec2(0.0, rng.range(0.10, 0.24) * span_h * (std::f32::consts::PI * u).sin() * flip_y);
                    vlerp(w_start, hub_pt, u) + arch
                } else if i <= split_2 {
                    let u = (i - hub_i) as f32 / (split_2 - hub_i).max(1) as f32;
                    let bow = vec2(-0.06 * span_w * flip_x * (std::f32::consts::PI * u).sin(), 0.0);
                    vlerp(hub_pt, upper_tip, u) + bow
                } else {
                    let u = (i - split_2) as f32 / (n - 1 - split_2).max(1) as f32;
                    let sag = vec2(0.08 * span_w * flip_x * (std::f32::consts::PI * u).sin(), 0.0);
                    vlerp(upper_tip, lower_tip, u) + sag
                };
                raw.push(p);
            }
        }
        Pattern::IrregularPolygon => {
            // Irregular open polyhedral crown followed by an angled outer star tail.
            let poly_n = ((n as f32 * 0.62).round() as usize).clamp(3.min(n), n);
            let rx = span_w * 0.32;
            let ry = span_h * 0.42;
            let a0 = if rtl {
                0.20
            } else {
                std::f32::consts::PI * rng.range(0.95, 1.25)
            };
            let sweep = rng.range(2.9, 4.1) * if rtl { -flip_y } else { flip_y };
            let poly_center = vec2(-0.14 * span_w * flip_x, 0.0);
            for i in 0..poly_n {
                let u = i as f32 / poly_n.max(1) as f32;
                let a = a0 + sweep * u;
                let rad = rng.range(0.80, 1.18);
                raw.push(poly_center + vec2(a.cos() * rx * rad, a.sin() * ry * rad));
            }
            if poly_n < n {
                let tail_start = *raw.last().unwrap_or(&Vec2::ZERO);
                let tail_end = vec2(0.50 * span_w * flip_x, rng.range(-0.34, 0.36) * span_h * flip_y);
                let tail_len = n - poly_n;
                for j in 0..tail_len {
                    let u = (j + 1) as f32 / tail_len as f32;
                    let zig = (if j % 2 == 0 { 1.0 } else { -1.0 }) * span_h * 0.14 * flip_y;
                    let pt = vlerp(tail_start, tail_end, u) + vec2(0.0, zig * (1.0 - 0.3 * u));
                    raw.push(pt);
                }
            }
        }
        Pattern::DualCluster => {
            // Two distinct multi-point star clusters bridged smoothly near the midpoint.
            let mid_idx = (n / 2).clamp(2.min(n - 1), (n - 2).max(1));
            let c1 = vec2(-0.27 * span_w * flip_x, rng.range(0.10, 0.22) * span_h * flip_y);
            let c2 = vec2(0.27 * span_w * flip_x, rng.range(-0.22, -0.10) * span_h * flip_y);
            for i in 0..n {
                if i < mid_idx {
                    let u = i as f32 / mid_idx.max(1) as f32;
                    let a = (std::f32::consts::PI * 0.85) + u * 2.5 * flip_y;
                    let rx = span_w * 0.21;
                    let ry = span_h * 0.25;
                    raw.push(c1 + vec2(a.cos() * rx * rng.range(0.82, 1.15) * flip_x, a.sin() * ry));
                } else {
                    let u = (i - mid_idx) as f32 / (n - mid_idx).max(1) as f32;
                    let a = -std::f32::consts::PI * 0.75 + u * 2.7 * (-flip_y);
                    let rx = span_w * 0.22;
                    let ry = span_h * 0.26;
                    raw.push(c2 + vec2(a.cos() * rx * rng.range(0.82, 1.15) * flip_x, a.sin() * ry));
                }
            }
        }
        Pattern::AsymmetricCrown => {
            // Three distinct vertical height bands around prominent anchor stars.
            let profile = [-0.15f32, -0.46, 0.22, -0.36, 0.44, -0.05, 0.38, -0.42, 0.12];
            for (i, &u) in param_t.iter().enumerate() {
                let x = (u - 0.5) * span_w * flip_x + rng.range(-0.04, 0.04) * span_w;
                let base_y = profile[i % profile.len()] * flip_y;
                let y = base_y * span_h + rng.range(-0.05, 0.05) * span_h;
                raw.push(vec2(x * ct - y * st, x * st + y * ct));
            }
        }
        Pattern::MultiDirectional => {
            // Sharp directional celestial turns: climb NE -> drop SE/S -> turn ENE/N arm.
            let leg1 = (n / 3).clamp(1, (n - 2).max(1));
            let leg2 = ((n * 2) / 3).clamp(leg1 + 1, n - 1);
            let p0 = vec2(-0.48 * span_w * flip_x, 0.22 * span_h * flip_y);
            let p1 = vec2(-0.08 * span_w * flip_x, -0.44 * span_h * flip_y);
            let p2 = vec2(0.14 * span_w * flip_x, 0.42 * span_h * flip_y);
            let p3 = vec2(0.49 * span_w * flip_x, -0.18 * span_h * flip_y);
            for i in 0..n {
                let pt = if i <= leg1 {
                    let u = i as f32 / leg1.max(1) as f32;
                    vlerp(p0, p1, u)
                } else if i <= leg2 {
                    let u = (i - leg1) as f32 / (leg2 - leg1).max(1) as f32;
                    vlerp(p1, p2, u)
                } else {
                    let u = (i - leg2) as f32 / (n - 1 - leg2).max(1) as f32;
                    vlerp(p2, p3, u)
                };
                raw.push(pt + vec2(rng.range(-0.03, 0.03) * span_w, rng.range(-0.05, 0.05) * span_h));
            }
        }
        Pattern::OrganicLattice => {
            // Sparse bi-level staggered network producing rich triangular celestial cells.
            for (i, &u) in param_t.iter().enumerate() {
                let tier = match i % 3 {
                    0 => -0.34,
                    1 => 0.36,
                    _ => -0.02,
                } * flip_y;
                let stagger_x = if i % 2 == 1 { 0.035 } else { -0.03 } * span_w * flip_x;
                let x = (u - 0.5) * span_w * flip_x + stagger_x;
                let y = (tier + 0.14 * (std::f32::consts::PI * u * 1.4).sin() * flip_y) * span_h;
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

/// Builds the celestial graph: chronological lyrical backbone plus controlled polygon/hub chords
/// (keeping degrees restrained at 1-3 for normal words and up to 4 for anchor hubs, never a spiderweb).
fn build_constellation_edges(dots: &[Pos2], roles: &[WordRole], pat: Pattern, span_w: f32, span_h: f32) -> Vec<EdgeSpec> {
    let n = dots.len();
    if n <= 1 {
        return Vec::new();
    }

    let mut edges: Vec<EdgeSpec> = (1..n)
        .map(|i| EdgeSpec { a: i - 1, b: i, primary: true })
        .collect();
    if n < 4 {
        return edges;
    }

    let target_chords = match (n, pat) {
        (4..=5, _) => 1,
        (6..=7, Pattern::DualCluster) => 2,
        (6..=7, _) => 2,
        (8..=10, _) => 3,
        (11..=12, _) => 4,
        _ => 4,
    };

    let mut deg = vec![0usize; n];
    for e in &edges {
        deg[e.a] += 1;
        deg[e.b] += 1;
    }

    let min_dist = (span_w * 0.14).max(46.0);
    let max_dist = (span_w * 0.56).max(span_h * 0.88);
    let ideal_dist = span_w * 0.30;

    let mut candidates: Vec<(usize, usize, f32)> = Vec::new();
    for u in 0..n {
        for v in (u + 2)..n {
            let d = dots[u].distance(dots[v]);
            if d < min_dist || d > max_dist {
                continue;
            }
            // Reject chords slicing uncomfortably close across a third star.
            let hits_node = (0..n).any(|k| k != u && k != v && point_segment_dist(dots[k], dots[u], dots[v]) < 16.0);
            if hits_node {
                continue;
            }

            let mut score = 40.0 - ((d - ideal_dist).abs() / max_dist.max(1.0)) * 35.0;
            if roles[u] == WordRole::Anchor || roles[v] == WordRole::Anchor {
                score += 42.0; // Anchor stars naturally form 3-4 edge hub junctions
            }
            if v - u == 2 || v - u == 3 {
                score += 34.0; // Clean local triangle / quadrilateral polygons
            } else if v - u == 4 {
                score += 18.0;
            }
            candidates.push((u, v, score));
        }
    }
    candidates.sort_by(|a, b| b.2.total_cmp(&a.2));

    let mut added = 0usize;
    let mut total_crossings = 0usize;
    for (u, v, _) in candidates {
        if added >= target_chords {
            break;
        }
        let max_u = if roles[u] == WordRole::Anchor { 4 } else { 3 };
        let max_v = if roles[v] == WordRole::Anchor { 4 } else { 3 };
        if deg[u] >= max_u || deg[v] >= max_v {
            continue;
        }
        let pa = dots[u];
        let pb = dots[v];
        let dir_uv = (pb - pa).normalized();
        let mut cross_count = 0usize;
        let mut shallow_cross = false;
        for e in &edges {
            if e.a == u || e.a == v || e.b == u || e.b == v {
                continue;
            }
            if segments_intersect(pa, pb, dots[e.a], dots[e.b]) {
                cross_count += 1;
                let dir_e = (dots[e.b] - dots[e.a]).normalized();
                let sin_ang = (dir_uv.x * dir_e.y - dir_uv.y * dir_e.x).abs();
                if sin_ang < 0.42 {
                    shallow_cross = true;
                }
            }
        }
        if shallow_cross || cross_count > 1 || (cross_count > 0 && total_crossings >= 1) {
            continue;
        }
        edges.push(EdgeSpec { a: u, b: v, primary: false });
        deg[u] += 1;
        deg[v] += 1;
        total_crossings += cross_count;
        added += 1;
    }

    edges
}

fn point_segment_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 1e-4 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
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

fn assign_batch_labels(dots: &[Pos2], edges: &[EdgeSpec], word_sizes: &[Vec2], gap: f32, bounds: &Rect) -> Vec<Rect> {
    let n = dots.len();
    let mut placed: Vec<Rect> = Vec::with_capacity(n);
    for i in 0..n {
        let lr = place_label_fit(dots[i], word_sizes[i], gap, bounds, &[], &placed);
        placed.push(lr);
    }
    for i in 0..n {
        let others: Vec<Rect> = placed
            .iter()
            .enumerate()
            .filter_map(|(k, &r)| (k != i).then_some(r))
            .collect();
        placed[i] = place_label_fit_with_graph(i, dots, edges, word_sizes[i], gap, bounds, &others);
    }
    placed
}

fn place_label_fit(
    dot: Pos2,
    size: Vec2,
    gap: f32,
    bounds: &Rect,
    edges: &[EdgeSpec],
    existing: &[Rect],
) -> Rect {
    let _ = edges;
    place_label_fit_with_graph(0, &[dot], &[], size, gap, bounds, existing)
}

#[allow(clippy::too_many_arguments)]
fn place_label_fit_with_graph(
    idx: usize,
    all_dots: &[Pos2],
    edges: &[EdgeSpec],
    size: Vec2,
    gap: f32,
    bounds: &Rect,
    other_labels: &[Rect],
) -> Rect {
    let dot = all_dots[idx];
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

    // Push away from ALL incident edges at `idx` so multi-branch vertices open cleanly outside wedges.
    let mut spine = Vec2::ZERO;
    for e in edges {
        if e.a == idx {
            spine += (all_dots[e.b] - dot).normalized();
        } else if e.b == idx {
            spine += (all_dots[e.a] - dot).normalized();
        }
    }

    let mut best_rect = Rect::from_min_size(candidates[0], size);
    let mut best_pen = f32::INFINITY;

    for (cand_i, &min_pos) in candidates.iter().enumerate() {
        let r = Rect::from_min_size(min_pos, size);
        let mut pen = cand_i as f32 * 2.0;

        if spine.length_sq() > 0.05 {
            let dir = (r.center() - dot).normalized();
            pen += dir.dot(spine.normalized()) * 145.0;
        }
        if !bounds.contains_rect(r) {
            let dx = (bounds.left() - r.left()).max(0.0) + (r.right() - bounds.right()).max(0.0);
            let dy = (bounds.top() - r.top()).max(0.0) + (r.bottom() - bounds.bottom()).max(0.0);
            pen += 80_000.0 + (dx + dy) * 600.0;
        }
        for e in edges {
            let hit = segment_intersects_rect(all_dots[e.a], all_dots[e.b], r.expand(2.5));
            if hit {
                pen += if e.a == idx || e.b == idx { 6_500.0 } else { 4_500.0 };
            }
        }
        for (k, &od) in all_dots.iter().enumerate() {
            if k != idx && r.expand(5.0).contains(od) {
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
    edges: &[EdgeSpec],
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
        labels.copy_from_slice(&assign_batch_labels(dots, edges, word_sizes, label_gap, safe_labels));
    }
}

fn score_batch_composition(dots: &[Pos2], edges: &[EdgeSpec], labels: &[Rect], safe_labels: &Rect) -> (f32, bool) {
    let mut score = 0.0f32;
    let mut has_overlap = false;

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

    // Evaluate graph crossings (allow clean single intentional intersections; punish acute/excessive webs)
    // and penalize edges passing through lyric word boxes.
    let mut crossings = 0usize;
    for (ei, &e1) in edges.iter().enumerate() {
        for &e2 in edges.iter().skip(ei + 1) {
            if e1.a == e2.a || e1.a == e2.b || e1.b == e2.a || e1.b == e2.b {
                continue;
            }
            if segments_intersect(dots[e1.a], dots[e1.b], dots[e2.a], dots[e2.b]) {
                crossings += 1;
                let d1 = (dots[e1.b] - dots[e1.a]).normalized();
                let d2 = (dots[e2.b] - dots[e2.a]).normalized();
                let sin_ang = (d1.x * d2.y - d1.y * d2.x).abs();
                score += if sin_ang < 0.38 { 8_000.0 } else { 2_200.0 };
            }
        }
        for (k, lr) in labels.iter().enumerate() {
            if k != e1.a && k != e1.b && segment_intersects_rect(dots[e1.a], dots[e1.b], lr.expand(2.0)) {
                score += 1_400.0;
            }
        }
    }
    if crossings > 2 {
        score += (crossings - 2) as f32 * 9_000.0;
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
        // Back-to-back medium lines coalesce toward 8-12 word batches without crossing instrumental breaks.
        let paired_lyrics = Lyrics {
            lines: vec![
                Line { start: 1000, dur: 1400, text: "Take my hand, stop".into(), parts: vec![], ..Default::default() },
                Line { start: 2500, dur: 1600, text: "Put Van the Man on the jukebox".into(), parts: vec![], ..Default::default() },
                Line { start: 6000, dur: 2000, text: "Isolated chorus starlight".into(), parts: vec![], ..Default::default() },
            ],
            sync: Sync::Line,
            provider: Provider::LrclibSynced,
            language: None,
            songwriters: vec![],
            unison: None,
        };
        let paired = extract_batches(&paired_lyrics);
        assert_eq!(paired.len(), 2);
        assert_eq!(paired[0].words.len(), 11);
        assert_eq!(paired[1].words.len(), 3);
    }

    #[test]
    fn composed_batches_have_rich_branching_structure_centered_layout_and_zero_label_overlap() {
        let phrases = [
            vec!["I've", "been", "tryna", "call", "for", "long", "enough"],
            vec!["The", "club", "isn't", "the", "best", "place", "to", "find", "a", "lover"],
            vec!["So", "the", "bar", "is", "where", "I", "go", "tonight"],
            vec!["Take", "my", "hand,", "stop", "Put", "Van", "the", "Man", "on", "the", "jukebox"],
            vec!["And", "then", "we", "start", "to", "dance,", "and", "now", "I'm", "singin'", "like", "this"],
            vec!["Come", "over", "and", "start", "up", "a", "conversation", "with", "me"],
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

            let (p1, e1, ov1) = compose_batch(screen, 42, bi, &roles, &sizes, avg_px, false);
            let (p2, e2, ov2) = compose_batch(screen, 42, bi, &roles, &sizes, avg_px, false);
            assert_eq!(p1, p2, "batch {bi} layout must be deterministic");
            assert_eq!(e1, e2, "batch {bi} graph edges must be deterministic");
            assert!(!ov1 && !ov2, "batch {bi} unexpectedly overlapped");

            // Rich multi-branch structure adds subtle structural chords beyond a single chain.
            assert!(
                e1.len() > words.len() - 1,
                "batch {bi} expected structured polygon/branch chords alongside backbone"
            );
            let mut deg = vec![0usize; words.len()];
            for e in &e1 {
                deg[e.a] += 1;
                deg[e.b] += 1;
            }
            for (i, &d) in deg.iter().enumerate() {
                let cap = if roles[i] == WordRole::Anchor { 4 } else { 3 };
                assert!(d >= 1 && d <= cap, "batch {bi} node {i} degree {d} exceeds cap {cap}");
            }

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

            let cluster_w = max_x - min_x;
            let cluster_h = max_y - min_y;
            let cluster_center_x = 0.5 * (min_x + max_x);
            let cluster_center_y = 0.5 * (min_y + max_y);
            assert!(
                cluster_w >= screen.width() * 0.36 && cluster_w <= screen.width() * 0.80,
                "batch {bi} width out of substantial centered range ({cluster_w} / {})",
                screen.width()
            );
            assert!(
                cluster_h <= screen.height() * 0.65,
                "batch {bi} height exceeded negative-space budget ({cluster_h} / {})",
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

            // Prevent chaotic spiderweb crossings across all edges in the batch graph.
            let mut crossings = 0usize;
            for (ei, &a) in e1.iter().enumerate() {
                for &b in e1.iter().skip(ei + 1) {
                    if a.a != b.a && a.a != b.b && a.b != b.a && a.b != b.b
                        && segments_intersect(dots[a.a], dots[a.b], dots[b.a], dots[b.b])
                    {
                        crossings += 1;
                    }
                }
            }
            assert!(crossings <= 2, "batch {bi} had too many edge crossings ({crossings})");
        }
    }

    #[test]
    fn cyclic_perimeter_sampler_glides_seamlessly_across_all_corners_and_wrap() {
        let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(1200.0, 640.0));
        let steps = 400;
        let mut pts: Vec<Pos2> = (0..steps)
            .map(|k| sample_rounded_perimeter(rect, 6.0, k as f32 / steps as f32))
            .collect();
        pts.push(sample_rounded_perimeter(rect, 6.0, 1.0));
        for pair in pts.windows(2) {
            let d = pair[0].distance(pair[1]);
            assert!(d < 16.0, "perimeter discontinuity detected: step dist={d}");
            assert!(rect.expand(1.0).contains(pair[0]), "perimeter sample outside rect: {:?}", pair[0]);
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
