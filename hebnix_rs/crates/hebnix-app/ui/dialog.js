const dialog = document.getElementById("dialog");
const title = document.getElementById("title");
const body = document.getElementById("body");
const actions = document.getElementById("actions");
let activeId = null;
let submitting = false;
let current;

function submit(key) {
  if (!current || submitting) return;
  const message = JSON.stringify({ type: "dialog", id: current.id, key });
  submitting = true;
  if (!current.buttons.find(button => button.key === key)?.close) {
    window.ipc.postMessage(message);
    submitting = false;
    return;
  }
  dialog.classList.add("is-closing");
  window.setTimeout(() => {
    if (dialog.open) dialog.close();
    dialog.classList.remove("is-closing");
    activeId = null;
    window.ipc.postMessage(message);
  }, window.matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 150);
}

// a changelog author: their GitHub avatar, which opens their profile through the dialog's IPC
function authorLink(id, login) {
  const link = document.createElement("button");
  link.type = "button";
  link.className = "btn btn-link p-0 me-1 align-middle";
  link.title = "@" + login;
  link.setAttribute("aria-label", "@" + login + " on GitHub");
  const image = document.createElement("img");
  image.src = "https://github.com/" + encodeURIComponent(login) + ".png?size=40";
  image.width = 20;
  image.height = 20;
  image.alt = "";
  image.className = "rounded-circle";
  link.append(image);
  link.addEventListener("click", () => {
    window.ipc.postMessage(JSON.stringify({ type: "dialog", id, key: "profile:" + login }));
  });
  return link;
}

window.showDialog = data => {
  const changed = activeId !== data.id;
  activeId = data.id;
  current = data;
  submitting = false;
  title.textContent = data.title;
  body.replaceChildren();
  for (const line of data.lines) {
    const row = document.createElement("p");
    row.className = "mb-2";
    if (typeof line === "string") {
      row.textContent = line;
    } else {
      if (line.author) row.append(authorLink(data.id, line.author), " ");
      row.append(line.text);
    }
    body.append(row);
  }
  for (const item of data.rows || []) {
    const row = document.createElement("div");
    row.className = "d-flex align-items-center gap-2 mb-2";
    const name = document.createElement("strong");
    name.className = "text-break";
    name.textContent = item.name;
    const status = document.createElement("span");
    status.className = "text-body-secondary me-auto";
    status.textContent = item.status;
    row.append(name, status);
    for (const action of item.actions) {
      const node = document.createElement("button");
      node.type = "button";
      node.className = "btn btn-sm btn-outline-secondary";
      node.textContent = action.label;
      node.disabled = action.disabled;
      node.addEventListener("click", () => submit(action.key));
      row.append(node);
    }
    body.append(row);
  }
  for (const line of data.log || []) {
    const row = document.createElement("p");
    row.className = "small text-body-secondary mb-1 text-break";
    row.textContent = line;
    body.append(row);
  }
  if (data.error) {
    const error = document.createElement("p");
    error.className = "text-danger mb-2";
    error.textContent = data.error;
    body.append(error);
  }
  if (data.progress) {
    const progress = document.createElement("progress");
    progress.className = "w-100";
    progress.setAttribute("aria-label", data.progress.label);
    if (data.progress.total) {
      progress.max = data.progress.total;
      progress.value = data.progress.value;
    }
    body.append(progress);
  }
  if (data.toggle) {
    const label = document.createElement("label");
    label.className = "d-flex align-items-center gap-2";
    const input = document.createElement("input");
    input.className = "form-check-input mt-0";
    input.type = "checkbox";
    input.checked = data.toggle.checked;
    input.addEventListener("change", () => {
      window.ipc.postMessage(JSON.stringify({ type: "dialog", id: data.id, key: input.checked ? "on" : "off" }));
    });
    label.append(input, data.toggle.label);
    body.append(label);
  }
  actions.replaceChildren();
  for (const action of data.buttons) {
    const node = document.createElement("button");
    node.type = "button";
    node.className = "btn btn-" + (action.key === "primary" ? "primary" : "outline-secondary");
    node.textContent = action.label;
    node.addEventListener("click", () => submit(action.key));
    actions.append(node);
  }
  if (changed && dialog.open) dialog.close();
  if (!dialog.open) dialog.showModal();
};

window.clearDialog = () => {
  if (dialog.open) dialog.close();
  dialog.classList.remove("is-closing");
  activeId = null;
  current = null;
  submitting = false;
};

dialog.addEventListener("cancel", event => {
  event.preventDefault();
  if (current?.buttons.some(button => button.key === "dismiss")) submit("dismiss");
});

window.ipc.postMessage(JSON.stringify({ type: "dialog_ready" }));
