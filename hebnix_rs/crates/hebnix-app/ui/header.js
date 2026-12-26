const field = (id) => document.getElementById(id);
const send = (action) => window.ipc.postMessage(JSON.stringify({ type: "header", action }));
// Where the open panel is drawn: the Network tab moves it into the part that scrolls.
let body = field("panel-body");
let networkScroll = null;
let networkPlace = 0;
let state = null;
let signature = "";
let notificationFilter = "";
let networkTab = "friends";
let codeDraft = "";
let usernameDraft = "";
let addBy = "username";
let requestsSent = 0;
let confirmation = null;
const openDetails = new Set();


const element = (tag, classes, label = "") => {
  const node = document.createElement(tag);
  node.className = classes;
  node.textContent = label;
  return node;
};
function button(label, run, disabled = false, classes = "btn btn-sm btn-outline-secondary") {
  const node = element("button", classes, label);
  node.type = "button";
  node.disabled = disabled;
  node.addEventListener("click", run);
  return node;
}
function panel(value) {
  const next = state?.panel === value ? null : value;
  const apply = () => send({ type: "panel", panel: next, action_inset: next === "actions" ? actionInset() : 0,
    action_width: next === "actions" ? actionWidth() : 180 });
  if (state?.panel) animatePanelClose(apply);
  else apply();
}
function animatePanelClose(complete) {
  const popup = field("panel");
  if (popup.classList.contains("is-closing")) return;
  popup.classList.add("is-closing");
  const animation = popup.getAnimations().find(animation => animation.animationName === "popup-close");
  if (animation) animation.finished.then(complete, complete);
  else complete();
}
function actionInset() {
  return Math.max(0, Math.round(document.documentElement.clientWidth - field("actions").getBoundingClientRect().right));
}
const actionMeasure = document.createElement("canvas").getContext("2d");
function actionWidth() {
  if (!actionMeasure || !state?.actions.length) return 180;
  const font = getComputedStyle(field("primary"));
  actionMeasure.font = font.fontWeight + " " + font.fontSize + " " + font.fontFamily;
  const label = Math.max(0, ...state.actions.slice(1).map(item => actionMeasure.measureText(item.label).width));
  return Math.min(720, Math.max(100, Math.ceil(label + 42)));
}
function syncActionAnchor() {
  if (state?.panel !== "actions") return;
  const inset = actionInset();
  const width = actionWidth();
  if (inset !== state.action_inset || width !== state.action_width) send({ type: "action_anchor", inset, width });
}
window.addEventListener("resize", syncActionAnchor);
function network(action) {
  send({ type: "network", action });
}
field("primary").addEventListener("click", () => {
  if (state?.actions.length) send({ type: "run", action: state.actions[0].action });
});
field("more").addEventListener("click", () => panel("actions"));
field("settings").addEventListener("click", () => panel("settings"));
field("network").addEventListener("click", () => panel("network"));
field("notifications").addEventListener("click", () => panel("notifications"));
field("close").addEventListener("click", () => panel(null));
document.querySelector(".workspace-header").addEventListener("pointerdown", (event) => {
  if (state?.panel && !event.target.closest("button")) panel(null);
});
document.addEventListener("keydown", event => {
  // Escape in the delete dialog only closes the dialog.
  if (event.key === "Escape" && state?.panel && !deleteDialog.open) panel(null);
});

function notifications() {
  const data = state.notifications;
  const toolbar = element("div", "d-flex gap-2 mb-2");
  const filter = element("select", "form-select form-select-sm");
  filter.setAttribute("aria-label", "Filter notifications");
  filter.append(new Option(data.all, ""), ...data.plugins.map(plugin => new Option(plugin.name + " (" + plugin.count + ")", plugin.slug)));
  if (!data.plugins.some(plugin => plugin.slug === notificationFilter)) notificationFilter = "";
  filter.value = notificationFilter;
  filter.addEventListener("change", () => { notificationFilter = filter.value; renderPanel(); });
  toolbar.append(filter, button(data.clear, () => send({ type: "clear_notifications" }), !data.entries.length));
  body.append(toolbar);
  const entries = data.entries.filter(entry => !notificationFilter || notificationFilter === entry.plugin);
  if (!entries.length) body.append(element("p", "text-body-secondary mb-0", data.empty));
  entries.forEach(entry => {
    const details = element("details", "border-top py-2");
    const key = "toast:" + entry.id;
    details.open = openDetails.has(key);
    details.addEventListener("toggle", () => updateOpen(key, details.open));
    details.append(element("summary", "fw-medium text-break", entry.name + ": " + entry.preview),
      element("div", "small text-body-secondary mt-2", entry.time),
      element("div", "notification-text mt-1 text-break", entry.text));
    body.append(details);
  });
}

function updateOpen(key, open) {
  if (open) openDetails.add(key); else openDetails.delete(key);
}

let friendQuery = "";
let searchFocus = false;
// The account whose options are open for each friend, "" when closed, and the ones whose ranks were asked for.
const openAccounts = new Map();
const openRanks = new Set();
// Kept between redraws, so pictures don't blink and cards only slide open once.
const avatarImages = new Map();
let shownDetails = new Set();
let drawnDetails = new Set();
const PLATFORMS = { steam: "Steam", epic: "Epic", psn: "PlayStation", ps4: "PlayStation", xbox: "Xbox", xboxone: "Xbox", switch: "Switch" };
const platformName = platform => PLATFORMS[platform.toLowerCase()] || platform;
// Lucide icons, as the header's own.
const ICONS = {
  invite: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2 M5 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0 M19 8v6 M22 11h-6",
  join: "M15 3h4a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-4 M10 17l5-5-5-5 M15 12H3",
  add_friend: "M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78L12 21.23l8.84-8.84a5.5 5.5 0 0 0 0-7.78z",
  ranks: "M18 20V10 M12 20V4 M6 20v-6",
  remove: "M3 6h18 M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6 M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2",
};
function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  svg.setAttribute("class", "ui-lucide"); svg.setAttribute("viewBox", "0 0 24 24"); svg.setAttribute("aria-hidden", "true");
  path.setAttribute("d", ICONS[name]);
  svg.append(path);
  return svg;
}

function avatar(player, large = false) {
  const wrap = element("span", "net-avatar" + (large ? " large" : ""));
  if (player.avatar) {
    let image = avatarImages.get(player.id);
    if (image?.dataset.source !== player.avatar || image.isConnected) {
      image = element("img", "");
      image.dataset.source = player.avatar;
      image.src = player.avatar; image.alt = ""; image.draggable = false; image.decoding = "sync";
      avatarImages.set(player.id, image);
    }
    wrap.append(image);
  } else {
    let hue = 0;
    for (const char of player.name) hue = (hue * 31 + char.codePointAt(0)) % 360;
    wrap.style.setProperty("--net-tint", "hsl(" + hue + " 38% 32%)");
    wrap.textContent = (Array.from(player.name.trim())[0] || "?").toUpperCase();
  }
  if (player.status === "accepted") wrap.append(element("i", "net-dot" + (player.online ? " on" : "")));
  return wrap;
}

function networkSubtitle(player) {
  if (player.status === "accepted") return player.presence;
  if (player.status === "blocked") return "Blocked";
  return player.direction === "incoming" ? "Wants to be friends" : "Request sent";
}

function networkActions(player) {
  const data = state.network;
  const controls = element("div", "net-actions");
  const operations = player.status === "blocked" ? [["unblock", "Unblock"]]
    : player.direction === "incoming" ? [["accept", "Accept"], ["deny", "Deny"], ["block", "Block"]]
    : [["cancel", "Cancel request"], ["block", "Block"]];
  operations.forEach(([operation, name]) => {
    const needsConfirm = operation === "block";
    const pending = confirmation?.id === player.id && confirmation?.operation === operation;
    const primary = operation === "accept";
    const danger = needsConfirm;
    const node = button(pending ? "Confirm " + name.toLowerCase() : name, () => {
      if (needsConfirm && !pending) { confirmation = { id: player.id, operation }; renderPanel(); }
      else { confirmation = null; network({ type: "friend", id: player.id, operation }); }
    }, !data.enabled, "btn btn-sm " + (primary ? "btn-primary" : pending ? "btn-danger" : danger ? "btn-outline-danger" : "btn-outline-secondary"));
    controls.append(node);
    if (pending) controls.append(button("Don’t block", () => { confirmation = null; renderPanel(); }));
  });
  return controls;
}

function openAccount(player) {
  // An only account needs no picking.
  const key = openAccounts.get(player.id) ?? (player.links.length === 1 ? player.links[0].key : "");
  return player.links.find(link => link.key === key);
}

function menuItem(name, label, run, disabled = false, classes = "") {
  const node = button(label, run, disabled, "net-option " + classes);
  node.prepend(icon(name));
  return node;
}

function rankList(link) {
  if (link.error) return element("p", "small text-warning mb-0", link.error);
  if (!link.loaded) return element("div", "net-skeleton");
  if (!link.ranks.length) return element("p", "net-muted", "No ranked playlists");
  const grid = element("div", "net-ranks");
  link.ranks.forEach(rank => {
    const tile = element("div", "net-rank");
    tile.append(element("span", "net-rank-mode", rank.mode), element("span", "net-rank-value", rank.rank));
    tile.title = rank.mode + " · " + rank.rank;
    grid.append(tile);
  });
  return grid;
}

function accountOptions(player, link) {
  const data = state.network;
  const box = element("div", "net-options");
  const name = link.name || player.name;
  [["invite", "Invite to party", "Invite " + name + " to your Rocket League party"],
    ["join", "Request to join party", "Ask to join " + name + "'s Rocket League party"],
    ["add_friend", "Add as friend in Rocket League", "Send " + name + " a Rocket League friend request"]].forEach(([action, label, hint]) => {
    const item = menuItem(action, label, () => network({ type: "game", id: player.id, key: link.key, action }), !data.enabled || !!data.game_blocked);
    item.title = hint; item.dataset.focus = action + ":" + player.id + link.key;
    box.append(item);
  });
  if (data.game_blocked) box.append(element("p", "net-option-note", data.game_blocked));
  const shown = openRanks.has(link.key);
  const ranks = menuItem("ranks", shown ? "Hide ranks" : "View ranks", () => {
    if (shown) openRanks.delete(link.key); else openRanks.add(link.key);
    renderPanel();
  });
  ranks.setAttribute("aria-expanded", String(shown)); ranks.dataset.focus = "ranks:" + player.id + link.key;
  box.append(ranks);
  if (shown) box.append(rankList(link));
  return box;
}

function accountMenu(player) {
  const box = element("div", "net-accounts");
  if (!player.links.length) box.append(element("p", "net-muted", "No game accounts linked yet."));
  const opened = openAccount(player);
  player.links.forEach(link => {
    const open = link === opened;
    const item = element("div", "net-account" + (open ? " open" : "") + (link.online ? " on" : ""));
    const platform = platformName(link.platform);
    const head = button("", () => { openAccounts.set(player.id, open ? "" : link.key); renderPanel(); }, false, "net-account-head");
    head.setAttribute("aria-expanded", String(open)); head.dataset.focus = "account:" + player.id + link.key;
    const who = element("span", "net-who");
    who.append(element("span", "net-name", link.name || platform));
    if (link.name) who.append(element("span", "net-sub", platform));
    head.append(who);
    if (link.online) head.append(element("span", "net-pill on", "Online now"));
    else if (link.last) head.append(element("span", "net-pill", "Last online"));
    head.append(element("span", "net-chev", "›"));
    item.append(head);
    if (open) item.append(accountOptions(player, link));
    box.append(item);
  });
  return box;
}

const deleteDialog = element("dialog", "net-dialog");
deleteDialog.setAttribute("aria-labelledby", "net-dialog-title");
// Outside the panel's content, so a redraw doesn't take it away.
document.body.append(deleteDialog);
deleteDialog.addEventListener("click", event => { if (event.target === deleteDialog) deleteDialog.close(); });
function askDelete(player) {
  const title = element("h2", "h6 mb-2 text-break", "Delete " + player.name + "?");
  title.id = "net-dialog-title";
  const choose = operation => () => { deleteDialog.close(); network({ type: "friend", id: player.id, operation }); };
  const cancel = button("Cancel", () => deleteDialog.close());
  cancel.autofocus = true;
  const remove = button("Delete", choose("remove"), !state.network.enabled, "btn btn-sm btn-outline-danger");
  const block = button("Delete & Block", choose("remove_block"), !state.network.enabled, "btn btn-sm btn-danger");
  remove.dataset.act = block.dataset.act = "";
  const controls = element("div", "net-dialog-actions");
  controls.append(cancel, remove, block);
  const content = element("div", "net-dialog-body");
  content.append(title, element("p", "net-muted mb-3", "You will no longer see each other in Hebnix Network. Blocking also stops them from sending you requests."), controls);
  deleteDialog.replaceChildren(content);
  deleteDialog.dataset.player = player.id;
  deleteDialog.showModal();
}
function syncDeleteDialog() {
  if (!deleteDialog.open) return;
  const player = state.panel === "network" && state.network?.players.find(item => item.id === deleteDialog.dataset.player);
  if (!player || player.status !== "accepted") { deleteDialog.close(); return; }
  deleteDialog.querySelectorAll("[data-act]").forEach(node => { node.disabled = !state.network.enabled; });
}

function networkPlayer(player, always = false) {
  const key = "friend:" + player.id;
  const open = always || openDetails.has(key);
  const card = element("div", "net-card" + (open ? " open" : ""));
  const head = element(always ? "div" : "button", "net-head");
  if (!always) {
    head.type = "button";
    head.setAttribute("aria-expanded", String(open));
    head.dataset.focus = key;
    head.addEventListener("click", () => { updateOpen(key, !open); renderPanel(); });
  }
  const who = element("span", "net-who");
  who.append(element("span", "net-name", player.name), element("span", "net-sub" + (player.online ? " on" : ""), networkSubtitle(player)));
  head.append(avatar(player), who);
  if (!always) head.append(element("span", "net-chev", "›"));
  card.append(head);
  if (always) card.append(networkActions(player));
  else if (open) {
    const detail = element("div", "net-detail" + (shownDetails.has(key) ? "" : " net-opening"));
    drawnDetails.add(key);
    const remove = menuItem("remove", "Delete friend…", () => askDelete(player), !state.network.enabled, "danger");
    remove.dataset.focus = "remove:" + player.id;
    detail.append(accountMenu(player), remove);
    card.append(detail);
  }
  return card;
}

// Only ranks the user asked to see, one at a time.
function requestRanks() {
  if (!state.network.enabled) return;
  for (const player of state.network.players) {
    if (player.status !== "accepted" || !openDetails.has("friend:" + player.id)) continue;
    const link = openAccount(player);
    if (link && openRanks.has(link.key) && !link.loaded) { network({ type: "ranks", id: player.id, key: link.key }); return; }
  }
}

function nameToggle(data, friends) {
  const row = element("div", "net-names");
  const seg = element("div", "net-segment");
  [[false, "Account", "The account they are online with, or were last online with"], [true, "Discord", "Their Discord display name"]].forEach(([discord, label, hint]) => {
    const choice = button(label, () => network({ type: "name_mode", discord }), false, "net-seg");
    choice.title = hint; choice.dataset.focus = "names:" + label;
    choice.classList.toggle("active", data.discord_names === discord);
    choice.setAttribute("aria-pressed", String(data.discord_names === discord));
    seg.append(choice);
  });
  row.append(element("span", "", "Show names from"), seg);
  body.append(row);
  if (data.discord_names && friends.some(player => player.discord_name == null)) {
    body.append(element("p", "net-muted", "Some friends show their account name until they next sign in with Discord."));
  }
}

function netGroup(title, count) {
  return element("h6", "net-group", title + " · " + count);
}

function netEmpty(title, text) {
  const box = element("div", "net-empty");
  box.append(element("strong", "", title), element("span", "", text));
  return box;
}

function friendsTab(data) {
  const friends = data.players.filter(player => player.status === "accepted")
    .sort((a, b) => a.name.localeCompare(b.name));
  if (!friends.length) {
    body.append(data.busy ? netEmpty("Loading Network…", "Fetching your friends.") : netEmpty("No friends yet", "Share your friend code or add someone from the Add tab."));
    return;
  }
  let shown = friends;
  if (friends.length > 6) {
    const search = element("input", "form-control form-control-sm net-search");
    search.type = "search"; search.placeholder = "Search friends or linked accounts"; search.value = friendQuery;
    search.setAttribute("aria-label", "Search friends");
    search.addEventListener("input", () => { friendQuery = search.value; searchFocus = true; renderPanel(); });
    search.addEventListener("blur", () => { searchFocus = false; });
    body.append(search);
    if (searchFocus) queueMicrotask(() => { search.focus(); search.setSelectionRange(search.value.length, search.value.length); });
    const query = friendQuery.trim().toLowerCase();
    if (query) shown = friends.filter(player => [player.name, player.account_name, player.discord_name, ...player.links.map(link => link.name)]
      .some(name => (name || "").toLowerCase().includes(query)));
  }
  nameToggle(data, friends);
  if (!shown.length) { body.append(netEmpty("No matches", "Nobody matches that search.")); return; }
  const online = shown.filter(player => player.online);
  const offline = shown.filter(player => !player.online);
  [["Online", online], ["Offline", offline]].forEach(([title, list]) => {
    if (!list.length) return;
    body.append(netGroup(title, list.length));
    list.forEach(player => body.append(networkPlayer(player)));
  });
  requestRanks();
}

function requestsTab(data) {
  const incoming = data.players.filter(player => player.status === "pending" && player.direction === "incoming");
  const sent = data.players.filter(player => player.status === "pending" && player.direction !== "incoming");
  const blocked = data.players.filter(player => player.status === "blocked");
  if (!incoming.length && !sent.length && !blocked.length) {
    body.append(data.busy ? netEmpty("Loading Network…", "Checking for requests.") : netEmpty("All caught up", "No requests, sent invites or blocked players."));
    return;
  }
  [["Incoming", incoming], ["Sent", sent], ["Blocked", blocked]].forEach(([title, list]) => {
    if (!list.length) return;
    body.append(netGroup(title, list.length));
    list.forEach(player => body.append(networkPlayer(player, true)));
  });
}

function addTab(data) {
  if (requestsSent !== data.requests_sent) { requestsSent = data.requests_sent; codeDraft = ""; usernameDraft = ""; }
  body.append(element("h6", "net-group", "Add a friend"));
  const seg = element("div", "net-segment mb-2");
  [["username", "Discord username"], ["code", "Friend code"]].forEach(([value, label]) => {
    const choice = button(label, () => { addBy = value; renderPanel(); body.querySelector("input")?.focus(); }, false, "net-seg");
    choice.classList.toggle("active", addBy === value);
    choice.setAttribute("aria-pressed", String(addBy === value));
    seg.append(choice);
  });
  body.append(seg);
  const byName = addBy === "username";
  const ready = () => data.enabled && (byName ? /^@?(?!.*\.\.)[a-z0-9._]{2,32}$/i.test(usernameDraft.trim()) : codeDraft.length === 8);
  const row = element("div", "d-flex gap-2");
  const input = element("input", "form-control form-control-sm" + (byName ? "" : " net-code"));
  input.maxLength = byName ? 33 : 8; input.value = byName ? usernameDraft : codeDraft;
  input.placeholder = byName ? "username" : "FRIEND CODE";
  input.setAttribute("aria-label", byName ? "Discord username" : "Friend code"); input.autocomplete = "off"; input.spellcheck = false;
  // The draft stays until the request is accepted, so a typo can be corrected.
  const submit = button("Send", () => {
    network(byName ? { type: "add_username", username: usernameDraft.trim() } : { type: "add", code: codeDraft });
    submit.disabled = true;
  }, !ready(), "btn btn-sm btn-primary px-3");
  input.addEventListener("input", () => {
    if (byName) usernameDraft = input.value;
    else { codeDraft = input.value.replace(/[^a-z0-9]/gi, "").toUpperCase(); input.value = codeDraft; }
    submit.disabled = !ready();
  });
  input.addEventListener("keydown", event => { if (event.key === "Enter" && !submit.disabled) submit.click(); });
  row.append(input, submit);
  body.append(row);
  if (byName) {
    body.append(element("p", "net-muted mt-2", "Their @username, not their display name. They need to have signed in to Hebnix Network."));
    return;
  }
  body.append(element("h6", "net-group mt-4", "Your friend code"));
  if (data.friend_code) {
    const mine = element("div", "net-mine");
    mine.append(element("span", "net-mine-code", data.friend_code));
    const copy = button("Copy", async () => {
      try { await navigator.clipboard.writeText(data.friend_code); copy.textContent = "Copied"; }
      catch { copy.textContent = "Select & copy"; }
      setTimeout(() => { copy.textContent = "Copy"; }, 1500);
    });
    mine.append(copy);
    body.append(mine, element("p", "net-muted mt-2", "Friends enter this code to send you a request."));
  } else body.append(button(data.busy ? "Loading friend code…" : "Load friend code", () => network({ type: "load_settings" }), !data.enabled));
}

function settingsTab(data) {
  body.append(element("h6", "net-group", "Presence"));
  if (data.signed_in && data.presence) {
    const seg = element("div", "net-segment");
    [["friends", "Online for friends"], ["offline", "Appear offline"]].forEach(([value, label]) => {
      const choice = button(label, () => network({ type: "presence", value }), !data.enabled, "net-seg");
      const active = (data.presence === "offline" ? "offline" : "friends") === value;
      choice.classList.toggle("active", active);
      choice.setAttribute("aria-pressed", String(active));
      seg.append(choice);
    });
    body.append(seg);
    // Hidden for now: the live server does not take "everyone" yet.
    // const row = element("label", "net-switch", "Show me to everyone online");
    // const input = element("input", "form-check-input");
    // input.type = "checkbox"; input.checked = data.presence === "everyone"; input.setAttribute("role", "switch");
    // input.disabled = !data.enabled || data.presence === "offline";
    // input.addEventListener("change", () => network({ type: "presence", value: input.checked ? "everyone" : "friends" }));
    // row.append(input); body.append(row);
  } else if (data.signed_in) body.append(button(data.busy ? "Loading settings…" : "Load Network settings", () => network({ type: "load_settings" }), !data.enabled));
  else body.append(element("p", "net-muted", "Sign in to control who sees you online."));
  body.append(element("h6", "net-group mt-4", "Notifications"));
  [["hide_match_users", "Don’t notify about Hebnix users in game"], ["hide_presence", "Hide all presence notifications"], ["hide_titles", "Don’t share spawned titles with Hebnix users in game"]].forEach(([key, label]) => {
    const row = element("label", "net-switch", label);
    const input = element("input", "form-check-input");
    input.type = "checkbox"; input.checked = data[key]; input.setAttribute("role", "switch");
    input.addEventListener("change", () => network({ type: "notifications", hide_match_users: key === "hide_match_users" ? input.checked : data.hide_match_users, hide_presence: key === "hide_presence" ? input.checked : data.hide_presence, hide_titles: key === "hide_titles" ? input.checked : data.hide_titles }));
    row.append(input); body.append(row);
  });
  if (data.signed_in) {
    body.append(element("h6", "net-group mt-4", "Linked Rocket League accounts"));
    if (!data.links) body.append(button(data.busy ? "Loading accounts…" : "Show linked accounts", () => network({ type: "load_settings" }), !data.enabled));
    else if (!data.links.length) body.append(element("p", "net-muted", "No accounts are linked."));
    (data.links || []).forEach(link => {
      const row = element("div", "net-switch", link.name + " · " + platformName(link.platform));
      row.append(button("Unlink", () => network({ type: "unlink", platform: link.platform, platform_id: link.platformId }), !data.enabled, "btn btn-sm btn-outline-danger"));
      body.append(row);
    });
    (data.unlinked || []).forEach(key => {
      const row = element("div", "net-switch net-muted", "Unlinked: " + key);
      row.append(button("Link", () => network({ type: "relink", key }), !data.enabled, "btn btn-sm btn-outline-secondary"));
      body.append(row);
    });
    body.append(element("h6", "net-group mt-4", "Account"));
    body.append(button("Log out of Discord", () => network({ type: "sign_out" }), false, "btn btn-sm btn-outline-danger w-100"));
  }
}

function networkPanel() {
  const data = state.network;
  if (!data) return;
  if (!data.signed_in && networkTab === "add") networkTab = "friends";
  const incoming = data.players.filter(player => player.status === "pending" && player.direction === "incoming").length;
  const tabs = element("nav", "network-tabs mb-3");
  const choices = [["friends", "Friends"], ["pending", "Requests"], ["settings", "Settings"]];
  if (data.signed_in) choices.splice(2, 0, ["add", "Add"]);
  tabs.style.gridTemplateColumns = "repeat(" + choices.length + ", minmax(0, 1fr))";
  choices.forEach(([value, label]) => {
    const tab = button(label, () => {
      networkTab = value; confirmation = null; renderPanel();
      if ((value === "settings" || value === "add") && data.signed_in && !data.friend_code && data.enabled) network({ type: "load_settings" });
    }, false, "btn btn-sm network-tab");
    if (value === "pending" && incoming) tab.append(element("span", "net-badge", String(incoming)));
    tab.classList.toggle("active", value === networkTab);
    tab.setAttribute("aria-pressed", String(value === networkTab));
    tabs.append(tab);
  });
  // The tabs stay put; each redraw keeps the place in the same tab.
  const scroll = element("div", "network-scroll");
  scroll.dataset.tab = networkTab;
  const place = networkScroll?.dataset.tab === networkTab ? networkPlace : 0;
  body.append(tabs, scroll);
  body = networkScroll = scroll;
  drawNetworkTab(data);
  scroll.scrollTop = place;
}

function drawNetworkTab(data) {
  if (data.error) body.append(element("p", "net-error", data.error));
  if (networkTab === "settings") return settingsTab(data);
  if (!data.signed_in) {
    const box = netEmpty("Connect with friends", "Sign in with Discord to see who’s online, compare ranks and send invites.");
    box.append(button(data.busy ? "Waiting for Discord sign-in…" : "Sign in with Discord", () => network({ type: "sign_in" }), !data.enabled, "btn btn-primary btn-sm mt-3"));
    body.append(box);
    return;
  }
  if (networkTab === "add") return addTab(data);
  (data.warnings || []).forEach(warning => body.append(element("p", "net-error", warning)));
  if (networkTab === "pending") return requestsTab(data);
  friendsTab(data);
  if (data.online_count != null) {
    body.append(element("h6", "net-group mt-4", "Online now · " + data.online_count));
    if (!data.community.length) body.append(element("p", "net-muted", "Only players who choose to be shown to everyone are listed."));
    data.community.forEach(name => body.append(element("div", "net-switch", name)));
  }
}

function renderPanel() {
  shownDetails = drawnDetails; drawnDetails = new Set();
  // Read before the old content goes, as an element that has been removed forgets it.
  const place = networkScroll?.scrollTop || 0;
  const focused = document.activeElement?.dataset.focus;
  body = field("panel-body");
  body.replaceChildren();
  if (state.panel !== "network") networkScroll = null;
  else if (networkScroll) networkPlace = place;
  if (state.panel === "settings") {
    const data = state.inventory;
    const row = element("div", "d-flex align-items-center gap-2 mb-3");
    row.append(element("label", "form-label small mb-0 flex-shrink-0", "Account:"));
    const picker = element("select", "form-select form-select-sm flex-grow-1");
    picker.setAttribute("aria-label", "Account");
    if (!data.accounts.length) picker.append(new Option(data.loading ? "Loading saves…" : "No saves found", ""));
    data.accounts.forEach(account => picker.append(new Option(account.label, account.id, false, account.selected)));
    picker.disabled = !data.accounts.length;
    picker.addEventListener("change", () => send({type: "owned_account", account: picker.value}));
    const refresh=button("↻",()=>send({type:"refresh_save"}),data.loading,"btn btn-sm btn-outline-secondary ui-icon-button flex-shrink-0");
    refresh.title="Refresh save";refresh.setAttribute("aria-label","Refresh save");
    row.append(picker, refresh);
    const owned = element("label", "d-flex gap-2 align-items-center mb-3", "Show only owned items");
    const check = element("input", "form-check-input mt-0");
    check.type = "checkbox"; check.checked = state.ownedOnly;
    check.addEventListener("change", () => send({type: "owned_only", enabled: check.checked}));
    owned.prepend(check);
    const more=button("⚙ More Settings",()=>send({type:"more_settings"}),false,"btn btn-outline-secondary w-100");
    body.append(row,owned,more);
    if (data.error) body.append(element("p", "small text-warning", data.error));
  }
  if (state.panel === "notifications") notifications();
  if (state.panel === "network") networkPanel();
  // The keyboard stays on the same control after a redraw.
  if (focused) [...field("panel-body").querySelectorAll("[data-focus]")].find(node => node.dataset.focus === focused)?.focus({ preventScroll: true });
  if (state.panel === "actions") state.actions.slice(1).forEach(action => {
    const item = button(action.label, () => animatePanelClose(() => send({ type: "run", action: action.action })), false, "btn action-menu-item");
    item.title = action.label;
    body.append(item);
  });
}
window.showHeader = (data) => {
  const previousPanel = state?.panel;
  state = data;
  field("panel-back").hidden = !data.controller;
  field("workspace-title").textContent = data.title;
  field("workspace-title").title = data.title;
  field("workspace-title").classList.toggle("me-auto", !data.page_warning);
  field("page-warning").textContent = data.page_warning || "";
  field("page-warning").title = data.page_warning || "";
  field("page-warning").hidden = !data.page_warning;
  field("actions").hidden = !data.show_action_button || !data.actions.length;
  field("primary").textContent = data.actions[0]?.label || "";
  field("more").hidden = data.actions.length < 2;
  field("unread").textContent = data.unread || "";
  field("unread").hidden = !data.unread;
  ["settings", "network", "notifications", "more"].forEach(id => field(id).setAttribute("aria-expanded", String(data.panel === (id === "more" ? "actions" : id))));
  if (previousPanel !== data.panel) field("panel").classList.remove("is-closing");
  field("panel").hidden = !data.panel;
  field("panel").dataset.kind = data.panel || "";
  field("panel").style.setProperty("--action-inset", (data.action_inset || 0) + "px");
  field("panel").style.setProperty("--action-width", (data.action_width || 180) + "px");
  field("panel-heading").classList.toggle("d-none", data.panel === "actions");
  syncActionAnchor();
  field("panel-title").textContent = { settings: "Settings", actions: "Actions", network: "Network", notifications: data.notifications_label }[data.panel] || "";
  const next = JSON.stringify([data.panel, data.inventory, data.ownedOnly, data.notifications, data.network, data.panel === "actions" ? data.actions : null]);
  if (signature !== next) { signature = next; renderPanel(); }
  syncDeleteDialog();
};
field("panel-back").addEventListener("click", () => window.ipc.postMessage(JSON.stringify({ type: "panel_back" })));

window.ipc.postMessage(JSON.stringify({ type: "header_ready" }));
