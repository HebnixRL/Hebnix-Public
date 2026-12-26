use eframe::egui::Modifiers;
use std::collections::BTreeSet;

/// Click picks one, Ctrl+click adds or removes one, Ctrl+Shift+click adds everything
/// between the last pick and this one. The web pages follow ui/selection.js.
#[derive(Clone)]
pub struct Selection<T> {
    picked: BTreeSet<T>,
    anchor: Option<T>,
}

impl<T> Default for Selection<T> {
    fn default() -> Self { Self { picked: BTreeSet::new(), anchor: None } }
}

impl<T: Ord + Clone> Selection<T> {
    pub fn clear(&mut self) { *self = Self::default(); }
    pub fn contains(&self, item: &T) -> bool { self.picked.contains(item) }
    pub fn is_empty(&self) -> bool { self.picked.is_empty() }
    pub fn len(&self) -> usize { self.picked.len() }
    pub fn iter(&self) -> impl Iterator<Item = &T> { self.picked.iter() }
    pub fn retain(&mut self, keep: impl FnMut(&T) -> bool) { self.picked.retain(keep); }
    /// The picked item when there is exactly one.
    pub fn only(&self) -> Option<&T> { self.picked.first().filter(|_| self.picked.len() == 1) }

    /// `order` is every item in list order, so a range can span pages.
    pub fn click(&mut self, item: T, order: &[T], modifiers: Modifiers) {
        if modifiers.command && modifiers.shift {
            let find = |wanted: &T| order.iter().position(|other| other == wanted);
            if let (Some(from), Some(to)) = (self.anchor.as_ref().and_then(find), find(&item)) {
                self.picked.extend(order[from.min(to)..=from.max(to)].iter().cloned());
                return;
            }
        }
        if !modifiers.command { self.picked.clear(); }
        if !modifiers.command || modifiers.shift || !self.picked.remove(&item) { self.picked.insert(item.clone()); }
        self.anchor = Some(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_toggles_and_ctrl_shift_fills_the_range() {
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        let range = Modifiers { shift: true, ..ctrl };
        // Listed out of sort order: a range follows the list, not the values.
        let order = [5, 1, 4, 2, 3];
        let mut selection = Selection::default();
        let picked = |selection: &Selection<i32>| selection.iter().copied().collect::<Vec<_>>();

        selection.click(1, &order, range);
        assert_eq!(selection.only(), Some(&1));
        selection.click(2, &order, range);
        assert_eq!(picked(&selection), [1, 2, 4]);
        assert_eq!(selection.only(), None);
        selection.click(5, &order, range);
        assert_eq!(picked(&selection), [1, 2, 4, 5]);
        selection.click(4, &order, ctrl);
        assert_eq!(picked(&selection), [1, 2, 5]);
        selection.click(3, &order, Modifiers::default());
        assert_eq!(picked(&selection), [3]);
    }
}
