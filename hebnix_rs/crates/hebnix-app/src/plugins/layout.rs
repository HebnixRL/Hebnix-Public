//! where a plugin's overlay sits on screen, for `hebnix.draw.move` and friends.
//!
//! the plugin turns move / resize on, the user drags the box the overlay shows
//! around everything the plugin draws, and the result is saved in the plugin's
//! own settings. draw plugins get it applied to every primitive, page plugins as
//! a css transform on their iframe.

use super::store::PluginStore;

const KEY_X: &str = "__layout_x";
const KEY_Y: &str = "__layout_y";
const KEY_SCALE: &str = "__layout_scale";

pub use crate::layout::{Layout, MAX_SCALE, MIN_SCALE};

/// per plugin, lives in its host context
#[derive(Clone, Debug)]
pub struct LayoutState {
    /// `hebnix.draw.move.min_scale` / `max_scale`: how far the user can resize
    /// this plugin, within MIN_SCALE and MAX_SCALE
    pub min_scale: f32,
    pub max_scale: f32,
    /// `hebnix.draw.move`: the box can be dragged
    pub move_on: bool,
    /// `hebnix.draw.move.resize`: the corners can be dragged
    pub resize_on: bool,
    pub layout: Layout,
    /// everything the plugin drew last frame, before the layout moved it. None
    /// for a page plugin (the page reports its own) and while nothing is drawn.
    pub bounds: Option<(f32, f32, f32, f32)>,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            min_scale: MIN_SCALE,
            max_scale: MAX_SCALE,
            move_on: false,
            resize_on: false,
            layout: Layout::default(),
            bounds: None,
        }
    }
}

impl LayoutState {
    /// the layout kept inside this plugin's own limits, which can change after
    /// a scale was saved
    pub fn effective(&self) -> Layout {
        Layout {
            scale: self.layout.scale.clamp(self.min_scale, self.max_scale.max(self.min_scale)),
            ..self.layout
        }
    }

    pub fn set_limits(&mut self, min: Option<f32>, max: Option<f32>) {
        let valid = |v: f32| v.is_finite().then_some(v.clamp(MIN_SCALE, MAX_SCALE));
        if let Some(min) = min.and_then(valid) {
            self.min_scale = min;
        }
        if let Some(max) = max.and_then(valid) {
            self.max_scale = max;
        }
        if self.min_scale > self.max_scale {
            std::mem::swap(&mut self.min_scale, &mut self.max_scale);
        }
    }

    pub fn load(store: &PluginStore) -> Self {
        let layout = Layout {
            dx: store.get_number(KEY_X, 0.0) as f32,
            dy: store.get_number(KEY_Y, 0.0) as f32,
            scale: store.get_number(KEY_SCALE, 1.0) as f32,
        }
        .sanitized();
        Self {
            layout,
            ..Self::default()
        }
    }

    pub fn active(&self) -> bool {
        self.move_on || self.resize_on
    }

    /// the user let go of the box, or reset: write it down. one disk write.
    pub fn save(&self, store: &mut PluginStore) {
        store.set_numbers(&[
            (KEY_X, self.layout.dx as f64),
            (KEY_Y, self.layout.dy as f64),
            (KEY_SCALE, self.layout.scale as f64),
        ]);
    }
}
