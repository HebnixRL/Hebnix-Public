//! which part of the overlay's canvas is drawn on, and which part changed
//! since the frame before, so the Wayland surface only holds and copies that.

use tiny_skia::Pixmap;

/// a box of pixels, `right` and `bottom` outside it
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Area {
    pub fn of(width: u32, height: u32) -> Self {
        Area { left: 0, top: 0, right: width, bottom: height }
    }

    pub fn width(&self) -> u32 {
        self.right - self.left
    }

    pub fn height(&self) -> u32 {
        self.bottom - self.top
    }

    pub fn contains(&self, other: &Area) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }

    pub fn union(&self, other: &Area) -> Area {
        Area {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn intersection(&self, other: &Area) -> Option<Area> {
        let area = Area {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (area.left < area.right && area.top < area.bottom).then_some(area)
    }
}

/// the smallest box around the pixels of `rows` that `differs` picks, given
/// each row and its number. `equal` is a quick test for a row without any.
fn bounds(
    pixmap: &Pixmap,
    equal: impl Fn(usize, &[u8]) -> bool,
    differs: impl Fn(usize, usize, &[u8]) -> bool,
) -> Option<Area> {
    let width = pixmap.width() as usize;
    let mut found: Option<Area> = None;
    for (y, row) in pixmap.data().chunks_exact(width * 4).enumerate() {
        if equal(y, row) {
            continue;
        }
        let picked = |x: &usize| differs(y, *x, &row[x * 4..x * 4 + 4]);
        // only the columns that could still widen the box are looked at
        let (known_left, known_right) =
            found.map_or((width, 0), |area| (area.left as usize, area.right as usize));
        let left = (0..known_left).find(picked).unwrap_or(known_left);
        let right = (known_right..width).rev().find(picked).map_or(known_right, |x| x + 1);
        let top = found.map_or(y as u32, |area| area.top);
        found = Some(Area { left: left as u32, top, right: right as u32, bottom: y as u32 + 1 });
    }
    found
}

/// the box around everything drawn on `pixmap`, None when it's blank
pub fn drawn(pixmap: &Pixmap) -> Option<Area> {
    let blank = vec![0u8; pixmap.width() as usize * 4];
    bounds(pixmap, |_, row| row == blank, |_, _, pixel| pixel != [0; 4])
}

/// the box around what differs between two frames, None when they're the
/// same. Frames of different sizes differ everywhere.
pub fn changed(before: &Pixmap, now: &Pixmap) -> Option<Area> {
    if (before.width(), before.height()) != (now.width(), now.height()) {
        return Some(Area::of(now.width(), now.height()));
    }
    let old = before.data();
    let stride = now.width() as usize * 4;
    bounds(
        now,
        |y, row| row == &old[y * stride..(y + 1) * stride],
        |y, x, pixel| {
            let at = y * stride + x * 4;
            pixel != &old[at..at + 4]
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dotted(dots: &[(u32, u32)]) -> Pixmap {
        let mut pixmap = Pixmap::new(40, 30).unwrap();
        for (x, y) in dots {
            pixmap.data_mut()[((y * 40 + x) * 4 + 3) as usize] = 255;
        }
        pixmap
    }

    fn area(left: u32, top: u32, right: u32, bottom: u32) -> Option<Area> {
        Some(Area { left, top, right, bottom })
    }

    #[test]
    fn drawn_is_the_box_around_every_pixel() {
        assert_eq!(drawn(&dotted(&[])), None);
        assert_eq!(drawn(&dotted(&[(7, 3)])), area(7, 3, 8, 4));
        assert_eq!(drawn(&dotted(&[(0, 0), (39, 29)])), area(0, 0, 40, 30));
        // a later row wider than the ones above it on both sides
        assert_eq!(drawn(&dotted(&[(20, 2), (5, 9), (33, 9), (21, 12)])), area(5, 2, 34, 13));
    }

    #[test]
    fn changed_is_the_box_around_what_differs() {
        let before = dotted(&[(1, 1), (10, 10)]);
        assert_eq!(changed(&before, &before.clone()), None);
        // one dot gone, one new: both have to be repainted
        assert_eq!(changed(&before, &dotted(&[(1, 1), (12, 15)])), area(10, 10, 13, 16));
        let other = Pixmap::new(8, 6).unwrap();
        assert_eq!(changed(&before, &other), area(0, 0, 8, 6));
    }
}
