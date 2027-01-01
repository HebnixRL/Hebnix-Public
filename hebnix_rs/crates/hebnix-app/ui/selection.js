// Click picks one, Ctrl+click adds or removes one, Ctrl+Shift+click adds everything
// between the last pick and this one. The egui pages follow swapper/selection.rs.
window.hebnixSelection = () => ({
  ids: new Set(),
  anchor: null,
  clear() { this.ids.clear(); this.anchor = null; },
  // `order` is every id in list order, so a range can span pages.
  click(id, order, event) {
    if (event.ctrlKey && event.shiftKey) {
      const from = order.indexOf(this.anchor), to = order.indexOf(id);
      if (from >= 0 && to >= 0) {
        for (const between of order.slice(Math.min(from, to), Math.max(from, to) + 1)) this.ids.add(between);
        return;
      }
    }
    if (!event.ctrlKey) this.ids = new Set([id]);
    else if (event.shiftKey || !this.ids.delete(id)) this.ids.add(id);
    this.anchor = id;
  },
});
