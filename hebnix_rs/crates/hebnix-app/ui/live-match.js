const field = (id) => document.getElementById(id);
let teamsSignature = "";
let eventsSignature = "";

function node(tag, className, text = "") {
  const element = document.createElement(tag);
  element.className = className;
  element.textContent = text;
  return element;
}

function teamCard(team, columns) {
  const card = node("section", "tracker-detail live-team");
  const heading = node("header", "d-flex align-items-center justify-content-between gap-3 p-3");
  heading.style.borderInlineStartColor = team.colour;
  heading.append(node("h2", "h5 mb-0 text-break", team.name), node("strong", "tracker-number", team.score));
  const scroll = node("div", "table-responsive");
  const table = node("table", "table table-sm mb-0 live-table");
  const head = node("thead", "");
  const row = node("tr", "");
  columns.forEach((label) => {
    const th = node("th", "", label);
    th.scope = "col";
    row.append(th);
  });
  head.append(row);
  const body = node("tbody", "");
  team.players.forEach(([name, ...stats]) => {
    const line = node("tr", "");
    const player = node("th", "text-break", name);
    player.scope = "row";
    line.append(player, ...stats.map(value => node("td", "", value)));
    body.append(line);
  });
  table.append(head, body);
  scroll.append(table);
  card.append(heading, scroll);
  return card;
}

const runDashboardAction = action => window.ipc.postMessage(JSON.stringify({type: "header", action: {type: "run", action}}));
const featureAction = (key, value) => window.ipc.postMessage(JSON.stringify({type: "manage", action: {type: "appearance", key, value}}));
field("remove-on-close").onchange = event => featureAction("remove_on_close", event.target.checked);
field("features-notice-close").onclick = () => {
  field("features-notice").hidden = true;
  featureAction("dismiss_close_game_notice", true);
};
let dashboardRunning = false;
field("dashboard-start").addEventListener("click", () => runDashboardAction(dashboardRunning ? "close_rocket_league" : "start_rocket_league"));
field("dashboard-without-eac").addEventListener("change", event => window.ipc.postMessage(JSON.stringify({type:"header", action:{type:"launch_without_eac", enabled:event.target.checked}})));
field("dashboard-no-eac-fields").addEventListener("click", async event => {
  const button = event.target.closest("button[data-copy]");
  if (!button) return;
  try { await navigator.clipboard.writeText(button.dataset.copy); button.textContent = "Copied"; }
  catch { button.textContent = "Select & copy"; }
  setTimeout(() => { button.textContent = "Copy"; }, 1500);
});
window.showLiveMatch = (state) => {
  document.querySelector(".live-summary").hidden = !state.dashboard;
  document.querySelector(".live-columns").hidden = !!state.dashboard;
  field("dashboard-actions").hidden = !state.dashboard;
  field("installed-features").hidden = !state.dashboard || !!state.lite;
  field("remove-on-close").checked = state.remove_on_close;
  field("features-notice").hidden = !state.running || !!state.notice_dismissed;
  const features = field("feature-rows");
  const signature = JSON.stringify([state.features, state.running, state.features_busy, state.live_cosmetics]);
  if (features.dataset.signature !== signature) {
    features.dataset.signature = signature;
    features.replaceChildren(...(state.features || []).map(feature => {
      const row = node("div", "feature-row");
      const info = node("div", "feature-info");
      const name = node("strong", "feature-name", feature.name);
      if (feature.note) name.append(" ", node("span", "feature-revision", feature.note));
      info.append(name, node("p", "feature-description", feature.description));
      const actions = node("div", "feature-actions");
      const live = feature.key === "live_cosmetics";
      const status = live ? state.live_cosmetics.label : feature.enabled ? "Installed" : "Not installed";
      actions.append(node("span", "feature-status " + (feature.enabled ? "is-installed" : ""), status));
      const button = node("button", "btn btn-sm " + (feature.enabled ? "btn-outline-danger" : "btn-primary"), feature.enabled ? "Uninstall" : "Install");
      button.disabled = state.running || state.features_busy;
      button.onclick = () => { button.disabled = true; featureAction(feature.key, !feature.enabled); };
      actions.append(button);
      const progressSlot = node("div", "feature-progress-slot");
      if (live && state.live_cosmetics.installing) {
        const progress = node("progress", "feature-progress");
        progress.max = 100; progress.value = state.live_cosmetics.progress || 0;
        progress.setAttribute("aria-label", "Live Cosmetics installation");
        progressSlot.append(progress, node("span", "feature-progress-label", progress.value + "%"));
      }
      row.append(info, progressSlot, actions);
      if (live && state.live_cosmetics.detail?.startsWith("Error:")) row.append(node("p", "feature-error", state.live_cosmetics.detail));
      return row;
    }));
  }
  dashboardRunning = state.running;
  field("dashboard-without-eac").checked = !!state.without_eac;
  const noEacSetup = state.no_eac_setup;
  field("dashboard-no-eac-hint").hidden = !state.dashboard || !noEacSetup;
  if (noEacSetup) {
    field("dashboard-no-eac-message").textContent = noEacSetup.message;
    const noEacFields = field("dashboard-no-eac-fields");
    const setupSignature = JSON.stringify(noEacSetup.fields);
    if (noEacFields.dataset.signature !== setupSignature) {
      noEacFields.dataset.signature = setupSignature;
      noEacFields.replaceChildren(...(noEacSetup.fields || []).map(([label, value]) => {
        const row = node("div", "d-flex flex-wrap align-items-center gap-2");
        const button = node("button", "btn btn-sm btn-outline-secondary", "Copy");
        button.type = "button";
        button.dataset.copy = value;
        row.append(node("strong", "small", label), node("code", "text-break", value), button);
        return row;
      }));
    }
  }
  const launch = field("dashboard-start");
  launch.replaceChildren(document.createTextNode(state.running ? "Stop Rocket League" : "Start Rocket League"));
  const symbol = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  symbol.setAttribute("viewBox", "0 0 16 16");
  symbol.setAttribute("aria-hidden", "true");
  symbol.classList.add("dashboard-action-icon");
  const shape = document.createElementNS(symbol.namespaceURI, "path");
  shape.setAttribute("d", state.running ? "M3 3h10v10H3Z" : "M4 2l10 6-10 6Z");
  symbol.append(shape);
  launch.append(symbol);
  launch.className = "btn " + (state.running ? "btn-outline-danger" : "btn-primary");
  field("running").textContent = state.running_label;
  field("running").classList.toggle("text-success", state.running);
  field("connection").textContent = state.connection_label;
  field("connection").classList.toggle("text-success", state.connected);
  const game = state.game;
  field("match-heading").hidden = !game;
  field("match-clock").hidden = !game;
  field("clock").textContent = game?.clock || "";
  field("arena").textContent = game?.arena || "";
  const details = [game?.ended, game?.replay, game?.stale].filter(Boolean).join(" · ");
  field("match-status").hidden = !details;
  field("details").textContent = details;
  field("waiting").hidden = !!game;
  field("waiting").textContent = state.waiting;
  const spectators = game?.spectators || [];
  field("spectators").hidden = !spectators.length;
  field("spectators").textContent = spectators.length ? state.spectator_label + " · " + spectators.join(", ") : "";
  const teams = game?.teams || [];
  const nextTeams = JSON.stringify([teams, state.columns]);
  if (nextTeams !== teamsSignature) {
    teamsSignature = nextTeams;
    const scrollPositions = Array.from(field("teams").children, card => card.lastElementChild.scrollLeft);
    field("teams").replaceChildren(...teams.map(team => teamCard(team, state.columns)));
    Array.from(field("teams").children).forEach((card, index) => { card.lastElementChild.scrollLeft = scrollPositions[index] || 0; });
  }
  field("events-title").textContent = state.events_title;
  field("empty-events").hidden = !!state.events.length;
  field("empty-events").textContent = state.empty_events;
  const nextEvents = JSON.stringify(state.events);
  if (nextEvents !== eventsSignature) {
    eventsSignature = nextEvents;
    field("events").replaceChildren(...state.events.map((event) => {
      const item = node("li", "live-event p-3");
      item.append(node("strong", "small live-event-clock", event.clock), node("div", "text-break", event.message));
      return item;
    }));
  }
};

window.ipc.postMessage(JSON.stringify({ type: "live_match_ready" }));
