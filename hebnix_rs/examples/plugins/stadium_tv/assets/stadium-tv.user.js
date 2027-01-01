// ==UserScript==
// @name         Stadium TV remote
// @description  A seek bar for Instagram reels, and lets the Hebnix plugin Stadium TV move through them, like them and open their comments
// @version      3.0
// @match        https://www.instagram.com/*
// @grant        GM_xmlhttpRequest
// @connect      127.0.0.1
// @noframes
// ==/UserScript==
(() => {
  "use strict";
  const SERVER = "http://127.0.0.1:17896";
  const COMMENTS_SHAPE = 256 / 308; // height / width of the comments on the TV
  let seen = -1;                    // how many messages this page knows about; -1 until the first answer
  let auto = false;
  let connected = false;

  const onReels = () => /^\/reels?\//.test(location.pathname) && document.visibilityState === "visible";
  const click = (e) => e.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  const buttonOf = (e) => e?.closest('button, [role="button"], a') ?? e?.parentElement;

  // the reel in the middle of the page
  function current() {
    const middle = innerHeight / 2;
    return [...document.querySelectorAll("video")].find((v) => {
      const r = v.getBoundingClientRect();
      return r.width > 0 && r.top <= middle && r.bottom >= middle;
    });
  }

  // ---- moving on ----

  function scrollReels(video, way) {
    for (let e = video?.parentElement; e; e = e.parentElement) {
      if (e.scrollHeight > e.clientHeight + 50 && /auto|scroll/.test(getComputedStyle(e).overflowY)) {
        e.scrollBy({ top: way * e.clientHeight, behavior: "smooth" });
        return;
      }
    }
    scrollBy({ top: way * innerHeight, behavior: "smooth" });
  }

  function go(way) {
    const before = current();
    const arrow = document.querySelector(`[aria-label*="${way > 0 ? "next" : "previous"} reel" i]`);
    if (!arrow) return scrollReels(before, way);
    click(buttonOf(arrow));
    setTimeout(() => { if (before && current() === before) scrollReels(before, way); }, 900);
  }

  // a reel that starts over has ended
  const times = new WeakMap();
  document.addEventListener("timeupdate", (event) => {
    const v = event.target;
    const last = times.get(v) ?? 0;
    times.set(v, v.currentTime);
    if (connected && auto && !comments() && last > v.duration - 1 && v.currentTime < 1 && v.duration > 2 &&
        onReels() && v === current()) go(1);
  }, true);

  // ---- seeking ----

  function seek(video, time) {
    if (!video || !(video.duration > 0)) return;
    const to = Math.min(Math.max(0, time), video.duration - 0.1);
    times.set(video, to); // so that jumping back near the end does not look like the reel ending
    video.currentTime = to;
    drawBar();
  }
  const skip = (seconds) => { const v = current(); if (v) seek(v, v.currentTime + seconds); };

  const bar = document.createElement("div");
  const played = document.createElement("div");
  Object.assign(bar.style, { position: "fixed", zIndex: 2147483647, display: "none", cursor: "pointer", touchAction: "none",
    background: "rgba(255, 255, 255, 0.35)", boxShadow: "0 0 3px rgba(0, 0, 0, 0.6)" });
  Object.assign(played.style, { height: "100%", width: "0", background: "#ff8c00", pointerEvents: "none" });
  bar.append(played);

  function drawBar() {
    if (!bar.isConnected) document.body?.append(bar);
    const v = onReels() ? current() : null;
    const r = v?.getBoundingClientRect();
    if (!r || !(v.duration > 0)) { bar.style.display = "none"; return; }
    const height = Math.max(6, r.height / 110); // thick enough to see on the TV
    Object.assign(bar.style, { display: "block", left: `${r.left}px`, width: `${r.width}px`, height: `${height}px`,
      top: `${Math.min(innerHeight, r.bottom) - height - 4}px` });
    played.style.width = `${(v.currentTime / v.duration) * 100}%`;
  }
  setInterval(drawBar, 100);

  function drag(event) {
    const v = current();
    const r = bar.getBoundingClientRect();
    if (v) seek(v, ((event.clientX - r.left) / r.width) * v.duration);
  }
  bar.addEventListener("pointerdown", (e) => { bar.setPointerCapture?.(e.pointerId); drag(e); });
  bar.addEventListener("pointermove", (e) => { if (e.buttons & 1) drag(e); });
  for (const type of ["pointerdown", "mousedown", "mouseup", "click"]) {
    bar.addEventListener(type, (e) => { e.stopPropagation(); e.preventDefault(); }); // a click on the reel would pause it
  }

  // the same keys as in the game, for when the browser has the focus
  addEventListener("keydown", (e) => {
    const action = { ArrowLeft: "back", ArrowRight: "forward", ArrowUp: "restart" }[e.key];
    if (!action || !e.shiftKey || e.ctrlKey || e.altKey || e.metaKey || !onReels()) return;
    if (e.target.closest?.("input, textarea, [contenteditable]")) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    ACTIONS[action]();
  }, true);

  // ---- like and comments ----

  // the icon beside the current reel; the small hearts on comments are left out by size
  function icon(...labels) {
    const reel = current()?.getBoundingClientRect();
    if (!reel) return null;
    return [...document.querySelectorAll("svg[aria-label]")].find((e) => {
      const r = e.getBoundingClientRect();
      return labels.includes(e.getAttribute("aria-label")) && r.width >= 20 &&
        r.top >= Math.max(0, reel.top) - 5 && r.bottom <= Math.min(innerHeight, reel.bottom) + 5 && !panel?.contains(e);
    });
  }

  let panel = null;  // the scrolling list of comments
  let shift = 0;     // how far down the list the TV looks, once the list itself cannot scroll further

  function comments() {
    if (panel && !(panel.isConnected && panel.getBoundingClientRect().height > 50)) panel = null;
    return panel;
  }

  function lists() {
    const reel = current();
    return [...document.querySelectorAll("div, ul, section")].filter((e) => {
      if (!/auto|scroll/.test(getComputedStyle(e).overflowY) || e.contains(reel)) return false;
      const r = e.getBoundingClientRect();
      return r.width >= 200 && r.width <= 700 && r.height >= 100 && r.right > 0 && r.left < innerWidth;
    });
  }

  function toggleComments() {
    const open = comments();
    if (open) {
      let close = null;
      for (let e = open.parentElement; e && !e.contains(current()) && !close; e = e.parentElement) {
        close = e.querySelector('[aria-label="Close"]');
      }
      click(buttonOf(close ?? icon("Comment")) ?? document.body);
      return;
    }
    const button = icon("Comment");
    if (!button) return tell("no comment button found");
    const before = new Set(lists());
    click(buttonOf(button));
    let tries = 0;
    const look = setInterval(() => {
      const found = lists().filter((e) => !before.has(e));
      if (found.length) {
        panel = found.reduce((a, b) => (b.clientHeight > a.clientHeight ? b : a));
        shift = 0;
        report();
      } else if (++tries >= 25) {
        tell("comments did not open");
      }
      if (found.length || tries >= 25) clearInterval(look);
    }, 200);
  }

  const shown = () => Math.min(panel.clientHeight, panel.clientWidth * COMMENTS_SHAPE);

  function scrollComments(way) {
    let step = shown() * 0.75;
    if (way > 0) {
      const left = panel.scrollHeight - panel.clientHeight - panel.scrollTop;
      const scroll = Math.max(0, Math.min(step, left));
      panel.scrollBy({ top: scroll });
      shift = Math.min(panel.clientHeight - shown(), shift + step - scroll);
    } else {
      const back = Math.min(step, shift);
      shift -= back;
      panel.scrollBy({ top: back - step });
    }
    report();
  }

  // ---- talking to Hebnix ----

  // Hebnix only answers requests with this header, which other websites cannot send
  const request = (options) => GM_xmlhttpRequest({ timeout: 5000, ...options,
    url: SERVER + options.url, headers: { "X-Hebnix-TV": "1", "Content-Type": "text/plain" } });
  const send = (text) => request({ method: "POST", url: "/page/send", data: text });
  const tell = (what) => send(`note ${what}`);

  // where the reel and the comments are on the page
  let reported = "";
  function report() {
    if (!connected || !onReels()) return;
    const reel = current()?.getBoundingClientRect();
    if (!reel) return;
    const top = Math.max(0, reel.top);
    const parts = [devicePixelRatio, reel.left, top, reel.width, Math.min(innerHeight, reel.bottom) - top];
    if (comments()) {
      const r = panel.getBoundingClientRect();
      parts.push(r.left, r.top + shift, panel.clientWidth, shown());
    }
    const now = parts.map((v) => v.toFixed(2)).join();
    if (now !== reported) send(`view ${reported = now}`);
  }
  setInterval(report, 400);

  const ACTIONS = {
    down: () => (comments() ? scrollComments(1) : go(1)),
    up: () => (comments() ? scrollComments(-1) : go(-1)),
    back: () => skip(-5),
    forward: () => skip(5),
    restart: () => seek(current(), 0),
    comments: toggleComments,
    like: () => {
      const heart = icon("Like", "Unlike");
      if (heart) click(buttonOf(heart));
      else tell("no like button found");
    },
  };

  // answered with the auto-next setting
  function introduce() {
    reported = "";
    send(`hello ${GM_info.script.version}`);
  }

  function take(message) {
    if (message.startsWith("auto ")) auto = message === "auto on";
    else if (message === "report") introduce();
    else if (onReels()) ACTIONS[message]?.();
  }

  function listen() {
    const lost = () => { connected = false; reported = ""; seen = -1; setTimeout(listen, 3000); };
    request({
      method: "GET",
      url: `/page/messages?since=${seen}`,
      timeout: 30000,
      onload: (r) => {
        if (r.status !== 200) return lost();
        const answer = JSON.parse(r.responseText);
        const fresh = seen >= 0 && answer.count > seen ? answer.latest.slice(seen - answer.count) : [];
        const joined = seen < 0;
        connected = true;
        seen = answer.count;
        if (joined) introduce();
        fresh.forEach(take);
        setTimeout(listen, 0);
      },
      onerror: lost,
      ontimeout: lost,
    });
  }
  listen();
})();
