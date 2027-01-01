const field = (id) => document.getElementById(id);
const send = (action) => window.ipc.postMessage(JSON.stringify({ type: "replay_upload", action }));
const settings = ["save_locally", "upload_enabled", "naming_template", "visibility", "group_id", "fiftyfifty_enabled", "fiftyfifty_group_id", "debug_logging"];
const protectedFields = ["api_key", "clear_key", "visibility", "group_id"];
const fiftyfiftyFields = ["fiftyfifty_api_key", "clear_fiftyfifty_key", "fiftyfifty_group_id"];
let historySignature = "";

settings.forEach((key) => field(key).addEventListener("change", (event) => {
  const input = event.target;
  send({ type: key, value: input.type === "checkbox" ? input.checked : input.value });
}));
field("enabled").addEventListener("change", (event) => {
  send({ type: "enable", value: event.target.checked });
  event.target.disabled = true;
});
[["api_key", "clear_key"], ["fiftyfifty_api_key", "clear_fiftyfifty_key"]].forEach(([key, clear]) => {
  field(key).addEventListener("change", (event) => {
    if (event.target.value) {
      send({ type: key, value: event.target.value });
      event.target.value = "";
    }
  });
  field(clear).addEventListener("click", () => {
    field(key).value = "";
    send({ type: key, value: "" });
  });
});
field("check").addEventListener("click", () => send({ type: "check" }));

function textElement(tag, classes, value) {
  const element = document.createElement(tag);
  element.className = classes;
  element.textContent = value;
  return element;
}

function renderHistory(entries) {
  const signature = JSON.stringify(entries);
  if (signature === historySignature) return;
  historySignature = signature;
  field("empty").hidden = entries.length > 0;
  field("history").replaceChildren(...entries.map((entry) => {
    const item = textElement("li", "list-group-item px-0 bg-transparent", "");
    const heading = textElement("div", "d-flex flex-wrap align-items-center gap-2", "");
    const colour=/fail|error/i.test(entry.outcome)?"warning":/upload|already/i.test(entry.outcome)?"success":"secondary";
    heading.append(textElement("strong","text-break",entry.title || "Replay"),textElement("span","badge text-wrap text-start text-bg-"+colour,entry.outcome));
    [
      [entry.has_link, "Open on ballchasing.com", "open"],
      [entry.has_fiftyfifty_link, "Open on fiftyfifty", "open_fiftyfifty"],
    ].filter(([shown]) => shown).forEach(([, label, type]) => {
      const link = textElement("button", "btn btn-link p-0", label);
      link.type = "button";
      link.addEventListener("click", () => send({ type, guid: entry.guid }));
      heading.append(link);
    });
    item.append(heading);
    const details=textElement("details","small text-body-secondary mt-2","");
    details.append(textElement("summary","","Replay ID"),textElement("span","font-monospace text-break",entry.guid));item.append(details);
    (entry.warning || "").split("\n").filter(Boolean).forEach((warning) => item.append(textElement("div", "text-warning small text-break", warning)));
    return item;
  }));
}

window.showReplayUpload = (state) => {
  settings.forEach((key) => {
    const input = field(key);
    if (input.type === "checkbox") input.checked = state[key];
    else if (document.activeElement !== input) input.value = state[key];
  });
  field("upload-options").hidden = !state.upload_enabled;
  field("enabled").checked = state.enabled;
  field("enabled").disabled = !state.can_toggle;
  field("save_locally").disabled = !state.options_available;
  field("upload_enabled").disabled = !state.options_available;
  protectedFields.forEach((key) => { field(key).disabled = !state.upload_enabled; });
  field("clear_key").disabled ||= !state.has_key;
  field("api_key").placeholder = state.has_key ? "API key saved" : "";
  field("missing-key").hidden = !state.upload_enabled || state.has_key;
  field("fiftyfifty-options").hidden = !state.fiftyfifty_enabled;
  field("fiftyfifty_enabled").disabled = !state.options_available;
  fiftyfiftyFields.forEach((key) => { field(key).disabled = !state.fiftyfifty_enabled; });
  field("clear_fiftyfifty_key").disabled ||= !state.has_fiftyfifty_key;
  field("fiftyfifty_api_key").placeholder = state.has_fiftyfifty_key ? "API key saved" : "";
  field("missing-fiftyfifty-key").hidden = !state.fiftyfifty_enabled || state.has_fiftyfifty_key;
  field("invalid-fiftyfifty-group").hidden = state.fiftyfifty_group_valid;
  field("check").disabled = !state.can_check;
  field("patch-status").hidden = !state.patch_status;
  field("patch-status").textContent = state.patch_status;
  field("status").textContent = state.pending ? state.status + " · Checking or delivering replay" : state.status;
  renderHistory(state.history);
};

window.ipc.postMessage(JSON.stringify({ type: "replay_upload_ready" }));
