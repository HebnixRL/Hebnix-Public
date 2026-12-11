const navigation = document.getElementById("navigation");
const tabs = /*TABS*/[];
const send = action => window.ipc.postMessage(JSON.stringify(action));
let expanded = null;
let selectedTab = null;
let selectedChild = null;
let selectedLeaf = null;
const expandedChildren = new Map();
const closingPanels = new WeakMap();
const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");

function setPanelExpanded(panel, button, open) {
  if (!open && !panel.hidden && panel.contains(document.activeElement)) button.focus();
  if (open || reducedMotion.matches) {
    closingPanels.get(panel)?.cancel();
    closingPanels.delete(panel);
    panel.classList.remove("subnav-closing");
    panel.inert = false;
    panel.hidden = !open;
    return;
  }
  if (panel.hidden || closingPanels.has(panel)) return;
  panel.inert = true;
  const style = getComputedStyle(panel);
  const animation = panel.animate([
    { height: style.height, opacity: style.opacity, marginBlock: style.marginBlock },
    { height: "0px", opacity: 0, marginBlock: "0px" },
  ], { duration: 150, easing: "ease-in", fill: "forwards" });
  panel.classList.add("subnav-closing");
  closingPanels.set(panel, animation);
  animation.onfinish = () => {
    if (closingPanels.get(panel) !== animation) return;
    panel.hidden = true;
    panel.classList.remove("subnav-closing");
    closingPanels.delete(panel);
    animation.cancel();
  };
}

reducedMotion.addEventListener("change", updateSelection);

function buttonFor(label, action) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "btn btn-sm";
  button.textContent = label;
  button.addEventListener("click", action);
  return button;
}

function markCurrent(button, current) {
  button.classList.toggle("active", current);
  if (current) button.setAttribute("aria-current", "page");
  else button.removeAttribute("aria-current");
}

// Lucide icons (lucide-static 0.469.0, ISC), the same set as onboarding's, and Tabler's
// sandbox (Tabler Icons 3.19.0, MIT) for Freeplay, by tab config key
const icons = {
  "Home": '<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-5.999a2 2 0 0 1 2.582 0l7 5.999A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  "Maps": '<path d="M14.106 5.553a2 2 0 0 0 1.788 0l3.659-1.83A1 1 0 0 1 21 4.619v12.764a1 1 0 0 1-.553.894l-4.553 2.277a2 2 0 0 1-1.788 0l-4.212-2.106a2 2 0 0 0-1.788 0l-3.659 1.83A1 1 0 0 1 3 19.381V6.618a1 1 0 0 1 .553-.894l4.553-2.277a2 2 0 0 1 1.788 0z"/><path d="M15 5.764v15"/><path d="M9 3.236v15"/>',
  "Items": '<path d="M19 17h2c.6 0 1-.4 1-1v-3c0-.9-.7-1.7-1.5-1.9C18.7 10.6 16 10 16 10s-1.3-1.4-2.2-2.3c-.5-.4-1.1-.7-1.8-.7H5c-.6 0-1.1.4-1.4.9l-1.4 2.9A3.7 3.7 0 0 0 2 12v4c0 .6.4 1 1 1h2"/><circle cx="7" cy="17" r="2"/><path d="M9 17h6"/><circle cx="17" cy="17" r="2"/>',
  "UPK Studio": '<circle cx="13.5" cy="6.5" r=".5" fill="currentColor"/><circle cx="17.5" cy="10.5" r=".5" fill="currentColor"/><circle cx="8.5" cy="7.5" r=".5" fill="currentColor"/><circle cx="6.5" cy="12.5" r=".5" fill="currentColor"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z"/>',
  "Freeplay": '<path d="M19.953 8.017l1.047 6.983v2a3 3 0 0 1 -3 3h-12a3 3 0 0 1 -3 -3v-2l1.245 -8.297a2 2 0 0 1 1.977 -1.703h3.778"/><path d="M3 15h18"/><path d="M13 3l5.5 1.5"/><path d="M15.75 3.75l-2 7"/><path d="M7 10.5c1.667 -.667 3.333 -.667 5 0c1.667 .667 3.333 .667 5 0"/>',
  "Game Mods": '<path d="M20 7h-9"/><path d="M14 17H5"/><circle cx="17" cy="17" r="3"/><circle cx="7" cy="7" r="3"/>',
  "Spoofer": '<path d="M18 20a6 6 0 0 0-12 0"/><circle cx="12" cy="10" r="4"/><circle cx="12" cy="12" r="10"/>',
  "Replays": '<path d="m16 13 5.223 3.482a.5.5 0 0 0 .777-.416V7.87a.5.5 0 0 0-.752-.432L16 10.5"/><rect x="2" y="6" width="14" height="12" rx="2"/>',
  "Plugins": '<path d="M12 22v-5"/><path d="M9 8V2"/><path d="M15 8V2"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/>',
  "Settings": '<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>',
  "Console": '<polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/>',
  "About": '<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>',
};

function withIcon(button, key) {
  if (!icons[key]) return;
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  svg.innerHTML = icons[key];
  const text = document.createElement("span");
  text.className = "nav-icon-label";
  text.append(svg, button.textContent);
  button.replaceChildren(text);
}

const groups = tabs.map(({ key, label, children, descendants }, tab) => {
  const group = document.createElement("div");
  const panel = document.createElement("div");
  panel.id = "subtabs-" + tab;
  panel.className = "subnav";
  panel.hidden = true;
  const button = buttonFor(label, () => {
    if (children.length && expanded === tab) {
      expanded = null;
      updateSelection();
    } else {
      expanded = children.length ? tab : null;
      send({ type: "select", tab, child: null });
      updateSelection();
    }
  });
  button.classList.add("main-tab");
  withIcon(button, key);
  if (children.length) button.setAttribute("aria-controls", panel.id);
  group.append(button);
  const leaves = [];
  const childButtons = children.map((name, child) => {
    const options = descendants?.[child] || [];
    const list = document.createElement("div");
    list.id = "leaf-tabs-" + tab + "-" + child;
    list.className = "subnav";
    list.hidden = true;
    leaves.push(list);
    const childButton = buttonFor(name === "Swapper" ? "Items" : name, () => {
      if (options.length && selectedTab === tab && selectedChild === child &&
          expandedChildren.get(tab) === child) {
        expandedChildren.delete(tab);
        updateSelection();
      } else {
        expanded = tab;
        expandedChildren.set(tab, child);
        send({ type: "select", tab, child });
        updateSelection();
      }
    });
    if (options.length) {
      childButton.classList.add("main-tab");
      childButton.setAttribute("aria-controls", list.id);
    }
    for (const [leaf, text] of options) {
      const leafButton = buttonFor(text, () => {
        selectedLeaf = leaf;
        send({ type: "nested", tab, child, leaf });
        updateSelection();
      });
      leafButton.dataset.leaf = leaf;
      list.append(leafButton);
    }
    panel.append(childButton, list);
    return childButton;
  });
  if (children.length) group.append(panel);
  navigation.append(group);
  return { button, panel, children: childButtons, leaves };
});

function updateSelection() {
  groups.forEach(({ button, panel, children, leaves }, tab) => {
    markCurrent(button, tab === selectedTab && !children.length);
    button.classList.toggle("active", tab === selectedTab);
    setPanelExpanded(panel, button, tab === expanded);
    if (children.length) button.setAttribute("aria-expanded", String(tab === expanded));
    children.forEach((button, child) => {
      const selected = tab === selectedTab && child === selectedChild;
      markCurrent(button, selected);
      const list = leaves[child];
      const open = list.children.length > 0 && expandedChildren.get(tab) === child;
      setPanelExpanded(list, button, open);
      if (list.children.length) button.setAttribute("aria-expanded", String(open));
      list.querySelectorAll("button").forEach(leaf => {
        markCurrent(leaf, selected && Number(leaf.dataset.leaf) === selectedLeaf);
      });
    });
  });
}

window.selectHebnixTab = (tab, child, leaf = null) => {
  if (selectedTab !== tab || selectedChild !== child) {
    expanded = tab;
    if (child !== null) expandedChildren.set(tab, child);
  }
  selectedTab = tab;
  selectedChild = child;
  selectedLeaf = leaf;
  updateSelection();
};
send({ type: "ready" });
