'use strict';
// Map viewer UI: picks the arena and background plan, loads the scenes they need, and shows
// what the arena would look like with the change, following Hebnix's swapper rules:
// a host hides its own non-collidable items of each replaced group, and each source map
// contributes only its items of the groups it supplies.

const $ = (id) => document.getElementById(id);
const COLORS = {
  arena: [0.6, 0.64, 0.7], sky: [0.44, 0.64, 0.91], fog: [0.81, 0.85, 0.89], lighting: [1, 0.84, 0.42],
  mountains: [0.6, 0.45, 0.34], trees: [0.31, 0.6, 0.29], buildings: [0.77, 0.6, 0.42], water: [0.18, 0.5, 0.82],
  effects: [0.95, 0.65, 0.31], grading: [0.71, 0.55, 0.91],
};
// untextured glows in these groups are light shafts and haze, not solid shapes
const SOFT = new Set(['fog', 'effects']);
// surfaces drawn as water or sky when their material has no texture of its own
const KIND = { water: 1, sky: 2, fog: 3 };
// groups with no meshes of their own change the environment
const ENV_ONLY = { lighting: 'lights the preview', grading: 'grades the preview' };
// light cones and glows without a colour parameter take their team's colour
function effectColor(name, key) {
  if (/team1|blue/i.test(name)) return [0.25, 0.55, 1.0];
  if (/team2|orange/i.test(name)) return [1.0, 0.55, 0.2];
  return SOFT.has(key) ? [0.9, 0.92, 0.95] : null;
}

const state = {
  init: null,
  host: '',
  fullMap: '',
  plan: {}, // group id -> source map id
  hidden: new Set(), // group ids (and 'arena') toggled off in the view
  highlight: true,
  fog: true,
};
const scenes = new Map(); // map id -> Promise<scene JSON>
let viewer = null;
let generation = 0;

async function api(path, body) {
  const options = body === undefined ? {} : { method: 'POST', body: JSON.stringify(body) };
  const response = await fetch(path, options);
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(data.error || `Request failed (${response.status})`);
  return data;
}

const nameOf = (id) => state.init?.arenas.find((a) => a.id.toLowerCase() === id.toLowerCase())?.name || id;

function showMessage(text) {
  $('message').hidden = !text;
  $('message').textContent = text || '';
}

function setLoading(text) {
  $('loading').hidden = !text;
  $('loading-text').textContent = text || '';
}

function loadScene(id) {
  if (!scenes.has(id)) {
    const promise = (async () => {
      const binary = (kind, what) => fetch(`/api/${kind}/${encodeURIComponent(id)}`).then((r) => {
        if (!r.ok) throw new Error(`Could not read the map ${what}`);
        return r.arrayBuffer();
      });
      const scene = await api(`/api/scene/${encodeURIComponent(id)}`);
      const [geo, tex] = await Promise.all([binary('geo', 'geometry'), binary('tex', 'textures')]);
      viewer.upload(id, scene, geo);
      viewer.uploadTextures(id, scene, tex);
      return scene;
    })();
    promise.catch(() => scenes.delete(id));
    scenes.set(id, promise);
  }
  return scenes.get(id);
}

// ---------- folder ----------

function applyInit(data) {
  state.init = data;
  $('path').value = data.path || '';
  const status = $('path-status');
  status.classList.toggle('error', !data.valid);
  status.textContent = data.valid ? folderLabel(data.path) : 'Choose your game folder';
  $('folder-toggle').title = data.path || '';
  scenes.clear();
  viewer?.retain(new Set());
  buildControls();
  if (!data.valid) {
    showMessage('Choose your Rocket League folder (the one holding TAGame) from the top right.');
    viewer?.setItems([]);
    toggleFolder(true);
    return;
  }
  toggleFolder(false);
  if (!data.arenas.some((a) => a.id === state.host)) {
    state.host = (data.arenas.find((a) => a.id === 'Park_P') || data.arenas[0])?.id || '';
  }
  syncControls();
  update(true);
}

const folderLabel = (path) => `Folder: ${(path || '').split(/[\\/]/).filter(Boolean).slice(-2).join('\\')}`;

function toggleFolder(open = $('folder').hidden) {
  $('folder').hidden = !open;
  $('folder-toggle').setAttribute('aria-expanded', String(open));
}

async function folderAction(path, body) {
  const status = $('path-status');
  status.classList.remove('error');
  status.textContent = 'Checking…';
  try {
    const data = await api(path, body);
    if (data.cancelled) { status.textContent = state.init?.valid ? folderLabel(state.init.path) : 'Choose your game folder'; return; }
    applyInit(data);
  } catch (e) {
    status.classList.add('error');
    status.textContent = e.message;
  }
}

// ---------- controls ----------

function arenaOptions(select, first) {
  select.replaceChildren();
  if (first) select.add(new Option(first[1], first[0]));
  for (const a of state.init.arenas) select.add(new Option(a.name, a.id));
}

function buildControls() {
  const init = state.init;
  arenaOptions($('host'));
  arenaOptions($('full-map'), ['', 'Same as arena']);
  const box = $('groups');
  box.replaceChildren();
  for (const g of init.groups) {
    const row = document.createElement('div');
    row.className = 'group-row';
    row.title = g.hint + (ENV_ONLY[g.id] ? ` (${ENV_ONLY[g.id]})` : '');
    const swatch = document.createElement('span');
    swatch.className = 'swatch';
    swatch.dataset.g = g.id;
    const label = document.createElement('span');
    label.className = 'group-label';
    label.append(g.label);
    const count = document.createElement('span');
    count.className = 'count';
    count.id = `count-${g.id}`;
    label.append(count);
    const select = document.createElement('select');
    select.dataset.group = g.id;
    arenaOptions(select, ['', 'Own']);
    select.addEventListener('change', () => {
      if (select.value) state.plan[g.id] = select.value; else delete state.plan[g.id];
      update();
    });
    const eye = document.createElement('button');
    eye.type = 'button';
    eye.className = 'eye';
    eye.dataset.eye = g.id;
    eye.textContent = '●';
    eye.title = 'Show or hide in the view';
    row.append(swatch, label, select, eye);
    box.append(row);
  }
  document.querySelectorAll('.eye').forEach((eye) => {
    eye.onclick = () => {
      const id = eye.dataset.eye;
      if (state.hidden.has(id)) state.hidden.delete(id); else state.hidden.add(id);
      eye.classList.toggle('off', state.hidden.has(id));
      compose();
    };
    eye.classList.toggle('off', state.hidden.has(eye.dataset.eye));
  });
}

function syncControls() {
  $('host').value = state.host;
  $('full-map').value = state.fullMap;
  document.querySelectorAll('#groups select').forEach((s) => {
    s.value = state.plan[s.dataset.group] || '';
    s.classList.toggle('changed', !!s.value);
  });
}

function save() {
  localStorage.setItem('mapview', JSON.stringify({ host: state.host, fullMap: state.fullMap, plan: state.plan }));
}

// ---------- composition ----------

const base = () => state.fullMap || state.host;

/** Map id -> groups it supplies, for every map that differs from the base. */
function sources() {
  const out = new Map();
  for (const [group, src] of Object.entries(state.plan)) {
    if (!src || src.toLowerCase() === base().toLowerCase()) continue;
    if (!out.has(src)) out.set(src, new Set());
    out.get(src).add(group);
  }
  return out;
}

async function update() {
  syncControls();
  save();
  refreshCode();
  if (!state.init?.valid || !state.host) return;
  const mine = ++generation;
  const needed = [base(), ...sources().keys()];
  const missing = needed.filter((id) => !viewer.has(id));
  if (missing.length) setLoading(`Loading ${missing.map(nameOf).join(', ')}…`);
  try {
    await Promise.all(needed.map(loadScene));
  } catch (e) {
    if (mine === generation) { setLoading(''); showMessage(e.message); }
    return;
  }
  if (mine !== generation) return;
  setLoading('');
  showMessage('');
  // keep the maps in use plus a few recent ones on the GPU
  const keep = new Set(needed);
  for (const id of [...scenes.keys()].reverse()) { if (keep.size >= 5) break; keep.add(id); }
  for (const id of [...scenes.keys()]) if (!keep.has(id)) scenes.delete(id);
  viewer.retain(keep);
  await compose();
}

async function compose() {
  if (!state.init?.valid || !state.host || !viewer.has(base())) return;
  const baseScene = await scenes.get(base());
  const supplied = sources();
  const replaced = new Set([...supplied.values()].flatMap((s) => [...s]));
  const list = [];
  const add = (scene, sceneId, item, swapped) => {
    const key = item.g || 'arena';
    if (state.hidden.has(key)) return;
    // group colours only show on surfaces without a texture or colour of their own
    const color = effectColor(scene.meshes[item.mesh]?.name || '', key) || COLORS[key] || COLORS.arena;
    list.push({ scene: sceneId, item, color, soft: SOFT.has(key), kind: KIND[key] || 0, swapped });
  };
  for (const item of baseScene.items) {
    if (item.g && replaced.has(item.g) && !item.col) continue;
    add(baseScene, base(), item, false);
  }
  // particle emitters follow their group like the meshes do
  const particles = [];
  for (const p of baseScene.particles || []) {
    if (!replaced.has(p.g) && !state.hidden.has(p.g)) particles.push({ scene: base(), p });
  }
  let env = { ...baseScene.env };
  for (const [src, groups] of supplied) {
    const scene = await scenes.get(src);
    for (const item of scene.items) if (item.g && groups.has(item.g)) add(scene, src, item, true);
    for (const p of scene.particles || []) if (groups.has(p.g) && !state.hidden.has(p.g)) particles.push({ scene: src, p });
    if (groups.has('lighting')) { env.sun = scene.env.sun; env.sky = scene.env.sky; env.sky_lower = scene.env.sky_lower; }
    if (groups.has('fog')) env.fog = scene.env.fog;
    if (groups.has('grading')) env.grading = scene.env.grading;
  }
  if (state.hidden.has('fog')) env.fog = null;
  if (state.hidden.has('grading')) env.grading = null;
  viewer.setItems(list);
  viewer.setParticles(particles);
  viewer.setEnv(env);
  // boost pads sit on the pitch, so they give its height on maps with a raised floor
  const pads = baseScene.items.filter((i) => /^BoostPad/i.test(baseScene.meshes[i.mesh]?.name || '')).map((i) => i.m[11]);
  viewer.setFloor(pads.length ? Math.min(...pads) : 0);

  // counts: base items per group, and what each source brings
  for (const g of state.init.groups) {
    const el = $(`count-${g.id}`);
    const own = baseScene.groups[g.id] || 0;
    const src = state.plan[g.id];
    let text = own ? ` ${own}` : '';
    if (src && supplied.has(src)) {
      const other = (await scenes.get(src)).groups[g.id] || 0;
      text = ` ${own} → ${other}`;
    }
    el.textContent = text;
  }
  const swapped = list.filter((e) => e.swapped).length;
  $('stats').textContent = `${list.length} items` + (swapped ? ` · ${swapped} swapped in` : '') +
    (baseScene.warnings.length ? ` · ${baseScene.warnings.join('; ')}` : '');
}

// ---------- selection ----------

function showSelection(entry) {
  const box = $('selection');
  if (!entry) { box.hidden = true; return; }
  const item = entry.item;
  const scene = scenes.get(entry.scene);
  box.hidden = false;
  box.replaceChildren();
  const title = document.createElement('h2');
  const close = document.createElement('button');
  close.type = 'button'; close.className = 'small ghost close'; close.textContent = '✕'; close.title = 'Close';
  close.onclick = () => viewer.select(-1);
  const dl = document.createElement('dl');
  const group = state.init.groups.find((g) => g.id === item.g);
  scene?.then((s) => {
    const mesh = s.meshes[item.mesh];
    title.textContent = mesh?.name || item.actor || 'Item';
    title.title = item.actor || '';
    const textures = [...new Set(item.mats.map((m) => s.textures[s.materials[m]?.tex]?.name).filter(Boolean))].slice(0, 3);
    const rows = [
      ['Group', group ? group.label : 'Arena (never swapped)'],
      ['From', `${nameOf(entry.scene)}${item.pkg.toLowerCase() !== entry.scene.toLowerCase() ? ` · ${item.pkg}` : ''}`],
      ['Texture', textures.join(', ') || '—'],
      ['Triangles', mesh ? mesh.tris.toLocaleString() : '?'],
      ['Collidable', item.col ? 'Yes, kept by a host' : 'No'],
    ];
    for (const [k, v] of rows) {
      const dt = document.createElement('dt'); dt.textContent = k;
      const dd = document.createElement('dd'); dd.textContent = v; dd.title = v;
      dl.append(dt, dd);
    }
  });
  const parts = [close, title, dl];
  if (group && group.id !== 'grading') {
    const hide = document.createElement('button');
    hide.className = 'small'; hide.type = 'button'; hide.textContent = `Hide ${group.label.toLowerCase()}`;
    hide.onclick = () => { state.hidden.add(group.id); document.querySelector(`.eye[data-eye="${group.id}"]`)?.classList.add('off'); viewer.select(-1); compose(); };
    parts.push(hide);
  }
  box.append(...parts);
}

// ---------- share codes ----------

async function refreshCode() {
  const change = { host: state.host, map: state.fullMap || null, background: {} };
  for (const [g, src] of Object.entries(state.plan)) if (src) change.background[g] = src;
  const empty = !change.map && !Object.keys(change.background).length;
  $('copy').disabled = empty;
  if (empty) { $('code').value = ''; return; }
  try {
    $('code').value = (await api('/api/code', change)).code;
  } catch {
    $('code').value = '';
  }
}

async function importCode() {
  const status = $('code-status');
  status.classList.remove('error');
  try {
    const change = await api('/api/parse', { code: $('import').value });
    const known = (id) => state.init.arenas.find((a) => a.id.toLowerCase() === id.toLowerCase())?.id;
    const host = known(change.host);
    if (!host) throw new Error(`${change.host} is not in this game folder.`);
    state.host = host;
    state.fullMap = change.map ? known(change.map) || '' : '';
    state.plan = {};
    for (const [g, src] of Object.entries(change.background || {})) {
      const id = known(src);
      if (id) state.plan[g] = id;
    }
    status.textContent = `Loaded the change for ${nameOf(host)}.`;
    $('import').value = '';
    update();
  } catch (e) {
    status.classList.add('error');
    status.textContent = e.message;
  }
}

// ---------- start ----------

async function start() {
  try {
    viewer = new Viewer($('view'));
  } catch (e) {
    showMessage(`The 3D view could not start: ${e.message}`);
    return;
  }
  viewer.onSelect = showSelection;
  viewer.onLook = () => { $('zoom-level').textContent = `${Math.round(75 / viewer.look.fov * 100)}%`; };
  viewer.onLook();
  try {
    const saved = JSON.parse(localStorage.getItem('mapview') || '{}');
    state.host = saved.host || '';
    state.fullMap = saved.fullMap || '';
    state.plan = saved.plan || {};
  } catch { /* fresh start */ }

  $('use-path').onclick = () => folderAction('/api/path', { path: $('path').value });
  $('path').onkeydown = (e) => { if (e.key === 'Enter') $('use-path').click(); };
  $('browse').onclick = () => folderAction('/api/browse', {});
  $('detect').onclick = () => folderAction('/api/detect', {});
  $('folder-toggle').onclick = () => toggleFolder();
  document.addEventListener('pointerdown', (e) => {
    if (!$('folder').hidden && state.init?.valid && !e.target.closest('#folder, #folder-toggle')) toggleFolder(false);
  });
  $('host').onchange = () => { state.host = $('host').value; update(); };
  $('full-map').onchange = () => {
    state.fullMap = $('full-map').value === state.host ? '' : $('full-map').value;
    update();
  };
  $('reset').onclick = () => { state.plan = {}; state.fullMap = ''; update(); };
  $('highlight').onchange = () => { state.highlight = $('highlight').checked; viewer.setHighlight(state.highlight); };
  $('fog-on').onchange = () => { state.fog = $('fog-on').checked; viewer.setFog(state.fog); };
  $('grade-on').onchange = () => { viewer.setGrading($('grade-on').checked); };
  $('copy').onclick = async () => {
    try {
      await navigator.clipboard.writeText($('code').value);
      $('code-status').textContent = 'Copied.';
    } catch {
      $('code').select();
      document.execCommand('copy');
      $('code-status').textContent = 'Copied.';
    }
  };
  $('import-go').onclick = importCode;
  $('import').onkeydown = (e) => { if (e.key === 'Enter') importCode(); };

  try {
    applyInit(await api('/api/init'));
  } catch (e) {
    showMessage(e.message);
  }
}

start();
