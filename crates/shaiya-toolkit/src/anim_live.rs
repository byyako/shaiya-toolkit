//! The frames of an animation preview that is being made again in a new view (after a turn or a zoom), shared between the preview worker
//! that draws them and the window that shows them. The worker draws the frame the player is on first (see
//! [`shaiya_clientdata::render::frame_order`]) and reports each picture here as it is done; the window shows the picture of the old view
//! (scaled for a zoom) until the first new one is in, then the new picture nearest to the play position. The complete result still
//! comes from the worker's job and replaces the old pictures when it arrives.

use shaiya_clientdata::render::{nearest_ready, FrameSink, View};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
struct State {
    /// Per frame, the bone points in the new view (known before the first picture).
    bones: Vec<Vec<[f32; 2]>>,
    /// Per frame, its RGBA picture; empty until drawn.
    frames: Vec<Vec<u8>>,
    width: usize,
    height: usize,
}

/// The pictures drawn so far of one render in `view`.
pub struct LiveFrames {
    id: u64,
    /// The view these pictures are drawn in.
    pub view: View,
    state: Mutex<State>,
}

impl std::fmt::Debug for LiveFrames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LiveFrames(#{})", self.id)
    }
}

impl PartialEq for LiveFrames {
    fn eq(&self, other: &LiveFrames) -> bool {
        self.id == other.id
    }
}

/// A picture of the live set: its pixels, its size and the bone points of that frame.
pub struct LivePicture {
    pub index: usize,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub bones: Vec<[f32; 2]>,
}

impl LiveFrames {
    pub fn new(view: View) -> Arc<LiveFrames> {
        Arc::new(LiveFrames { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), view, state: Mutex::new(State::default()) })
    }

    /// A number no other set has (what the window compares to know the picture it holds came from another set).
    pub fn id(&self) -> u64 {
        self.id
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The frame to show for the player's frame `want`: itself when drawn, else the nearest drawn one; `None` while nothing is drawn.
    pub fn pick(&self, want: usize) -> Option<usize> {
        let s = self.lock();
        let ready: Vec<bool> = s.frames.iter().map(|f| !f.is_empty()).collect();
        nearest_ready(&ready, want)
    }

    /// The picture of frame `index`, when it is drawn.
    pub fn picture(&self, index: usize) -> Option<LivePicture> {
        let s = self.lock();
        let rgba = s.frames.get(index).filter(|f| !f.is_empty())?;
        Some(LivePicture { index, width: s.width, height: s.height, rgba: rgba.clone(), bones: s.bones.get(index).cloned().unwrap_or_default() })
    }

    /// The bone points of frame `index` in this view.
    pub fn bones_at(&self, index: usize) -> Option<Vec<[f32; 2]>> {
        self.lock().bones.get(index).cloned()
    }

    /// How many pictures are drawn.
    pub fn drawn(&self) -> usize {
        self.lock().frames.iter().filter(|f| !f.is_empty()).count()
    }
}

/// What the worker reports through: nothing when the render has no live set (a first opening of the file).
pub struct Feed<'a>(pub Option<&'a LiveFrames>);

impl FrameSink for Feed<'_> {
    fn bones(&mut self, bones: &[Vec<[f32; 2]>]) {
        if let Some(l) = self.0 {
            let mut s = l.lock();
            s.bones = bones.to_vec();
            s.frames = vec![Vec::new(); bones.len()];
        }
    }

    fn frame(&mut self, index: usize, width: usize, height: usize, rgba: &[u8]) {
        if let Some(l) = self.0 {
            let mut s = l.lock();
            if let Some(slot) = s.frames.get_mut(index) {
                *slot = rgba.to_vec();
                s.width = width;
                s.height = height;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_shown_until_the_first_picture_and_then_the_nearest_one() {
        let live = LiveFrames::new(View::DEFAULT);
        assert_eq!(live.pick(3), None, "nothing is drawn: the window keeps the old picture");
        let mut feed = Feed(Some(&live));
        feed.bones(&vec![vec![[1.0, 2.0]]; 6]);
        assert_eq!((live.pick(3), live.drawn()), (None, 0), "the bone points alone are not a picture");
        feed.frame(3, 2, 1, &[9; 8]);
        assert_eq!(live.pick(3), Some(3));
        assert_eq!(live.pick(5), Some(3), "a frame not drawn yet shows the nearest one");
        feed.frame(5, 2, 1, &[7; 8]);
        assert_eq!((live.pick(4), live.pick(5), live.pick(0)), (Some(3), Some(5), Some(3)));
        let p = live.picture(5).unwrap();
        assert_eq!((p.index, p.width, p.height, p.rgba[0], p.bones.len()), (5, 2, 1, 7, 1));
        assert!(live.picture(4).is_none());
    }

    #[test]
    fn every_set_has_its_own_id_and_a_missing_feed_ignores_reports() {
        let (a, b) = (LiveFrames::new(View::DEFAULT), LiveFrames::new(View::DEFAULT));
        assert_ne!(a.id(), b.id());
        assert_ne!(*a, *b);
        let mut none = Feed(None);
        none.bones(&[Vec::new()]);
        none.frame(0, 1, 1, &[1; 4]);
        assert_eq!(a.drawn(), 0);
    }
}
