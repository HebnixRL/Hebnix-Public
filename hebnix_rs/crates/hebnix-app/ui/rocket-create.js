// Injected into the Rocket Create view by Hebnix, and only there. The site itself has no
// knowledge of Hebnix: this adds the Hebnix-only buttons and bridges to the app.
(() => {
  if (location.origin !== "https://create.hebnix.com" || window.__hebnix) return;
  const post = message => window.ipc.postMessage(JSON.stringify(message));
  const state = { installed: [], armed: false, menu: null, theme: undefined };

  const style = document.createElement("style");
  style.textContent = `
    .hebnix-btn { cursor: pointer; }
    header button.export-button:not([data-hebnix]), [data-hebnix-hidden] { display: none !important; }
    .hebnix-menu { position: fixed; z-index: 2147483000; min-width: 260px; max-width: 380px; max-height: 60vh;
      overflow: auto; background: #10141d; color: #e6e9f0; border: 1px solid #2c3446; border-radius: 8px;
      box-shadow: 0 12px 32px rgba(0,0,0,.5); padding: 6px; font: 13px system-ui, sans-serif; }
    .hebnix-menu h4 { margin: 8px 8px 4px; font-size: 11px; letter-spacing: .08em; text-transform: uppercase; color: #8b95ab; }
    .hebnix-menu button { display: block; width: 100%; text-align: left; background: none; border: 0; color: inherit;
      padding: 7px 8px; border-radius: 6px; cursor: pointer; font: inherit; }
    .hebnix-menu button:hover { background: #1c2434; }
    .hebnix-menu p { margin: 8px; color: #8b95ab; }
    .hebnix-toast { position: fixed; z-index: 2147483001; right: 16px; bottom: 16px; max-width: 360px; padding: 10px 14px;
      border-radius: 8px; background: #10141d; color: #e6e9f0; border: 1px solid #2c3446; font: 13px system-ui, sans-serif;
      box-shadow: 0 12px 32px rgba(0,0,0,.5); }
    .hebnix-toast.bad { border-color: #b4414b; }
    .hebnix-toast.good { border-color: #3c9d6b; }`;
  const attachStyle = () => { if (document.documentElement && !style.isConnected) document.documentElement.append(style); };
  attachStyle();

  function toast(text, ok) {
    document.querySelectorAll(".hebnix-toast").forEach(node => node.remove());
    const node = document.createElement("div");
    node.className = "hebnix-toast " + (ok ? "good" : "bad");
    node.textContent = text;
    document.body.append(node);
    setTimeout(() => node.remove(), 6000);
  }

  function closeMenu() {
    state.menu?.remove();
    state.menu = null;
  }

  function openMenu(anchor) {
    closeMenu();
    post({ type: "list" });
    const menu = document.createElement("div");
    menu.className = "hebnix-menu";
    state.menu = menu;
    renderMenu();
    document.body.append(menu);
    const box = anchor.getBoundingClientRect();
    menu.style.left = Math.max(8, Math.min(box.left, innerWidth - 390)) + "px";
    menu.style.top = box.bottom + 6 + "px";
  }

  function renderMenu() {
    const menu = state.menu;
    if (!menu) return;
    menu.replaceChildren();
    const groups = [["decal", "Hebnix decals"], ["ball", "Hebnix ball skins"]];
    let any = false;
    for (const [kind, title] of groups) {
      const rows = state.installed.filter(item => item.kind === kind);
      if (!rows.length) continue;
      any = true;
      const head = document.createElement("h4");
      head.textContent = title;
      menu.append(head);
      for (const item of rows) {
        const row = document.createElement("button");
        row.textContent = item.label;
        row.addEventListener("click", () => {
          closeMenu();
          post({ type: "open_installed", id: item.id });
        });
        menu.append(row);
      }
    }
    if (!any) {
      const empty = document.createElement("p");
      empty.textContent = "No Hebnix decals or ball skins to open yet. Use Import to Hebnix to add one.";
      menu.append(empty);
    }
  }

  document.addEventListener("pointerdown", event => {
    if (state.menu && !state.menu.contains(event.target) && !event.target.closest?.(".hebnix-btn")) closeMenu();
  }, true);

  // Rocket Create exports through an anchor click on a blob URL. While a Save to Hebnix is
  // running, that one download goes to Hebnix instead of the Downloads folder.
  const nativeClick = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = function () {
    if (state.armed && this.href.startsWith("blob:") && /\.zip$/i.test(this.download || "")) {
      state.armed = false;
      const name = this.download.replace(/\.zip$/i, "");
      fetch(this.href).then(response => response.blob()).then(blob => new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result).split(",")[1] || "");
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(blob);
      })).then(data => post({ type: "save", name, data }))
        .catch(error => toast("Could not read the export: " + error.message, false));
      return;
    }
    return nativeClick.call(this);
  };

  // The header button only opens the export dialog, so the skin can be named first.
  function openImportDialog() {
    const exportButton = document.querySelector("header button.export-button:not([data-hebnix])");
    if (!exportButton || exportButton.disabled) return toast("Wait for the editor to finish loading.", false);
    exportButton.click();
  }

  function importToHebnix(download) {
    if (state.armed) return;
    if (download.disabled) return toast("Wait for the editor to finish loading.", false);
    state.armed = true;
    download.click();
    // the export is rendered asynchronously; give it time before giving up
    setTimeout(() => { if (state.armed) { state.armed = false; toast("The export did not finish.", false); } }, 30000);
  }

  function button(label, title, handler) {
    const node = document.createElement("button");
    node.className = "hebnix-btn";
    node.type = "button";
    node.textContent = label;
    node.title = title;
    node.addEventListener("click", event => { event.stopPropagation(); handler(node); });
    return node;
  }

  // In Hebnix the dialog's two downloads are replaced by a single Import to Hebnix.
  function mountDialog() {
    const buttons = [...document.querySelectorAll("button")];
    const download = buttons.find(node => /Download Hebnix ZIP/i.test(node.textContent));
    if (!download || download.dataset.hebnixHidden) return;
    const png = buttons.find(node => /Download .*PNG only/i.test(node.textContent));
    const add = button("Import to Hebnix", "Import into Hebnix under this name", () => importToHebnix(download));
    add.className += " " + download.className;
    add.dataset.hebnix = "import";
    for (const node of [download, png]) if (node) node.dataset.hebnixHidden = "true";
    download.before(add);
  }

  function mount() {
    keepTheme();
    mountDialog();
    const header = document.querySelector("header");
    const exportButton = header?.querySelector("button.export-button:not([data-hebnix])");
    if (!header || !exportButton || header.querySelector("[data-hebnix]")) return;
    const save = button("Import to Hebnix", "Name this skin and import it into Hebnix", openImportDialog);
    save.className += " " + exportButton.className;
    save.dataset.hebnix = "save";
    exportButton.before(save);
    const nav = header.querySelector("nav");
    if (nav) {
      const sample = nav.querySelector("button");
      const installed = button("Open from Hebnix", "Open a decal or ball skin already imported into Hebnix", openMenu);
      const system = button("From system", "Open a decal or ball skin ZIP from this computer", () => post({ type: "open_system" }));
      for (const node of [installed, system]) {
        node.className += " " + (sample?.className || "");
        node.dataset.hebnix = "open";
        nav.append(node);
      }
    }
  }

  const start = () => {
    if (!document.documentElement) return false;
    attachStyle();
    new MutationObserver(mount).observe(document.documentElement, { childList: true, subtree: true });
    new MutationObserver(keepTheme).observe(document.documentElement, { attributes: true, attributeFilter: ["data-hebnix", "style"] });
    return true;
  };
  if (!start()) {
    const wait = setInterval(() => { if (start()) clearInterval(wait); }, 10);
  }
  setInterval(mount, 1000);
  document.addEventListener("DOMContentLoaded", () => { mount(); post({ type: "ready" }); });

  // Hebnix's built-in Dark theme, which the app sends as null.
  const dark = { mode: "dark", background: "#10141d", surface: "#171d2a", input: "#1f2739", text: "#e9eef9",
    muted: "#a5b1c9", border: "#2b3549", accent: "#0d6efd", warn: "#ffda6a", error: "#ea868f" };

  // Rocket Create hardcodes its colours, so they are overridden rule by rule. The html[data-hebnix]
  // prefix outranks the site's own selectors.
  const themeStyle = document.createElement("style");
  const H = "html[data-hebnix]";
  const rule = (selectors, body) => selectors.split(",").map(selector => `${H} ${selector.trim()}`).join(",") + `{${body}}`;
  themeStyle.textContent = [
    `${H}{color-scheme:var(--h-mode);background:var(--h-bg);color:var(--h-text)}`,
    rule("body, .studio-app, .canvas-area", "background:var(--h-bg);color:var(--h-text)"),
    rule(".topbar, .documentbar, .optionsbar, .tools, .parts, .sidebar, .right-sidebar, .sidebar-tabs, .layer-blend, .layer-actions, .swatches",
      "background:var(--h-surface);border-color:var(--h-border)"),
    rule(".document, .layout-switch, .layout-switch .selected, .pane-tag, .view-presets, .uv-transform-hint, .secondary, .car-choices button, .export-summary, .reference-buttons button, .layer-thumbnail.text, .shortcut-list kbd",
      "background:var(--h-input);border-color:var(--h-border);color:var(--h-text)"),
    rule(".modal, .layer-context-menu", "background:var(--h-surface);border-color:var(--h-border);color:var(--h-text)"),
    rule(".viewport-pane", "background:radial-gradient(ellipse at 50% 45%, color-mix(in srgb, var(--h-bg), var(--h-text) 18%) 0%, var(--h-surface) 48%, var(--h-bg) 100%)"),
    rule(".uv-pane", "border-color:var(--h-border);background-color:var(--h-bg);--h-check:var(--h-surface);background-image:linear-gradient(45deg,var(--h-check) 25%,transparent 25%),linear-gradient(-45deg,var(--h-check) 25%,transparent 25%),linear-gradient(45deg,transparent 75%,var(--h-check) 75%),linear-gradient(-45deg,transparent 75%,var(--h-check) 75%)"),
    rule(".section-title, .left-bottom, .toolbar-rule, .optionsbar i, .saved-projects button, .saved-project-row, .layer-context-menu button:last-child, .layer-thumbnail, .font-import",
      "border-color:var(--h-border)"),
    rule("input, select, textarea, .field input, .field select, .field textarea", "background-color:var(--h-input);color:var(--h-text);border-color:var(--h-border)"),
    rule(".document input", "background:transparent"),
    rule(".muted, .eyebrow, .section-title, .section-title button, .car-label small, .parts > p, .check-row, .save-indicator, .field, .color-field, .range-field, .layer-info small, .document > span, .part-number, .part-toggle, .panel-list button, .tools .icon-button, .layer-row .icon-button, .layer-actions, .base-layer, .base-layer small, .optionsbar label, .tool-name, .sidebar-tabs button, .export-summary span, .saved-projects small, .car-choices small, .car-choices button > span:not(.car-choice-top), .pane-heading, .uv-caption, .uv-caption span, .viewport-hint, .image-edit-heading, .modal-close, .text-button, .layer-context-menu kbd",
      "color:var(--h-muted);text-shadow:none"),
    rule(".car-choice-top, .export-summary > svg, .orange, .document > svg, .brand b, .font-import", "color:var(--h-accent)"),
    rule(".warning", "color:var(--h-warn)"),
    rule(".layer-context-menu button:last-child", "color:var(--h-error)"),
    rule("button:hover", "background:color-mix(in srgb, var(--h-accent) 22%, var(--h-surface));color:var(--h-text)"),
    rule(".export-button, .primary, .brand-icon, .tools .active, .view-presets button:first-child, .statusbar",
      "background:var(--h-accent);border-color:var(--h-accent);color:var(--h-on-accent)"),
    rule(".statusbar button, .statusbar b", "color:var(--h-on-accent)"),
    rule(".status-dot", "background:var(--h-on-accent)"),
    rule(".export-button:hover, .primary:hover, .tools .active:hover", "background:color-mix(in srgb, var(--h-accent), var(--h-text) 15%);color:var(--h-on-accent)"),
    rule(".tools .active", "box-shadow:none"),
    rule(".panel-list .selected, .layer-row.selected, .car-choices button.chosen",
      "background:color-mix(in srgb, var(--h-accent) 30%, var(--h-surface));border-color:var(--h-accent);color:var(--h-text)"),
    rule(".panel-list .selected .part-number", "color:var(--h-accent);background:var(--h-accent)"),
    rule(".selection-dot", "background:var(--h-accent)"),
    rule(".sidebar-tabs .selected", "background:var(--h-surface);color:var(--h-text);border-bottom-color:var(--h-accent)"),
    rule("input[type=checkbox], input[type=range], .numeric-control input[type=range]", "accent-color:var(--h-accent)"),
    rule("button:focus-visible, input:focus-visible, select:focus-visible, textarea:focus-visible, .swatches .chosen", "outline-color:var(--h-accent)"),
    `${H} ::-webkit-scrollbar-thumb{background:var(--h-border)}`,
    `${H} :is(.hebnix-menu,.hebnix-toast){background:var(--h-surface);color:var(--h-text);border-color:var(--h-border)}`,
    `${H} .hebnix-toast.bad{border-color:var(--h-error)}`,
    `${H} .hebnix-toast.good{border-color:var(--h-accent)}`,
    `${H} .hebnix-menu button:hover{background:var(--h-input)}`,
  ].join("\n");

  // Black or white, whichever reads better on the accent colour.
  function onColour(colour) {
    const context = document.createElement("canvas").getContext("2d");
    context.fillStyle = colour;
    context.fillRect(0, 0, 1, 1);
    const [r, g, b] = context.getImageData(0, 0, 1, 1).data;
    return r * 299 + g * 587 + b * 114 > 150000 ? "#000" : "#fff";
  }

  function setTheme(theme) {
    state.theme = theme;
    applyTheme();
  }

  // The site is still starting up when the theme first arrives, and hydrating can strip what was
  // added to <html> and <head>, so put it back whenever it goes missing.
  function keepTheme() {
    if (state.theme === undefined) return;
    const root = document.documentElement;
    if (!themeStyle.isConnected || !root.dataset.hebnix || !root.style.getPropertyValue("--h-accent")) applyTheme();
  }

  function applyTheme() {
    const values = state.theme || dark;
    const root = document.documentElement;
    if (!themeStyle.isConnected) document.head.append(themeStyle);
    root.dataset.hebnix = "theme";
    const set = (name, value) => root.style.setProperty(name, value);
    set("--h-mode", values.mode === "light" ? "light" : "dark");
    for (const key of ["surface", "input", "text", "muted", "border", "accent", "warn", "error"]) set("--h-" + key, values[key]);
    set("--h-bg", values.background);
    set("--h-on-accent", onColour(values.accent));
    // theme font files live on Hebnix's own protocol, so only installed families apply here
    const family = !values.fontFile && values.font ? JSON.stringify(values.font) + ", " : "";
    root.style.fontFamily = family + '"Segoe UI", Arial, sans-serif';
  }

  window.__hebnix = {
    setTheme,
    setInstalled(items) { state.installed = items; renderMenu(); },
    toast,
    openZip(name, base64) {
      const input = document.querySelector('input[type="file"][accept=".zip"]');
      if (!input) return toast("The editor is not ready to open files yet.", false);
      const bytes = Uint8Array.from(atob(base64), character => character.charCodeAt(0));
      const transfer = new DataTransfer();
      transfer.items.add(new File([bytes], name.replace(/\.zip$/i, "") + ".zip", { type: "application/zip" }));
      input.files = transfer.files;
      input.dispatchEvent(new Event("change", { bubbles: true }));
    },
  };
})();
