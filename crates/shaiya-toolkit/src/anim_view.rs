//! The `.ANI` player of the Archive tab: the frames are already rendered (on the worker thread, see `preview::anim_preview`), so this
//! only moves the time, swaps one texture and draws the bone lines over it. Time runs at 30 key units per second.

use crate::preview::{AnimBoneRow, FieldRow, MeshChoice, PreviewData};
use crate::preview_controls::PreviewControls;
use egui::{Color32, RichText, Stroke, TextureHandle};
use shaiya_ui::theme::Pal;

/// The one texture of the frame on screen: the frame it shows and, when that picture came from a render in a new view, which render and
/// what the picture and its bone points are (kept for "Save frame as PNG..." and the bones).
pub struct AnimTex {
    pub handle: TextureHandle,
    pub idx: usize,
    pub live: Option<LiveShot>,
}

/// A picture of a live set held by the texture.
pub struct LiveShot {
    pub id: u64,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub bones: Vec<[f32; 2]>,
}

/// What the picture area does for the player's frame `idx` in this frame of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// Keep the picture that is up (the new render has nothing nearer yet; a picture is never taken away).
    Hold,
    /// The frame of the data on screen (the old view).
    Old(usize),
    /// A frame of the live render `id`.
    Live { id: u64, index: usize },
}

/// Chooses what to show. `old_ready`: the data has a picture for `idx`. `live`: the id of the render in progress and the drawn frame
/// nearest to `idx` (`None` while it has drawn none). `held`: the picture the texture holds, as (render id if it came from one, frame).
pub fn choose_show(idx: usize, old_ready: bool, live: Option<(u64, Option<usize>)>, held: Option<(Option<u64>, usize)>) -> Show {
    if let Some((id, Some(index))) = live {
        return if held == Some((Some(id), index)) { Show::Hold } else { Show::Live { id, index } };
    }
    match held {
        // a picture of a new view that is up stays up until the next one is drawn
        Some((Some(_), _)) if live.is_some() => Show::Hold,
        Some((None, i)) if i == idx => Show::Hold,
        _ if old_ready => Show::Old(idx),
        _ => Show::Hold,
    }
}

/// Key units per second of an `.ANI` (fixed). A `.VANI` plays one step per `frame_ms`, a framed `.3DO` at its own rate: see `AnimPlayer::rate`.
pub const KEYS_PER_SECOND: f32 = 30.0;

/// The longest step the clock takes in one frame, in seconds (a stalled window does not jump).
const DT_MAX: f32 = 0.1;

#[derive(Clone, Debug, PartialEq)]
pub struct AnimPlayer {
    /// The time in key units.
    pub t: f32,
    pub playing: bool,
    pub looping: bool,
    pub show_bones: bool,
    /// Source frames per second: [`KEYS_PER_SECOND`] for an `.ANI`, `1000 / frame_ms` for a `.VANI`, the file's frame rate for a framed `.3DO`.
    pub rate: f32,
    /// True for a `.VANI` or a framed `.3DO`: the time counts whole steps or frames, so a loop wraps after the last one (at `end_key + 1`), not at it.
    pub discrete: bool,
    /// Playback speed: 0.25, 0.5, 1, 2 or 4 times the source rate.
    pub speed: f32,
}

/// The speeds of the "Speed" box.
pub const SPEEDS: [f32; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];

impl Default for AnimPlayer {
    fn default() -> Self {
        AnimPlayer { t: 0.0, playing: true, looping: true, show_bones: true, rate: KEYS_PER_SECOND, discrete: false, speed: 1.0 }
    }
}

impl AnimPlayer {
    /// Moves the time on by `dt` seconds while playing. Past the end key the time wraps when looping, else it stops there and pauses.
    pub fn advance(&mut self, dt: f32, end_key: i32) {
        if !self.playing {
            return;
        }
        let end = end_key.max(0) as f32;
        let rate = if self.rate.is_finite() && self.rate > 0.0 { self.rate } else { KEYS_PER_SECOND };
        self.t += dt * rate * if self.speed.is_finite() && self.speed > 0.0 { self.speed } else { 1.0 };
        if self.discrete {
            // steps and frames: the last one is shown for a full step before the loop wraps
            let n = end + 1.0;
            if self.t >= n {
                if self.looping {
                    self.t %= n;
                } else {
                    self.t = end;
                    self.playing = false;
                }
            }
        } else if self.t > end {
            if self.looping && end > 0.0 {
                self.t %= end;
            } else {
                self.t = end;
                self.playing = false;
            }
        }
    }

    /// Jumps to `t` (clamped to `0..=end_key`) and pauses.
    pub fn scrub(&mut self, t: f32, end_key: i32) {
        self.t = if t.is_finite() { t.clamp(0.0, end_key.max(0) as f32) } else { 0.0 };
        self.playing = false;
    }

    /// Pauses and moves `frames` pre-rendered frames on (negative: back), where frame `i` is the time `i * step`; stops at the first and the last.
    pub fn step(&mut self, frames: i32, step: f32, end_key: i32) {
        self.playing = false;
        if !(step.is_finite() && step > 0.0) {
            return;
        }
        let last = ((end_key.max(0) as f32) / step).floor() as i64;
        let now = if self.t.is_finite() { (self.t / step).floor().max(0.0) as i64 } else { 0 };
        let to = (now + i64::from(frames)).clamp(0, last);
        self.t = (to as f32 * step).min(end_key.max(0) as f32);
    }

    /// The frame to show: `min(floor(t / step), n - 1)` (0 when there are no frames).
    pub fn frame_index(&self, step: f32, n: usize) -> usize {
        if n == 0 || step <= 0.0 || !self.t.is_finite() {
            return 0;
        }
        ((self.t / step).floor().max(0.0) as usize).min(n - 1)
    }
}

/// "key 120 of 240, 4.0 s".
pub fn time_text(t: f32, end_key: i32) -> String {
    time_text_at("key", KEYS_PER_SECOND, t, end_key)
}

/// "step 12 of 60, 0.8 s": the source frame `t` of `end_key` and the seconds it is at `rate` frames per second.
pub fn time_text_at(unit: &str, rate: f32, t: f32, end_key: i32) -> String {
    let rate = if rate.is_finite() && rate > 0.0 { rate } else { KEYS_PER_SECOND };
    format!("{unit} {} of {}, {:.1} s", t.floor() as i64, end_key.max(0), t / rate)
}

/// Draws an `Anim` preview. Returns true when the person chose another mesh (`mesh` already holds the choice; the caller restarts the
/// preview with it). `tex` holds the one texture of the frame on screen and the frame it shows.
pub(crate) fn draw(ui: &mut egui::Ui, pal: &Pal, player: &mut AnimPlayer, data: &PreviewData, tex: &mut Option<AnimTex>, mesh: &mut MeshChoice, ctl: &mut PreviewControls) -> bool {
    let PreviewData::Anim { header, issues, bones, end_key, frames, mesh_choices, notes, rate, unit, .. } = data else { return false };
    player.rate = *rate;
    player.discrete = *unit != "key";
    let mut mesh_changed = false;
    for (i, line) in header.iter().enumerate() {
        if i == 0 {
            ui.label(line);
        } else {
            ui.label(RichText::new(line).color(pal.weak));
        }
    }
    for (text, is_error) in issues {
        ui.label(RichText::new(text).color(if *is_error { pal.warning } else { pal.weak }));
    }
    for note in notes {
        ui.label(RichText::new(note).color(pal.weak));
    }

    // time
    let ctx = ui.ctx().clone();
    if player.playing {
        let dt = ui.input(|i| i.stable_dt).clamp(0.0, DT_MAX);
        player.advance(dt, *end_key);
        ctx.request_repaint();
    }
    let n = frames.bones.len();

    ui.horizontal(|ui| {
        if ui.button(if player.playing { "Pause" } else { "Play" }).clicked() {
            if player.playing {
                player.playing = false;
            } else {
                if player.t >= (*end_key).max(0) as f32 && !player.looping {
                    player.t = 0.0;
                }
                player.playing = true;
            }
        }
        // frame by frame: pause and move one pre-rendered frame
        let (mut back, mut forward) = (ui.button("<").on_hover_text("One frame back (,)").clicked(), ui.button(">").on_hover_text("One frame on (.)").clicked());
        if !ctx.egui_wants_keyboard_input() {
            ctx.input(|i| {
                if !(i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command) {
                    back |= i.key_pressed(egui::Key::Comma);
                    forward |= i.key_pressed(egui::Key::Period);
                }
            });
        }
        if back {
            player.step(-1, frames.step, *end_key);
        }
        if forward {
            player.step(1, frames.step, *end_key);
        }
        ui.checkbox(&mut player.looping, "Loop");
        egui::ComboBox::from_id_salt("toolkit-anim-speed").selected_text(format!("Speed: {}x", player.speed)).show_ui(ui, |ui| {
            for s in SPEEDS {
                ui.selectable_value(&mut player.speed, s, format!("{s}x"));
            }
        });
        // only an `.ANI` has bones and a choice of meshes
        if !frames.parents.is_empty() {
            ui.checkbox(&mut player.show_bones, "Bones");
        }
        if !mesh_choices.is_empty() {
            let current = mesh_choices.iter().find(|(c, _)| c == mesh).map(|(_, l)| l.as_str()).unwrap_or("Skeleton only");
            egui::ComboBox::from_id_salt("toolkit-anim-mesh").selected_text(format!("Mesh: {current}")).show_ui(ui, |ui| {
                for (choice, label) in mesh_choices {
                    if ui.selectable_label(choice == mesh, label).clicked() && choice != mesh {
                        *mesh = choice.clone();
                        mesh_changed = true;
                    }
                }
            });
        }
    });
    if *end_key > 0 {
        ui.horizontal(|ui| {
            let mut t = player.t;
            let slider = ui.add(egui::Slider::new(&mut t, 0.0..=*end_key as f32).show_value(false));
            if slider.changed() {
                player.scrub(t, *end_key);
            }
            ui.label(time_text_at(unit, *rate, player.t, *end_key));
        });
    } else {
        ui.label(RichText::new(time_text_at(unit, *rate, player.t, *end_key)).color(pal.weak));
    }

    // the picture: one texture, set when the frame changes
    let scale = (ui.available_width() / frames.width.max(1) as f32).floor().clamp(1.0, 2.0);
    let size = egui::vec2(frames.width as f32, frames.height as f32) * scale;
    let idx = player.frame_index(frames.step, n);
    let old_ready = !frames.frames.get(idx).is_none_or(|f| f.is_empty());
    ctl.buttons(ui, old_ready || tex.is_some());
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    ctl.input(ui, &resp);
    let clip = ui.painter().with_clip_rect(rect);
    clip.rect_filled(rect, 0.0, Color32::from_gray(40));
    // a render in a new view (after a turn or a zoom) hands over its pictures as they are drawn; until the first one is in, the picture
    // of the old view stays up
    let live = ctl.live.clone();
    let held = tex.as_ref().map(|t| (t.live.as_ref().map(|l| l.id), t.idx));
    let show = choose_show(idx, old_ready, live.as_ref().map(|l| (l.id(), l.pick(idx))), held);
    // built only when uploaded (a frame change), not on every repaint
    let put = |tex: &mut Option<AnimTex>, img: egui::ColorImage, index: usize, shot: Option<LiveShot>| match tex {
        Some(t) => {
            t.handle.set(img, egui::TextureOptions::LINEAR);
            t.idx = index;
            t.live = shot;
        }
        None => *tex = Some(AnimTex { handle: ctx.load_texture("anim-frame", img, egui::TextureOptions::LINEAR), idx: index, live: shot }),
    };
    match show {
        Show::Hold => {}
        Show::Old(i) => {
            if let Some(rgba) = frames.frames.get(i) {
                put(tex, egui::ColorImage::from_rgba_unmultiplied([frames.width, frames.height], rgba), i, None);
            }
        }
        Show::Live { id, index } => {
            if let Some((l, p)) = live.as_ref().and_then(|l| Some((l, l.picture(index)?))) {
                ctl.shown = l.view;
                let img = egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.rgba);
                put(tex, img, index, Some(LiveShot { id, width: p.width, height: p.height, rgba: p.rgba, bones: p.bones }));
            }
        }
    }
    // the scale is read after the upload: a picture of the new view is not scaled
    let shown = ctl.pending_scale();
    let img_rect = if shown == 1.0 { rect } else { egui::Rect::from_center_size(rect.center(), rect.size() * shown) };
    if let Some(t) = tex {
        clip.image(t.handle.id(), img_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
    }
    if player.show_bones && !frames.parents.is_empty() {
        let points = match tex {
            Some(AnimTex { live: Some(l), .. }) => Some(&l.bones),
            Some(t) => frames.bones.get(t.idx),
            None => frames.bones.get(idx),
        };
        if let Some(points) = points {
            let to_screen = |p: [f32; 2]| egui::pos2(img_rect.min.x + p[0] / shaiya_clientdata::render::PREVIEW_SIZE[0] * img_rect.width(), img_rect.min.y + p[1] / shaiya_clientdata::render::PREVIEW_SIZE[1] * img_rect.height());
            let line = Stroke::new(1.5, Color32::from_rgb(255, 200, 60));
            for (i, p) in points.iter().enumerate() {
                if !(p[0].is_finite() && p[1].is_finite()) {
                    continue;
                }
                if let Some(q) = usize::try_from(frames.parents[i]).ok().and_then(|pi| points.get(pi)).filter(|q| q[0].is_finite() && q[1].is_finite()) {
                    ui.painter().line_segment([to_screen(*q), to_screen(*p)], line);
                }
                ui.painter().circle_filled(to_screen(*p), 2.0, Color32::from_rgb(255, 120, 40));
            }
        }
    }

    if !bones.is_empty() {
        bones_table(ui, bones);
    }
    mesh_changed
}

/// Draws a `Fields` preview (a `.MANI`): the header, the notes and the table of fields with their inferred meanings.
pub(crate) fn draw_fields(ui: &mut egui::Ui, pal: &Pal, data: &PreviewData) {
    let PreviewData::Fields { header, notes, rows } = data else { return };
    ui.label(header);
    for note in notes {
        ui.label(RichText::new(note).color(pal.weak));
    }
    fields_table(ui, rows);
}

/// The meaning column of a field row: the meaning, with " (inferred)" when the meaning is an inference.
pub fn meaning_label(r: &FieldRow) -> String {
    if r.inferred { format!("{} (inferred)", r.meaning) } else { r.meaning.clone() }
}

fn fields_table(ui: &mut egui::Ui, rows: &[FieldRow]) {
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new("toolkit-fields-grid").striped(true).show(ui, |ui| {
            for h in ["Offset", "Field", "Meaning", "Value"] {
                ui.label(RichText::new(h).strong());
            }
            ui.end_row();
            for r in rows {
                ui.label(r.offset.to_string());
                ui.label(&r.name);
                ui.label(meaning_label(r));
                ui.label(RichText::new(&r.value).monospace()).on_hover_text(&r.raw);
                ui.end_row();
            }
        });
    });
}

fn bones_table(ui: &mut egui::Ui, bones: &[AnimBoneRow]) {
    let key = |k: Option<i32>| k.map_or("-".to_string(), |k| k.to_string());
    egui::CollapsingHeader::new(format!("Bones ({})", bones.len())).id_salt("toolkit-anim-bones").show(ui, |ui| {
        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
            egui::Grid::new("toolkit-anim-bones-grid").striped(true).show(ui, |ui| {
                for h in ["Bone", "Parent", "Rotation keys", "Translation keys", "First key", "Last key"] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for b in bones {
                    ui.label(b.index.to_string());
                    ui.label(b.parent.to_string());
                    ui.label(b.rot_keys.to_string());
                    ui.label(b.trans_keys.to_string());
                    ui.label(key(b.first_key));
                    ui.label(key(b.last_key));
                    ui.end_row();
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_on_screen_is_never_taken_away_while_a_new_view_is_drawn() {
        // no live render: the frame of the data, kept while it is the one on screen
        assert_eq!(choose_show(4, true, None, None), Show::Old(4));
        assert_eq!(choose_show(4, true, None, Some((None, 4))), Show::Hold);
        assert_eq!(choose_show(5, true, None, Some((None, 4))), Show::Old(5));
        assert_eq!(choose_show(5, false, None, None), Show::Hold, "nothing to show yet");
        // a live render that has drawn nothing: the old view goes on playing, so the picture is there and moves
        assert_eq!(choose_show(5, true, Some((7, None)), Some((None, 4))), Show::Old(5));
        assert_eq!(choose_show(4, true, Some((7, None)), Some((None, 4))), Show::Hold);
        // the first new picture replaces the old one at once
        assert_eq!(choose_show(4, true, Some((7, Some(4))), Some((None, 4))), Show::Live { id: 7, index: 4 });
        // a drawn frame near the play position stands in; the same one is not uploaded twice
        assert_eq!(choose_show(9, true, Some((7, Some(4))), Some((Some(7), 3))), Show::Live { id: 7, index: 4 });
        assert_eq!(choose_show(9, true, Some((7, Some(4))), Some((Some(7), 4))), Show::Hold);
        // a newer render that has drawn nothing yet keeps the picture of the earlier one up (no flash back to the old view)
        assert_eq!(choose_show(9, true, Some((8, None)), Some((Some(7), 4))), Show::Hold);
        assert_eq!(choose_show(9, true, Some((8, Some(9))), Some((Some(7), 4))), Show::Live { id: 8, index: 9 });
        // a render that was cancelled and left no live set: the data's frames come back
        assert_eq!(choose_show(9, true, None, Some((Some(7), 4))), Show::Old(9));
    }

    #[test]
    fn advance_is_30_keys_per_second() {
        let mut p = AnimPlayer::default();
        p.advance(0.5, 240);
        assert!((p.t - 15.0).abs() < 1e-4, "{}", p.t);
        p.advance(1.0, 240);
        assert!((p.t - 45.0).abs() < 1e-4, "{}", p.t);
        assert!(p.playing);
        let mut paused = AnimPlayer { playing: false, ..AnimPlayer::default() };
        paused.advance(1.0, 240);
        assert_eq!(paused.t, 0.0, "a paused player does not move");
    }

    #[test]
    fn looping_wraps_and_not_looping_stops_and_pauses() {
        let mut p = AnimPlayer { t: 29.0, ..AnimPlayer::default() };
        p.advance(0.1, 30); // 29 + 3 = 32 -> wraps to 2
        assert!((p.t - 2.0).abs() < 1e-4 && p.playing, "{} {}", p.t, p.playing);
        let mut q = AnimPlayer { t: 29.0, looping: false, ..AnimPlayer::default() };
        q.advance(0.1, 30);
        assert_eq!((q.t, q.playing), (30.0, false));
        let mut z = AnimPlayer::default();
        z.advance(1.0, 0);
        assert_eq!((z.t, z.playing), (0.0, false), "an animation with no length does not loop");
    }

    #[test]
    fn scrub_clamps_and_pauses() {
        let mut p = AnimPlayer::default();
        p.scrub(500.0, 240);
        assert_eq!((p.t, p.playing), (240.0, false));
        p.playing = true;
        p.scrub(-5.0, 240);
        assert_eq!((p.t, p.playing), (0.0, false));
        p.scrub(f32::NAN, 240);
        assert_eq!(p.t, 0.0);
    }

    #[test]
    fn frame_index_follows_the_step_and_clamps() {
        let mut p = AnimPlayer::default();
        for (t, step, n, want) in [(0.0, 1.0, 241, 0), (120.0, 1.0, 241, 120), (12.9, 5.0, 201, 2), (1000.0, 5.0, 201, 200), (240.0, 1.0, 241, 240), (50.0, 1.0, 0, 0)] {
            p.t = t;
            assert_eq!(p.frame_index(step, n), want, "t {t} step {step} n {n}");
        }
    }

    #[test]
    fn the_time_text_names_key_and_seconds() {
        assert_eq!(time_text(120.0, 240), "key 120 of 240, 4.0 s");
        assert_eq!(time_text(0.0, 0), "key 0 of 0, 0.0 s");
    }

    #[test]
    fn vani_plays_one_step_per_frame_ms() {
        // 66 ms per step: 15.15 steps per second, so 66 ms of time is one step and a second is 15.15
        let mut p = AnimPlayer { rate: 1000.0 / 66.0, ..AnimPlayer::default() };
        p.advance(0.066, 59);
        assert!((p.t - 1.0).abs() < 1e-4, "{}", p.t);
        p.advance(1.0, 59);
        assert!((p.t - (1.0 + 1000.0 / 66.0)).abs() < 1e-3, "{}", p.t);
        // 33 ms: two steps per 66 ms
        let mut q = AnimPlayer { rate: 1000.0 / 33.0, ..AnimPlayer::default() };
        q.advance(0.066, 59);
        assert!((q.t - 2.0).abs() < 1e-4, "{}", q.t);
        // and it wraps after the last step (12 steps: 10.9 + 2 = 12.9 -> 0.9)
        let mut w = AnimPlayer { t: 10.9, rate: 1000.0 / 100.0, discrete: true, ..AnimPlayer::default() };
        w.advance(0.2, 11);
        assert!(w.playing && (w.t - 0.9).abs() < 1e-3, "{}", w.t);
    }

    #[test]
    fn a_discrete_loop_shows_the_last_step_for_a_full_step_and_wraps_after_it() {
        // 12 steps (end 11) at 10 per second
        let mut p = AnimPlayer { rate: 10.0, discrete: true, ..AnimPlayer::default() };
        p.advance(1.15, 11);
        assert!((p.t - 11.5).abs() < 1e-3 && p.playing, "step 11 is on screen: {}", p.t);
        assert_eq!(p.frame_index(1.0, 12), 11);
        p.advance(0.1, 11);
        assert!((p.t - 0.5).abs() < 1e-3, "wraps after step 11, not at it: {}", p.t);
        let mut q = AnimPlayer { rate: 10.0, discrete: true, looping: false, ..AnimPlayer::default() };
        q.advance(5.0, 11);
        assert_eq!((q.t, q.playing), (11.0, false), "stops on the last step");
        // an .ANI is continuous time and keeps its old behaviour
        let mut a = AnimPlayer { t: 10.9, rate: 10.0, ..AnimPlayer::default() };
        a.advance(0.2, 11);
        assert!((a.t - 1.9).abs() < 1e-3, "{}", a.t);
    }

    #[test]
    fn frame_step_moves_one_frame_and_pauses() {
        // frames every 5 key units: 0, 5, 10 ... 200
        let mut p = AnimPlayer { t: 12.9, ..AnimPlayer::default() };
        p.step(1, 5.0, 200);
        assert_eq!((p.t, p.playing), (15.0, false), "from frame 2 to frame 3, paused");
        p.step(-1, 5.0, 200);
        p.step(-1, 5.0, 200);
        assert_eq!(p.t, 5.0);
        p.step(-3, 5.0, 200);
        assert_eq!(p.t, 0.0, "stops at the first frame");
        p.t = 199.0;
        p.step(1, 5.0, 200);
        assert_eq!(p.t, 200.0, "stops at the last frame");
        p.step(1, 5.0, 200);
        assert_eq!(p.t, 200.0);
        let mut q = AnimPlayer { t: 3.0, ..AnimPlayer::default() };
        q.step(1, 1.0, 10);
        assert_eq!((q.t, q.playing), (4.0, false));
        q.step(1, f32::NAN, 10);
        assert_eq!(q.t, 4.0, "a bad step moves nothing");
    }

    #[test]
    fn speed_scales_the_clock() {
        for (speed, want) in [(0.25, 3.75), (0.5, 7.5), (1.0, 15.0), (2.0, 30.0), (4.0, 60.0)] {
            let mut p = AnimPlayer { speed, ..AnimPlayer::default() };
            p.advance(0.5, 240);
            assert!((p.t - want).abs() < 1e-4, "speed {speed}: {}", p.t);
        }
        let mut bad = AnimPlayer { speed: f32::NAN, ..AnimPlayer::default() };
        bad.advance(0.5, 240);
        assert!((bad.t - 15.0).abs() < 1e-4, "a bad speed plays at 1x");
    }

    #[test]
    fn the_meaning_column_says_inferred_for_an_inferred_field() {
        let r = FieldRow { offset: 0, name: "tick_ms".into(), value: "33".into(), raw: String::new(), meaning: "ms per step".into(), inferred: true };
        assert_eq!(meaning_label(&r), "ms per step (inferred)");
        assert_eq!(meaning_label(&FieldRow { inferred: false, ..r }), "ms per step");
    }

    #[test]
    fn a_framed_3do_plays_at_its_inferred_rate_and_a_bad_rate_falls_back() {
        let mut p = AnimPlayer { rate: 20.0, ..AnimPlayer::default() };
        p.advance(0.25, 10);
        assert!((p.t - 5.0).abs() < 1e-4, "{}", p.t);
        for bad in [0.0, -3.0, f32::NAN, f32::INFINITY] {
            let mut q = AnimPlayer { rate: bad, ..AnimPlayer::default() };
            q.advance(0.5, 240);
            assert!((q.t - 15.0).abs() < 1e-4, "rate {bad}: {}", q.t);
        }
        assert_eq!(AnimPlayer::default().rate, KEYS_PER_SECOND, "an .ANI keeps its 30 key units per second");
    }

    #[test]
    fn the_time_text_names_the_unit_and_the_rate() {
        assert_eq!(time_text_at("step", 1000.0 / 66.0, 15.0, 59), "step 15 of 59, 1.0 s");
        assert_eq!(time_text_at("frame", 20.0, 10.0, 10), "frame 10 of 10, 0.5 s");
        assert_eq!(time_text_at("frame", 0.0, 30.0, 60), "frame 30 of 60, 1.0 s");
    }
}
