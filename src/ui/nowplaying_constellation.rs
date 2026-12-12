//! Now Playing constellation experience (standard Now Playing window & fullscreen):
//! Stage 1: pure `#000000` cinematic album artwork + song title introduction (~3 s + fade-out).
//! Stage 2: pure `#000000` sequential lyrical batches with large readable typography, intentional
//! composed constellation paths, subtle star dots, thin animated connections, and smooth batch fades.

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

/// Laid-out constellation node with deterministic position and cached text galley.
struct Node {
    galley: Arc<Galley>,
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
    let stroke_w = (min_dim * 0.0011).clamp(0.85, 1.2);
    let base_dot_r = (min_dim * 0.0020).clamp(1.6, 2.2);
    let active_dot_r = (base_dot_r + 0.45).min(2.65);
    let painter = ui.painter();
    let mut animating = t >= batch.fade_start && t < batch.fade_end;

    // Pass 1: connecting lines within the current batch only (trimmed around subtle dots).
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
        let prev_r = if active_idx == Some(i - 1) { active_dot_r } else { base_dot_r };
        let cur_r = if active_idx == Some(i) { active_dot_r } else { base_dot_r };

        let trim_start = (prev_r + 1.0).min(dist * 0.20);
        let full_end = to - dir * (cur_r * dot_t + 0.9).min(dist * 0.20);
        let start_pt = from + dir * trim_start;
        let end_pt = start_pt.lerp(full_end, line_t);
        if start_pt.distance_sq(end_pt) <= 0.25 {
            continue;
        }

        painter.line_segment([start_pt, end_pt], Stroke::new(stroke_w, theme::with_alpha(stop.line, 0.85 * alpha_scale)));
    }

    // Pass 2: subtle dark star dots and large readable lyric words of the active batch.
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
            let target_r = if is_active { active_dot_r } else { base_dot_r };
            let r = target_r * (0.55 + 0.45 * dot_t);
            painter.circle_filled(node.dot, r, theme::with_alpha(stop.dot, 0.96 * dot_t * alpha_scale));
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
            let word_color = theme::lerp_color(stop.word, stop.word_active, hold_bright);
            let settle = vec2(0.0, 2.5 * (1.0 - word_t));
            painter.galley_with_override_text_color(
                node.label_rect.min + settle,
                node.galley.clone(),
                theme::with_alpha(word_color, 0.96 * word_t * alpha_scale),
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
        let ideal_hold_end = (last_end + 0.85).max(last_start + 0.55);
        let ideal_fade = 0.65;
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
                    (avail * 0.55).clamp(0.10, 0.34)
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

fn batch_font_px(rect: Rect, words: &[WordSpec]) -> f32 {
    let w = rect.width().max(200.0);
    let h = rect.height().max(160.0);
    let scale_dim = (w * 0.66).min(h * 1.12);
    let n = words.len();
    let total_chars: usize = words.iter().map(|s| s.text.chars().count()).sum();

    let tier_mult = if n <= 4 && total_chars <= 24 {
        0.056
    } else if n <= 6 && total_chars <= 38 {
        0.049
    } else if n <= 9 && total_chars <= 56 {
        0.043
    } else {
        0.039
    };
    let max_px = if n <= 4 {
        42.0
    } else if n <= 7 {
        38.0
    } else if n <= 10 {
        34.0
    } else {
        30.0
    };
    let min_px = if w >= 900.0 && h >= 580.0 {
        if n <= 10 { 28.0 } else { 24.0 }
    } else if w >= 680.0 && h >= 360.0 {
        if n <= 10 { 22.0 } else { 19.0 }
    } else {
        17.0
    };
    (scale_dim * tier_mult).clamp(min_px, max_px)
}

fn build_batches(ui: &Ui, rect: Rect, seed: u64, specs: &[BatchSpec]) -> Vec<Batch> {
    specs
        .iter()
        .enumerate()
        .map(|(bi, bspec)| build_single_batch(ui, rect, seed, bi, bspec))
        .collect()
}

fn build_single_batch(ui: &Ui, rect: Rect, seed: u64, batch_idx: usize, bspec: &BatchSpec) -> Batch {
    let mut font_px = batch_font_px(rect, &bspec.words);
    let rtl = bspec.words.iter().any(|w| crate::bidi::rtl_base(&w.text));
    let mut galleys = Vec::new();
    let mut placements = Vec::new();

    // Try ideal responsive font scale first; step down slightly only if compact windows force overlap.
    for attempt in 0..3 {
        let font = theme::lyric_font("", crate::preset::Weight::Medium, font_px);
        galleys = bspec
            .words
            .iter()
            .map(|w| layout_word_galley(ui, &w.text, &font))
            .collect();
        let sizes: Vec<Vec2> = galleys.iter().map(|g| g.size()).collect();
        let (placed, has_overlap) = compose_batch(rect, seed, batch_idx, &sizes, font_px, rtl);
        placements = placed;
        if !has_overlap || attempt == 2 {
            break;
        }
        font_px = (font_px * 0.88).max(16.0);
    }

    let nodes = bspec
        .words
        .iter()
        .zip(galleys)
        .zip(placements)
        .map(|((w, galley), (dot, label_rect))| Node {
            galley,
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
        palette_phase: (batch_idx as f32 * 0.65) % 3.0,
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
    GentleArc,
    DiagonalFlow,
    CrescentSweep,
    OpenRing,
    CassiopeiaZigzag,
    OrganicSCurve,
}

const PATTERNS: [Pattern; 6] = [
    Pattern::GentleArc,
    Pattern::DiagonalFlow,
    Pattern::CrescentSweep,
    Pattern::OpenRing,
    Pattern::CassiopeiaZigzag,
    Pattern::OrganicSCurve,
];

fn compose_batch(rect: Rect, seed: u64, batch_idx: usize, word_sizes: &[Vec2], font_px: f32, rtl: bool) -> (Vec<(Pos2, Rect)>, bool) {
    let n = word_sizes.len();
    if n == 0 {
        return (Vec::new(), false);
    }

    let pad_x = (rect.width() * 0.08).clamp(28.0, 120.0).min(rect.width() * 0.22);
    let pad_y = (rect.height() * 0.11).clamp(26.0, 96.0).min(rect.height() * 0.24);
    let canvas = rect.shrink2(vec2(pad_x, pad_y));
    let safe_labels = rect.shrink2(vec2((pad_x * 0.45).max(14.0), (pad_y * 0.45).max(12.0)));
    let label_gap = (font_px * 0.34).clamp(9.0, 14.0);

    let batch_seed = seed
        ^ (batch_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ 0x517C_C1B7_2722_0A95;

    if n == 1 {
        let mut rng = Rng(batch_seed);
        let p = pos2(
            canvas.center().x + canvas.width() * rng.range(-0.10, 0.10),
            canvas.center().y + canvas.height() * rng.range(-0.08, 0.08),
        );
        let lr = place_label_fit(p, word_sizes[0], label_gap, &safe_labels, None, None, &[]);
        return (vec![(p, lr)], !safe_labels.contains_rect(lr));
    }

    // Weight normalized progression along curve by word widths so long words never crowd neighbors.
    let mut param_t = vec![0.0f32; n];
    let mut accum = 0.0f32;
    for i in 1..n {
        let w = (word_sizes[i - 1].x * 0.5 + word_sizes[i].x * 0.5 + 34.0).max(52.0);
        accum += w;
        param_t[i] = accum;
    }
    if accum > 0.0 {
        for v in &mut param_t {
            *v /= accum;
        }
    }

    let max_label_w = word_sizes.iter().map(|s| s.x).fold(0.0f32, f32::max);
    let max_label_h = word_sizes.iter().map(|s| s.y).fold(0.0f32, f32::max);
    let dot_bounds = safe_labels.shrink2(vec2(
        (max_label_w * 0.48 + 10.0).min(canvas.width() * 0.32),
        (max_label_h + label_gap + 6.0).min(canvas.height() * 0.25),
    ));
    let dot_bounds = if dot_bounds.width() > 40.0 && dot_bounds.height() > 40.0 {
        dot_bounds
    } else {
        canvas
    };

    // Scale formation span gracefully with batch word count so short phrases stay cohesive.
    let (frac_w, frac_h) = match n {
        2..=3 => (0.42, 0.34),
        4..=5 => (0.62, 0.52),
        6..=8 => (0.76, 0.66),
        _ => (0.86, 0.78),
    };

    let start_pat = ((batch_idx * 5 + (batch_seed as usize)) % PATTERNS.len()) % PATTERNS.len();
    let mut best_score = f32::INFINITY;
    let mut best_result: Vec<(Pos2, Rect)> = Vec::new();
    let mut best_has_overlap = true;

    for attempt in 0..PATTERNS.len() {
        let pat = PATTERNS[(start_pat + attempt) % PATTERNS.len()];
        let mut rng = Rng(batch_seed.wrapping_add((attempt as u64) * 0xBF58_476D_1CE4_E5B9));
        let mut dots = generate_pattern_dots(pat, &param_t, dot_bounds, frac_w, frac_h, rtl, &mut rng);
        relax_dot_spacing(&mut dots, dot_bounds, font_px * 1.45);
        let mut labels = assign_batch_labels(&dots, word_sizes, label_gap, &safe_labels);
        relax_label_positions(&mut dots, &mut labels, word_sizes, dot_bounds, &safe_labels, label_gap);

        let (score, has_overlap) = score_batch_composition(&dots, &labels, &safe_labels);
        if score < best_score {
            best_score = score;
            best_result = dots.into_iter().zip(labels).collect();
            best_has_overlap = has_overlap;
        }
        if !has_overlap && score < 50.0 {
            break;
        }
    }

    (best_result, best_has_overlap)
}

fn generate_pattern_dots(
    pat: Pattern,
    param_t: &[f32],
    bounds: Rect,
    frac_w: f32,
    frac_h: f32,
    rtl: bool,
    rng: &mut Rng,
) -> Vec<Pos2> {
    let n = param_t.len();
    let span_w = bounds.width() * frac_w;
    let span_h = bounds.height() * frac_h;
    let shift_x = (bounds.width() - span_w) * rng.range(-0.32, 0.32);
    let shift_y = (bounds.height() - span_h) * rng.range(-0.32, 0.32);
    let center = bounds.center() + vec2(shift_x, shift_y);
    let flip_x = if rtl { -1.0 } else { 1.0 };
    let flip_y = if rng.f32() < 0.5 { -1.0 } else { 1.0 };
    let ring_dir = if rng.f32() < 0.5 { -1.0 } else { 1.0 };
    let tilt = rng.range(-0.22, 0.22);
    let (st, ct) = tilt.sin_cos();

    let mut raw: Vec<Vec2> = Vec::with_capacity(n);
    match pat {
        Pattern::GentleArc => {
            let bow = span_h * rng.range(0.32, 0.55) * flip_y;
            for &u in param_t {
                let x = (u - 0.5) * span_w * flip_x;
                let y = -bow * (std::f32::consts::PI * u).sin() + bow * 0.35;
                let wob = rng.range(-span_h * 0.04, span_h * 0.04);
                raw.push(vec2(x * ct - (y + wob) * st, x * st + (y + wob) * ct));
            }
        }
        Pattern::DiagonalFlow => {
            let wave = span_h * rng.range(0.18, 0.28);
            for &u in param_t {
                let x = (u - 0.5) * span_w * flip_x;
                let y = (u - 0.5) * span_h * 0.68 * flip_y + wave * (std::f32::consts::TAU * u).sin() * flip_y;
                raw.push(vec2(x, y));
            }
        }
        Pattern::CrescentSweep => {
            let p0 = vec2(-0.5 * span_w * flip_x, -0.25 * span_h * flip_y);
            let p1 = vec2(rng.range(-0.08, 0.12) * span_w * flip_x, 0.58 * span_h * flip_y);
            let p2 = vec2(0.5 * span_w * flip_x, -0.30 * span_h * flip_y);
            for &u in param_t {
                let v = 1.0 - u;
                let pt = p0 * (v * v) + p1 * (2.0 * v * u) + p2 * (u * u);
                let wob = vec2(0.0, rng.range(-span_h * 0.035, span_h * 0.035));
                let r = pt + wob;
                raw.push(vec2(r.x * ct - r.y * st, r.x * st + r.y * ct));
            }
        }
        Pattern::OpenRing => {
            // Pair start angle with sweep sign so the arc always advances in reading direction without vertical drops.
            let a0 = if rtl {
                std::f32::consts::PI * rng.range(0.08, 0.30) * ring_dir
            } else if ring_dir > 0.0 {
                std::f32::consts::PI * rng.range(1.10, 1.32)
            } else {
                std::f32::consts::PI * rng.range(0.68, 0.90)
            };
            let sweep = rng.range(2.6, 3.5) * ring_dir;
            let rx = span_w * 0.44;
            let ry = span_h * 0.44;
            for &u in param_t {
                let a = a0 + sweep * u;
                let rad_jit = 1.0 + rng.range(-0.07, 0.07);
                raw.push(vec2(a.cos() * rx * rad_jit, a.sin() * ry * rad_jit));
            }
        }
        Pattern::CassiopeiaZigzag => {
            let amp = (span_h * rng.range(0.18, 0.30)).max(24.0);
            for (i, &u) in param_t.iter().enumerate() {
                let x = (u - 0.5) * span_w * flip_x;
                let sign = if i % 2 == 0 { -1.0 } else { 1.0 } * flip_y;
                let y = sign * amp * rng.range(0.75, 1.15);
                raw.push(vec2(x * ct - y * st, x * st + y * ct));
            }
        }
        Pattern::OrganicSCurve => {
            let amp = span_h * rng.range(0.28, 0.42);
            let drift = span_h * 0.25 * flip_y;
            for &u in param_t {
                let x = (u - 0.5) * span_w * flip_x;
                let y = drift * (u - 0.5) + amp * (std::f32::consts::PI * 1.45 * u).sin() * flip_y;
                raw.push(vec2(x * ct - y * st, x * st + y * ct));
            }
        }
    }

    // Re-center generated offsets and clamp cleanly within dot bounds.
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

fn derive_stop(base: Color32) -> ColorStop {
    let (h, s, _) = rgb_to_hsl(base);
    let is_neutral = s < 0.10;
    let s_dot = if is_neutral { s.min(0.08) } else { s.clamp(0.40, 0.72) };
    let s_line = if is_neutral { s.min(0.08) } else { s.clamp(0.28, 0.56) };
    let s_word = if is_neutral { s.min(0.06) } else { s.clamp(0.14, 0.36) };

    ColorStop {
        dot: color_with_luminance(h, s_dot, 0.072),
        line: color_with_luminance(h, s_line, 0.25),
        word: color_with_luminance(h, s_word, 0.49),
        word_active: color_with_luminance(h, (s_word * 0.80).min(0.30), 0.76),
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
    fn composed_batches_are_deterministic_non_overlapping_and_crossing_free() {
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
            let font_px = batch_font_px(screen, &dummy_specs);
            let sizes: Vec<Vec2> = words
                .iter()
                .map(|w| vec2(w.chars().count() as f32 * font_px * 0.52, font_px * 1.15))
                .collect();

            let (p1, ov1) = compose_batch(screen, 42, bi, &sizes, font_px, false);
            let (p2, ov2) = compose_batch(screen, 42, bi, &sizes, font_px, false);
            assert_eq!(p1, p2, "batch {bi} layout must be deterministic");
            assert!(!ov1 && !ov2, "batch {bi} unexpectedly overlapped");

            let dots: Vec<Pos2> = p1.iter().map(|(d, _)| *d).collect();
            for i in 0..p1.len() {
                assert!(screen.contains(p1[i].0), "batch {bi} dot {i} out of bounds");
                assert!(screen.contains_rect(p1[i].1), "batch {bi} label {i} out of bounds");
                for j in (i + 1)..p1.len() {
                    assert!(p1[i].0.distance(p1[j].0) > 22.0, "batch {bi} dots {i} & {j} too close");
                    assert!(!p1[i].1.intersects(p1[j].1), "batch {bi} labels {i} & {j} overlapped");
                }
            }
            for i in 1..dots.len() {
                for j in (i + 2)..dots.len() {
                    assert!(!segments_intersect(dots[i - 1], dots[i], dots[j - 1], dots[j]), "batch {bi} segments crossed");
                }
            }
        }
    }

    #[test]
    fn responsive_font_sizing_targets_desktop_range_and_scales_by_phrase_length() {
        let desktop = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 724.0));
        let make_specs = |words: &[&str]| -> Vec<WordSpec> {
            words
                .iter()
                .map(|w| WordSpec { text: (*w).to_owned(), start: 0.0, end: 0.5, next_start: 0.5, line_dur: 0.2 })
                .collect()
        };
        let short_px = batch_font_px(desktop, &make_specs(&["Wait", "for", "me", "now"]));
        let mid_px = batch_font_px(desktop, &make_specs(&["So", "the", "bar", "is", "where", "I", "go"]));
        let long_px = batch_font_px(desktop, &make_specs(&["The", "club", "isn't", "the", "best", "place", "to", "find", "a", "lover"]));

        assert!((28.0..=42.0).contains(&short_px), "short desktop size out of 28..42: {short_px}");
        assert!((28.0..=42.0).contains(&mid_px), "mid desktop size out of 28..42: {mid_px}");
        assert!((28.0..=42.0).contains(&long_px), "long desktop size out of 28..42: {long_px}");
        assert!(short_px >= mid_px && mid_px >= long_px);

        let small = Rect::from_min_size(Pos2::ZERO, vec2(680.0, 440.0));
        let small_px = batch_font_px(small, &make_specs(&["The", "club", "isn't", "the", "best", "place", "to", "find"]));
        assert!(small_px < long_px && small_px >= 16.0);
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
