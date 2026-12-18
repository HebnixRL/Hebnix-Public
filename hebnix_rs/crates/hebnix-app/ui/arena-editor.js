const field = id => document.getElementById(id);
const send = action => window.ipc.postMessage(JSON.stringify({ type: "arena", action }));
let state;
let request = "";
const selected = { donor: "", host: "" };
const signatures = { donors: "", hosts: "", arenas: "" };
let previews = {};
const renderedPreviews = new WeakMap();
const pickerPreviews = new Set();
let visibilityFrame = 0;
const grids = ["donors", "hosts", "arenas"];

function element(tag, className, text = "") {
  const node = document.createElement(tag);
  node.className = className;
  node.textContent = text;
  return node;
}

function button(text, action, disabled = false, style = "outline-secondary") {
  const node = element("button", "btn btn-sm btn-" + style, text);
  node.type = "button";
  node.disabled = disabled;
  node.addEventListener("click", action);
  return node;
}

// same labelled action as the Loadouts page's Import
function pluginAction(kind, label, action, disabled = false) {
  const paths = {
    folder: "M3 7V5h6l2 2h10v12H3Z",
    zip: "M12 3v12m-5-5 5 5 5-5M4 17v4h16v-4",
    refresh: "M20 3v6h-6M4 21v-6h6M20 9a8 8 0 0 0-14-3M4 15a8 8 0 0 0 14 3",
  };
  const control = button("", action, disabled);
  control.classList.add("plugin-labelled-action");
  const icon = element("span", "plugin-labelled-icon");
  icon.setAttribute("aria-hidden", "true");
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  const path = document.createElementNS(svg.namespaceURI, "path");
  path.setAttribute("d", paths[kind]);
  svg.append(path);
  icon.append(svg);
  control.append(icon, element("span", "plugin-labelled-text", label));
  return control;
}

function placeholderIcon() {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(svg.namespaceURI, "path");
  path.setAttribute("d", "M3 5h18v14H3zM3 16l5-5 4 4 3-3 6 6M16 9h.01");
  svg.append(path);
  return svg;
}

const locked = () => !state || state.busy || state.running;

// ---- tiles --------------------------------------------------------------------------------

function tile(item, grid) {
  const node = document.createElement("button");
  node.type = "button";
  node.className = "btn swapper-tile";
  node.title = item.summary ? item.name + "\n" + item.summary : item.name;
  node.dataset.arena = item.id;
  const artwork = element("span", "swapper-tile-art");
  const caption = element("span", "swapper-tile-caption");
  caption.append(element("span", "", item.name));
  node.append(artwork, caption);
  // the arena keeps its own thumbnail and name; what changed is in the tooltip and the list above
  if (grid === "arenas" && item.changed) node.append(element("span", "arena-tile-badge", "Edited"));
  node.classList.toggle("arena-tile-changed", !!item.changed);
  node.addEventListener("click", () => {
    if (grid === "arenas") {
      if (!locked()) send({ type: "edit", host: item.id });
      return;
    }
    selected[grid === "donors" ? "donor" : "host"] = item.id;
    field("bulk-confirm").hidden = true;
    refreshGrids();
  });
  return node;
}

function updateArtwork(card) {
  paintArt(card.firstElementChild, card.dataset.arena);
}

function paintArt(artwork, id) {
  const preview = previews[id];
  if (renderedPreviews.has(artwork) && renderedPreviews.get(artwork) === preview) return;
  renderedPreviews.set(artwork, preview);
  artwork.replaceChildren();
  if (preview === null) {
    artwork.append(placeholderIcon());
  } else if (preview) {
    const image = document.createElement("img");
    image.src = preview;
    image.alt = "";
    image.decoding = "async";
    artwork.append(image);
  } else {
    artwork.textContent = artwork.classList.contains("arena-picker-art") ? "" : "Loading preview…";
  }
}

function fitColumns() {
  for (const id of grids) {
    const grid = field(id);
    if (grid.offsetParent === null) continue;
    const available = grid.clientWidth - 8;
    const widest = id === "arenas" ? 7 : 5;
    const columns = Math.max(2, Math.min(widest, Math.floor((available + 8) / 128)));
    grid.style.gridTemplateColumns = `repeat(${columns},minmax(0,1fr))`;
  }
}

function gridRows(id) {
  if (id === "donors") return state.donors;
  return state.hosts;
}

function searchOf(id) {
  return field({ donors: "donor-search", hosts: "host-search", arenas: "arena-search" }[id]);
}

function refreshGrids() {
  const shown = state.full ? ["donors", "hosts"] : ["arenas"];
  for (const id of shown) {
    const rows = gridRows(id);
    const side = id === "donors" ? "donor" : "host";
    if (id !== "arenas" && !rows.some(row => row.id === selected[side])) selected[side] = "";
    const query = searchOf(id).value.trim().toLowerCase();
    const filtered = rows.filter(row => row.name.toLowerCase().includes(query));
    const signature = JSON.stringify(filtered);
    const grid = field(id);
    if (signatures[id] !== signature) {
      signatures[id] = signature;
      const scrollTop = grid.scrollTop;
      const focused = grid.contains(document.activeElement) ? document.activeElement.dataset.arena : undefined;
      grid.replaceChildren(...filtered.map(row => tile(row, id)));
      grid.scrollTop = scrollTop;
      [...grid.children].find(card => card.dataset.arena === focused)?.focus({ preventScroll: true });
    }
    const current = id === "arenas" ? state.editor?.host : selected[side];
    for (const card of grid.children) {
      const active = current === card.dataset.arena;
      card.classList.toggle("active", active);
      card.setAttribute("aria-pressed", String(active));
      updateArtwork(card);
    }
  }
  fitColumns();
  scheduleVisiblePreviews();
  if (state.full) {
    field("apply").disabled = locked() || !selected.donor || !selected.host || selected.donor === selected.host;
    field("bulk").disabled = locked() || !selected.donor || !state.bulk_targets;
    field("bulk-apply").disabled = field("bulk").disabled;
  }
}

function requestVisiblePreviews() {
  if (!state) return;
  const ids = new Set();
  // thumbnails the background editor's map pickers show come first
  for (const arena of pickerPreviews) if (!Object.hasOwn(previews, arena)) ids.add(arena);
  for (const id of grids) {
    const grid = field(id);
    if (grid.offsetParent === null) continue;
    const frame = grid.getBoundingClientRect();
    for (const card of grid.children) {
      const arena = card.dataset.arena;
      if (Object.hasOwn(previews, arena)) continue;
      const bounds = card.getBoundingClientRect();
      if (bounds.bottom > frame.top && bounds.top < frame.bottom) ids.add(arena);
    }
  }
  const next = JSON.stringify([...ids]);
  if (next !== request) {
    request = next;
    if (ids.size) send({ type: "preview", ids: [...ids] });
  }
}

function scheduleVisiblePreviews() {
  if (visibilityFrame) return;
  visibilityFrame = requestAnimationFrame(() => {
    visibilityFrame = 0;
    requestVisiblePreviews();
  });
}

for (const id of grids) {
  const grid = field(id);
  searchOf(id).addEventListener("input", () => { grid.scrollTop = 0; refreshGrids(); });
  grid.addEventListener("scroll", scheduleVisiblePreviews, { passive: true });
}
window.addEventListener("resize", () => { fitColumns(); scheduleVisiblePreviews(); });

// ---- map swapper ----------------------------------------------------------------------------

field("apply").addEventListener("click", () => send({ type: "apply", host: selected.host, donor: selected.donor }));
field("refresh").addEventListener("click", () => { previews = {}; send({ type: "refresh" }); });
field("restore-all").addEventListener("click", () => send({ type: "restore_all" }));
field("reapply").addEventListener("click", () => send({ type: "reapply" }));
field("bulk").addEventListener("click", () => { field("bulk-confirm").hidden = false; });
function closeBulkConfirmation(complete = () => {}) {
  const popup = field("bulk-confirm");
  if (popup.hidden || popup.classList.contains("is-closing")) return;
  popup.classList.add("is-closing");
  const done = () => {
    popup.hidden = true;
    popup.classList.remove("is-closing");
    complete();
  };
  const animation = popup.getAnimations().find(animation => animation.animationName === "popup-close");
  if (animation) animation.finished.then(done, done);
  else done();
}
field("bulk-cancel").addEventListener("click", () => closeBulkConfirmation());
field("bulk-apply").addEventListener("click", () => {
  const donor = selected.donor;
  closeBulkConfirmation(() => send({ type: "apply_all", donor }));
});

// ---- dialogs --------------------------------------------------------------------------------

function dismissDialog(dialog, complete) {
  if (dialog.classList.contains("is-closing")) return;
  dialog.classList.add("is-closing");
  const done = () => { dialog.remove(); complete(); };
  const animation = dialog.getAnimations().find(animation => animation.animationName === "popup-close");
  if (animation) animation.finished.then(done, done);
  else done();
}

function openModal(dialog, dismiss) {
  dialog.addEventListener("cancel", event => { event.preventDefault(); dismiss(); });
  dialog.addEventListener("click", event => {
    if (event.target !== dialog) return;
    const box = dialog.getBoundingClientRect();
    if (event.clientX < box.left || event.clientX > box.right || event.clientY < box.top || event.clientY > box.bottom) dismiss();
  });
  document.body.append(dialog);
  dialog.showModal();
}

let editorDialog = null;
let editorSignature = "";
// closed here, but the page has not said so yet: keep it closed
let editorHold = false;

function closeEditor() {
  const dialog = editorDialog;
  if (!dialog) return;
  editorDialog = null;
  editorSignature = "";
  editorHold = true;
  openPicker = "";
  pickerPreviews.clear();
  send({ type: "edit_close" });
  dismissDialog(dialog, () => {});
}

function renderEditor() {
  const model = state.editor;
  if (!model) editorHold = false;
  if (editorHold) return;
  if (!model) {
    openPicker = "";
    pickerPreviews.clear();
    if (editorDialog && !editorDialog.classList.contains("is-closing")) {
      const dialog = editorDialog;
      editorDialog = null;
      editorSignature = "";
      dismissDialog(dialog, () => {});
    }
    return;
  }
  const signature = JSON.stringify([model, state.busy, state.running]);
  if (editorDialog && signature === editorSignature) return;
  editorSignature = signature;
  const fresh = !editorDialog;
  const dialog = editorDialog || element("dialog", "tracker-detail loadout-dialog arena-dialog");
  editorDialog = dialog;
  const body = [element("h2", "h5", "Background for " + model.name)];
  if (model.level) body.push(element("p", "small text-body-secondary mb-1", "This arena loads " + model.level + "; the background changes that map."));
  if (model.full) body.push(targetPickers(model));
  body.push(element("p", "small text-body-secondary", "Each group keeps the arena's own scenery unless you pick a map to take it from."));
  body.push(presetBar(model));
  const rows = element("div", "arena-editor-groups");
  pickerPreviews.clear();
  pickerPreviews.add(model.host);
  for (const group of model.groups) {
    const label = element("label", "form-label small mb-0", group.label);
    const id = "arena-group-" + group.id;
    label.htmlFor = id;
    label.title = group.hint;
    if (group.selected) pickerPreviews.add(group.selected);
    if (openPicker === group.id) for (const option of group.options) pickerPreviews.add(option.id);
    rows.append(label, mapPicker(model, group, id));
  }
  body.push(rows);
  body.push(packageMeter(model));
  if (model.problem) body.push(element("p", "small text-warning mb-1", model.problem));
  const actions = element("div", "d-flex flex-wrap gap-2 justify-content-end mt-3");
  if (model.has_background) actions.append(button("Remove background", () => send({ type: "edit_remove" }), locked(), "outline-danger"));
  actions.append(button("Cancel", closeEditor),
    button("Apply", () => send({ type: "edit_apply" }), locked() || !!model.problem || !model.dirty, "primary"));
  body.push(actions);
  const focused = document.activeElement?.id;
  dialog.replaceChildren(...body);
  paintPickers();
  scheduleVisiblePreviews();
  if (fresh) openModal(dialog, closeEditor);
  else if (focused) document.getElementById(focused)?.focus({ preventScroll: true });
}

let presetName = "";

function selectField(id, label, value, options, change) {
  const wrap = element("div", "d-flex align-items-center gap-2 mb-2");
  const text = element("label", "form-label small mb-0", label);
  text.htmlFor = id;
  text.style.minWidth = "7rem";
  const select = element("select", "form-select form-select-sm");
  select.id = id;
  select.disabled = locked();
  for (const [optionValue, name] of options) {
    const option = element("option", "", name);
    option.value = optionValue;
    select.append(option);
  }
  select.value = value;
  select.addEventListener("change", () => change(select.value));
  wrap.append(text, select);
  return wrap;
}

// An imported code can change the arena and the map it loads before it is applied.
function targetPickers(model) {
  const box = element("div", "mb-2");
  box.append(
    selectField("arena-import-host", "Arena", model.host, model.arenas.map(arena => [arena.id, arena.name]),
      host => send({ type: "edit_host", host })),
    selectField("arena-import-map", "Map it loads", model.map,
      [["", "Keep current"], ["-", "None (its own map)"]]
        .concat(model.arenas.filter(arena => arena.id !== model.host).map(arena => [arena.id, arena.name])),
      map => send({ type: "edit_map", map })));
  return box;
}

// Saved backgrounds: load one into any arena, or save the current mix for later.
function presetBar(model) {
  const bar = element("div", "arena-presets mb-3");
  const list = element("div", "d-flex flex-wrap align-items-center gap-1 mb-2");
  list.append(element("span", "small text-body-secondary me-1", "Saved backgrounds:"));
  if (!model.presets.length) list.append(element("span", "small text-body-secondary", "none yet"));
  for (const preset of model.presets) {
    const load = button(preset.name, () => send({ type: "preset_load", name: preset.name }), locked());
    load.title = preset.summary;
    const remove = button("×", () => send({ type: "preset_delete", name: preset.name }), locked());
    remove.title = "Delete this saved background";
    remove.setAttribute("aria-label", "Delete " + preset.name);
    list.append(load, remove);
  }
  const save = element("div", "d-flex gap-2");
  const input = element("input", "form-control form-control-sm");
  input.id = "arena-preset-name";
  input.type = "text";
  input.maxLength = 40;
  input.placeholder = "Name this mix";
  input.value = presetName;
  input.addEventListener("input", () => { presetName = input.value; });
  const submit = button("Save mix", () => send({ type: "preset_save", name: presetName }), locked() || !model.can_save);
  submit.title = "Save this mix to use on other arenas";
  save.append(input, submit);
  bar.append(list, save);
  if (model.note) bar.append(element("p", "small text-body-secondary mt-1 mb-0", model.note));
  return bar;
}

const plural = (count, word) => `${count} ${word}${count === 1 ? "" : "s"}`;

// How much of the arena's scenery package room the mix uses, one block per package.
function packageMeter(model) {
  const over = model.used > model.room;
  const box = element("div", "arena-budget mt-3" + (over ? " is-over" : ""));
  const head = element("div", "arena-budget-head");
  head.append(element("span", "", "Scenery packages"), element("strong", "", `${model.used} / ${model.room}`));
  const bar = element("div", "arena-budget-bar");
  bar.setAttribute("role", "meter");
  bar.setAttribute("aria-label", "Scenery packages used");
  bar.setAttribute("aria-valuemin", "0");
  bar.setAttribute("aria-valuemax", String(model.room));
  bar.setAttribute("aria-valuenow", String(model.used));
  for (let i = 0; i < Math.max(model.room, model.used); i++) {
    bar.append(element("span", i >= model.room ? "is-over" : i < model.used ? "is-used" : ""));
  }
  // over the limit, the warning under the meter says what to do
  const note = over ? "" : `Each map you take scenery from loads its own packages next to the arena, and ${model.name} has room for ${model.room}. ` +
      "Taking several groups from one map usually costs less than spreading them out. Colour grading is free.";
  box.append(head, bar);
  if (note) box.append(element("p", "small text-body-secondary mb-0", note));
  return box;
}

const costText = (group, adds) => !group.streamed ? "" : adds ? "+" + plural(adds, "package") : "No extra packages";

// ---- map picker: a dropdown that shows each map's thumbnail ----------------------------------

let openPicker = "";

function pickerEntry(className, arena, name, detail) {
  const art = element("span", "arena-picker-art");
  art.dataset.preview = arena;
  const text = element("span", "arena-picker-text");
  text.append(element("span", "arena-picker-name", name));
  if (detail) text.append(element("small", "arena-picker-detail", detail));
  const node = element("button", className);
  node.type = "button";
  node.append(art, text);
  return node;
}

function mapPicker(model, group, id) {
  const unavailable = !group.available && !group.selected;
  const known = group.options.find(option => option.id === group.selected);
  const current = !group.selected
    ? { arena: model.host, name: "Original", detail: model.name + "'s own" }
    : { arena: group.selected, name: known ? known.name : "Unavailable here",
        detail: known ? (group.streamed ? (group.uses ? "Uses " + plural(group.uses, "package") : "Shares a package already used") : "") : "Pick another map or Original" };
  const wrap = element("div", "arena-picker");
  wrap.dataset.group = group.id;
  const trigger = pickerEntry("form-select form-select-sm arena-picker-trigger", current.arena, current.name, current.detail);
  trigger.id = id;
  trigger.title = unavailable ? "No installed map can supply this here" : group.hint;
  trigger.disabled = locked() || unavailable;
  trigger.setAttribute("aria-haspopup", "listbox");
  trigger.addEventListener("click", () => setPicker(openPicker === group.id ? "" : group.id));
  const menu = element("div", "arena-picker-menu");
  menu.setAttribute("role", "listbox");
  menu.setAttribute("aria-labelledby", id);
  const choices = [{ arena: model.host, value: null, name: "Original", detail: model.name + "'s own" }]
    .concat(group.options.map(option => ({
      arena: option.id, value: option.id, name: option.name,
      detail: option.adds > group.free
        ? `+${plural(option.adds, "package")}, only ${group.free} free`
        : costText(group, option.adds),
      tooBig: option.adds > group.free,
    })));
  if (group.selected && !known) choices.push({ arena: group.selected, value: group.selected, name: "Unavailable here" });
  if (group.streamed) {
    const head = element("div", "arena-picker-note small text-body-secondary",
      `${plural(group.free, "package")} free for ${group.label.toLowerCase()} with your other picks`);
    menu.append(head);
  }
  for (const choice of choices) {
    const item = pickerEntry("arena-picker-option" + (choice.tooBig ? " is-too-big" : ""), choice.arena, choice.name, choice.detail);
    item.setAttribute("role", "option");
    item.setAttribute("aria-selected", String((choice.value || "") === (group.selected || "")));
    item.addEventListener("click", () => {
      setPicker("");
      if ((choice.value || "") !== (group.selected || "")) send({ type: "edit_pick", group: group.id, source: choice.value });
      trigger.focus({ preventScroll: true });
    });
    menu.append(item);
  }
  wrap.addEventListener("keydown", event => {
    if (event.key !== "Escape" || openPicker !== group.id) return;
    // close the list, not the dialog
    event.preventDefault();
    event.stopPropagation();
    setPicker("");
    trigger.focus({ preventScroll: true });
  });
  wrap.append(trigger, menu);
  showPicker(wrap, openPicker === group.id && !trigger.disabled);
  return wrap;
}

function showPicker(wrap, open) {
  wrap.classList.toggle("open", open);
  wrap.firstElementChild.setAttribute("aria-expanded", String(open));
  wrap.lastElementChild.hidden = !open;
}

function setPicker(groupId) {
  openPicker = groupId;
  const group = state?.editor?.groups.find(candidate => candidate.id === groupId);
  if (group) for (const option of group.options) pickerPreviews.add(option.id);
  for (const wrap of document.querySelectorAll(".arena-picker")) {
    const open = wrap.dataset.group === groupId;
    showPicker(wrap, open);
    if (open) wrap.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }
  paintPickers();
  scheduleVisiblePreviews();
}

function paintPickers() {
  for (const art of document.querySelectorAll(".arena-picker-art")) paintArt(art, art.dataset.preview);
}

document.addEventListener("pointerdown", event => {
  if (openPicker && !event.target.closest?.(".arena-picker.open")) setPicker("");
}, true);

let importDialog = null;
let importInput = null;
let importPreview = null;
let importSignature = "";
let importTimer = 0;
let importHold = false;

function closeImport(action = "import_close") {
  const dialog = importDialog;
  if (!dialog) return;
  clearTimeout(importTimer);
  importDialog = importInput = importPreview = null;
  importSignature = "";
  importHold = true;
  send({ type: action });
  dismissDialog(dialog, () => {});
}

function renderImport() {
  const model = state.import;
  if (!model) importHold = false;
  if (importHold) return;
  if (!model) {
    if (importDialog && !importDialog.classList.contains("is-closing")) {
      const dialog = importDialog;
      importDialog = importInput = importPreview = null;
      importSignature = "";
      dismissDialog(dialog, () => {});
    }
    return;
  }
  if (!importDialog) {
    const dialog = element("dialog", "tracker-detail loadout-dialog arena-dialog");
    importInput = element("input", "form-control form-control-sm");
    importInput.type = "text";
    importInput.placeholder = "HBX1.…";
    importInput.setAttribute("aria-label", "Arena code");
    importInput.spellcheck = false;
    importInput.value = model.code || "";
    importInput.addEventListener("input", () => {
      clearTimeout(importTimer);
      importTimer = setTimeout(() => send({ type: "import_code", code: importInput.value }), 150);
    });
    importPreview = element("div", "mt-3");
    dialog.append(element("h2", "h5", "Import arena code"),
      element("p", "small text-body-secondary", "Paste a code someone shared. You will see what changes before anything is applied."),
      importInput, importPreview);
    importDialog = dialog;
    openModal(dialog, () => closeImport());
    importInput.focus();
  }
  const signature = JSON.stringify([model.preview, state.busy, state.running]);
  if (signature === importSignature) return;
  importSignature = signature;
  const preview = model.preview;
  const parts = [];
  let ready = false;
  if (preview?.error) {
    parts.push(element("p", "small text-warning", preview.error));
  } else if (preview) {
    parts.push(element("h3", "h6", preview.name));
    for (const line of preview.lines) parts.push(element("p", "small mb-1", line));
    const list = element("ul", "list-unstyled small mb-2 arena-import-rows");
    for (const row of preview.rows) {
      const item = element("li", row.works ? "" : "text-body-secondary",
        (row.works ? "✓ " : "✗ ") + row.label + ": " + row.source_name + (row.works ? "" : " (skipped: not available here)"));
      list.append(item);
    }
    if (preview.rows.length) parts.push(list);
    if (preview.blocked) parts.push(element("p", "small text-warning", preview.blocked));
    else ready = true;
  }
  const actions = element("div", "d-flex gap-2 justify-content-end mt-3");
  actions.append(button("Cancel", () => closeImport()), button("Edit and apply", () => closeImport("import_apply"), !ready || locked(), "primary"));
  parts.push(actions);
  importPreview.replaceChildren(...parts);
}

// ---- active changes -------------------------------------------------------------------------

function chip(text, warn = false) {
  return element("span", "arena-chip" + (warn ? " arena-chip-warn" : ""), text);
}

function renderActive() {
  field("restore-all").disabled = locked() || !state.active.length;
  field("restore-all").hidden = !state.active.length;
  field("reapply").hidden = !state.stale;
  field("reapply").disabled = locked();
  field("reapply").textContent = state.stale === 1 ? "Apply 1 again" : `Apply ${state.stale} again`;
  const list = field("active-list");
  if (!state.active.length) {
    list.replaceChildren(element("p", "small text-body-secondary mb-0", "No arena is changed."));
    return;
  }
  list.replaceChildren(...state.active.map(entry => {
    const row = element("div", "arena-change py-2 border-top");
    const head = element("div", "d-flex flex-wrap justify-content-between align-items-center gap-2");
    const title = element("div", "d-flex flex-wrap align-items-center gap-2");
    title.append(element("strong", "", entry.name));
    if (entry.stale) title.append(chip("Needs applying again", true));
    if (entry.offline_only) {
      const offline = chip("Offline only", true);
      offline.title = "Online servers cannot reach all of the swapped map";
      title.append(offline);
    }
    const buttons = element("div", "d-flex flex-wrap gap-2");
    if (!entry.legacy) {
      if (!state.full) buttons.append(button("Edit", () => send({ type: "edit", host: entry.host }), locked() || !state.analysis.ready));
      const copy = button("Copy code", () => send({ type: "copy", host: entry.host }));
      copy.title = "Copy a code others can import";
      buttons.append(copy);
      if (entry.map && entry.background.length) buttons.append(button("Remove map swap", () => send({ type: "remove_map", host: entry.host }), locked()));
    }
    buttons.append(button("Restore", () => send({ type: "restore", host: entry.host }), locked()));
    head.append(title, buttons);
    const chips = element("div", "d-flex flex-wrap gap-1 mt-1");
    chips.append(...entry.chips.map(text => chip(text)));
    row.append(head, chips);
    return row;
  }));
}

// ---- page ---------------------------------------------------------------------------------

window.showArenaEditor = next => {
  if (state?.full !== next.full) {
    selected.donor = selected.host = "";
    for (const id of grids) { field(id).scrollTop = 0; searchOf(id).value = ""; signatures[id] = ""; }
    field("bulk-confirm").hidden = true;
    request = "";
    previews = {};
  }
  state = next;
  window.patchProgress(field("patch-operation-progress"), !!state.busy, state.progress, state.status || "Updating arenas");
  Object.assign(previews, state.previews);
  field("map-instructions").textContent = state.full
    ? "Choose the map you want to play, then choose the arena it will replace entirely."
    : "Click an arena to choose where its sky, fog, trees and other scenery come from. Mix groups from different maps.";
  field("swapper").hidden = !state.full;
  field("backgrounds").hidden = state.full;
  if (!state.full && !field("background-actions").childElementCount) {
    field("background-actions").append(
      pluginAction("refresh", "Refresh", () => { previews = {}; send({ type: "refresh" }); }),
      pluginAction("folder", "Background folder", () => send({ type: "folder" })),
      pluginAction("zip", "Import", () => { if (!locked()) send({ type: "import_open" }); }));
  }
  const analysis = state.analysis;
  field("analysis").hidden = !analysis.running && !analysis.error;
  field("analysis").textContent = analysis.error ? "Could not read the maps: " + analysis.error
    : analysis.total ? `Reading maps (${analysis.done}/${analysis.total})…` : "Reading maps…";
  field("bulk-warning").textContent = state.bulk_warning;
  renderActive();
  refreshGrids();
  renderEditor();
  paintPickers();
  renderImport();
};

new ResizeObserver(() => { if (state) fitColumns(); }).observe(document.body);
window.ipc.postMessage(JSON.stringify({ type: "arena_ready" }));
