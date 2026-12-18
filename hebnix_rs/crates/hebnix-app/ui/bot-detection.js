const field = (id) => document.getElementById(id);
const send = (action) => window.ipc.postMessage(JSON.stringify({ type: "bot_detection", action }));
let state = { results: [], picker: null };
let resultsSignature = "";
let pickerSignature = "";

function el(tag, classes, text) {
  const element = document.createElement(tag);
  if (classes) element.className = classes;
  if (text !== undefined) element.textContent = text;
  return element;
}

function when(seconds) {
  return seconds ? new Date(seconds * 1000).toLocaleString() : "";
}

function size(bytes) {
  return (bytes / 1048576).toFixed(1) + " MB";
}

field("enabled").addEventListener("change", (event) => send({ type: "enable", value: event.target.checked }));
field("hotkey").addEventListener("click", () => send({ type: "capture_hotkey" }));
field("clear_hotkey").addEventListener("click", () => send({ type: "clear_hotkey" }));
field("upload").addEventListener("click", () => send({ type: "open_picker" }));
field("modal-close").addEventListener("click", () => send({ type: "close_picker" }));
field("modal").addEventListener("click", (event) => { if (event.target === field("modal")) send({ type: "close_picker" }); });
document.addEventListener("keydown", (event) => { if (event.key !== "Escape") return; if (!field("confirm").hidden) closeConfirm(); else if (!field("modal").hidden) send({ type: "close_picker" }); });
field("search").addEventListener("input", () => renderResults(true));
field("pick-search").addEventListener("input", () => renderPicker(true));

function badge(player) {
  if (player.platform && player.platform.toLowerCase().trim() === "bot") return el("span", "badge text-bg-danger", "Bot");
  if (player.confidence > 70) return el("span", "badge text-bg-danger", "Bot");
  if (player.confidence > 40) return el("span", "badge text-bg-danger", "Likely bot");
  if (player.confidence > 0) return el("span", "badge text-bg-warning", "Suspicious");
  return el("span", "badge text-bg-success", "Clear");
}

function playerRow(player) {
  const row = el("div", "bot-player" + (player.is_bot ? " is-bot" : player.confidence > 0 ? " is-sus" : ""));
  const left = el("div", "min-w-0");
  const title = el("div", "d-flex flex-wrap align-items-center gap-2");
  title.append(el("strong", "text-break", player.name));
  if (player.team) title.append(el("span", "small text-body-secondary", player.team));
  left.append(title);
  left.append(el("div", "small text-body-secondary", player.reason || player.verdict));
  left.append(el("div", "small text-body-secondary", [player.input_type, player.platform, player.platform_id].filter((part) => part && part !== "?").join(" · ")));
  const meter = el("div", "bot-meter");
  const fill = el("i", player.confidence > 40 ? "bad" : player.confidence > 0 ? "warn" : "");
  fill.style.width = Math.max(0, Math.min(100, player.confidence)) + "%";
  meter.append(fill);
  left.append(meter);
  const right = el("div", "text-end");
  right.append(badge(player), el("div", "small text-body-secondary mt-1", Math.round(player.confidence * 10) / 10 + "%"));
  row.append(left, right);
  return row;
}

const openIds = new Set();

function binIcon() {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("width", "16");
  svg.setAttribute("height", "16");
  svg.setAttribute("fill", "currentColor");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", "M6.5 1h3a.5.5 0 0 1 .5.5V2h3.5a.5.5 0 0 1 0 1H13v10.5a1.5 1.5 0 0 1-1.5 1.5h-7A1.5 1.5 0 0 1 3 13.5V3h-.5a.5.5 0 0 1 0-1H6v-.5a.5.5 0 0 1 .5-.5zM7 2v0h2V2H7zM4 3v10.5a.5.5 0 0 0 .5.5h7a.5.5 0 0 0 .5-.5V3H4zm2.5 2a.5.5 0 0 1 .5.5v6a.5.5 0 0 1-1 0v-6a.5.5 0 0 1 .5-.5zm3 0a.5.5 0 0 1 .5.5v6a.5.5 0 0 1-1 0v-6a.5.5 0 0 1 .5-.5z");
  svg.append(path);
  return svg;
}

function resultBadge(result) {
  if (result.state === "analyzing") return el("span", "badge text-bg-secondary", "Checking...");
  if (result.state === "failed") return el("span", "badge text-bg-warning", "Failed");
  const bots = result.players.filter((player) => player.is_bot).length;
  if (bots) return el("span", "badge text-bg-danger", "Bot detected");
  if (result.players.some((player) => player.confidence > 0)) return el("span", "badge text-bg-warning", "Suspicious");
  return el("span", "badge text-bg-success", "No bots");
}

function resultCard(result) {
  const open = openIds.has(result.id);
  const card = el("div", "bot-result");
  const head = el("div", "bot-result-head");
  const toggle = el("button", "bot-toggle");
  toggle.type = "button";
  toggle.setAttribute("aria-expanded", open ? "true" : "false");
  toggle.append(
    el("span", "bot-chevron" + (open ? " open" : ""), "\u25B8"),
    resultBadge(result),
    el("strong", "text-break", result.name),
    el("span", "small text-body-secondary ms-auto text-nowrap", (result.source === "tag" ? "Tagged · " : "") + when(result.at)),
  );
  toggle.addEventListener("click", () => {
    if (openIds.has(result.id)) openIds.delete(result.id); else openIds.add(result.id);
    renderResults(true);
  });
  head.append(toggle);
  if (result.state === "failed") {
    const retry = el("button", "btn btn-sm btn-outline-warning", "Retry");
    retry.type = "button";
    retry.addEventListener("click", () => send({ type: "retry", id: result.id }));
    head.append(retry);
  }
  if (result.state !== "analyzing") {
    const remove = el("button", "btn btn-sm btn-outline-danger bot-bin");
    remove.type = "button";
    remove.title = "Delete result";
    remove.setAttribute("aria-label", "Delete result");
    remove.append(binIcon());
    remove.addEventListener("click", () => askRemove(result));
    head.append(remove);
  }
  card.append(head);
  if (open) {
    const body = el("div", "bot-result-body");
    if (result.state === "failed") body.append(el("div", "text-warning small", result.error));
    result.players.forEach((player) => body.append(playerRow(player)));
    if (result.extra && result.extra.length) body.append(el("div", "small text-body-secondary mt-2", result.extra.join(" · ")));
    if (result.state === "analyzing") body.append(el("div", "small text-body-secondary", "Waiting for results..."));
    card.append(body);
  }
  return card;
}

let pendingRemove = null;
function askRemove(result) {
  pendingRemove = result.id;
  field("confirm-name").textContent = result.name;
  field("confirm").hidden = false;
}
function closeConfirm() {
  pendingRemove = null;
  field("confirm").hidden = true;
}
field("confirm-cancel").addEventListener("click", closeConfirm);
field("confirm").addEventListener("click", (event) => { if (event.target === field("confirm")) closeConfirm(); });
field("confirm-delete").addEventListener("click", () => {
  if (pendingRemove) send({ type: "remove", id: pendingRemove });
  closeConfirm();
});
function matches(result, query) {
  if (!query) return true;
  return result.name.toLowerCase().includes(query)
    || result.players.some((player) => player.name.toLowerCase().includes(query) || String(player.platform_id).toLowerCase().includes(query));
}

function renderResults(force) {
  const query = field("search").value.trim().toLowerCase();
  const signature = JSON.stringify(state.results) + "|" + query;
  if (!force && signature === resultsSignature) return;
  resultsSignature = signature;
  const shown = state.results.filter((result) => matches(result, query));
  field("empty").hidden = shown.length > 0;
  field("empty").textContent = state.results.length ? "No results match your search." : "No replays have been checked yet.";
  const scroll = field("results").scrollTop;
  field("results").replaceChildren(...shown.map(resultCard));
  field("results").scrollTop = scroll;
}

function renderPicker(force) {
  const files = state.picker;
  field("modal").hidden = !files;
  if (!files) { pickerSignature = ""; field("pick-search").value = ""; return; }
  const query = field("pick-search").value.trim().toLowerCase();
  const signature = JSON.stringify(files) + "|" + query;
  if (!force && signature === pickerSignature) return;
  pickerSignature = signature;
  const shown = files.filter((file) => file.name.toLowerCase().includes(query));
  if (!shown.length) {
    field("pick-list").replaceChildren(el("p", "text-body-secondary p-2 mb-0", files.length ? "No replays match your search." : "No replays were found in your replay folders."));
    return;
  }
  field("pick-list").replaceChildren(...shown.map((file) => {
    const button = el("button", "bot-pick");
    button.type = "button";
    button.append(el("span", "text-break", file.name), el("span", "small text-body-secondary text-nowrap", when(file.modified) + " · " + size(file.size)));
    button.addEventListener("click", () => send({ type: "analyze", path: file.path }));
    return button;
  }));
}

window.showBotDetection = (next) => {
  state = next;
  field("enabled").checked = next.enabled;
  field("enabled").disabled = !next.can_enable && !next.enabled;
  field("needs-replays").hidden = next.can_enable;
  field("hotkey").textContent = next.capturing ? "Press a key..." : (next.hotkey || "None");
  field("hotkey").disabled = !next.enabled || next.capturing;
  field("clear_hotkey").disabled = !next.enabled || !next.hotkey;
  renderResults(false);
  renderPicker(false);
};

window.ipc.postMessage(JSON.stringify({ type: "bot_detection_ready" }));
