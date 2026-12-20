//! where a plugin's overlay sits on screen: how far it is moved and scaled.

/// the page also keeps a resized box at least `MIN_BOX` pixels on its short side
/// and no bigger than the screen, see MIN_BOX in the overlay page
pub const MIN_SCALE: f32 = 0.25;
pub const MAX_SCALE: f32 = 4.0;

/// how far the plugin's overlay is moved and how much it is scaled. the scale
/// is about the top left of everything the plugin draws.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Layout {
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            dx: 0.0,
            dy: 0.0,
            scale: 1.0,
        }
    }
}

impl Layout {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// saved values that are not numbers, or are wild, fall back to the default
    pub fn sanitized(self) -> Self {
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        Self {
            dx: finite(self.dx, 0.0).clamp(-20_000.0, 20_000.0),
            dy: finite(self.dy, 0.0).clamp(-20_000.0, 20_000.0),
            scale: finite(self.scale, 1.0).clamp(MIN_SCALE, MAX_SCALE),
        }
    }
}
