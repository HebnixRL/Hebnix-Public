// Injected into the Rocket Create view by Hebnix, and only there. The site itself has no
// knowledge of Hebnix: this adds the Hebnix-only buttons and bridges to the app.
(() => {
  if (location.origin !== "https://create.hebnix.com" || window.__hebnix) return;
  const post = message => window.ipc.postMessage(JSON.stringify(message));
  const state = { installed: [], armed: false, menu: null };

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
    return true;
  };
  if (!start()) {
    const wait = setInterval(() => { if (start()) clearInterval(wait); }, 10);
  }
  setInterval(mount, 1000);
  document.addEventListener("DOMContentLoaded", () => { mount(); post({ type: "ready" }); });

  window.__hebnix = {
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
