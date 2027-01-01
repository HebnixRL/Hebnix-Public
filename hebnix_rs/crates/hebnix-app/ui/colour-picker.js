// Share one HSV picker across static and dynamically rendered colour inputs.
(() => {
  let active;
  window.hebnixColourPicker = { input: () => active?.input || null };
  function close() {
    if (!active) return;
    active.panel.remove();
    active = null;
    document.dispatchEvent(new Event('hebnix-colour-picker-closed'));
  }
  function open(input) {
    close();
    const rgb = input.value.slice(1).match(/../g).map(x => parseInt(x, 16) / 255);
    const max = Math.max(...rgb), min = Math.min(...rgb), delta = max - min;
    let h = delta === 0 ? 0 : max === rgb[0] ? ((rgb[1] - rgb[2]) / delta + 6) % 6
      : max === rgb[1] ? (rgb[2] - rgb[0]) / delta + 2 : (rgb[0] - rgb[1]) / delta + 4;
    h *= 60;
    let s = max === 0 ? 0 : delta / max, v = max;
    const panel = document.createElement('div');
    panel.className = 'hebnix-colour-picker';
    panel.setAttribute('role', 'dialog');
    panel.setAttribute('aria-label', 'Choose colour');
    const square = document.createElement('div');
    square.className = 'hebnix-colour-square';
    const marker = document.createElement('span');
    marker.className = 'hebnix-colour-marker';
    square.append(marker);
    const hue = document.createElement('input');
    hue.type = 'range'; hue.min = '0'; hue.max = '360'; hue.step = '0.1';
    hue.value = String(h); hue.className = 'hebnix-colour-hue';
    hue.setAttribute('aria-label', 'Hue');
    const axes = ['Saturation', 'Brightness'].map(label => {
      const slider = document.createElement('input');
      slider.type = 'range'; slider.min = '0'; slider.max = '100'; slider.step = '0.1';
      slider.className = 'visually-hidden'; slider.setAttribute('aria-label', label);
      panel.append(slider);
      return slider;
    });
    panel.prepend(square, hue);
    const render = () => {
      square.style.setProperty('--picker-hue', `hsl(${h} 100% 50%)`);
      marker.style.left = `${s * 100}%`; marker.style.top = `${(1 - v) * 100}%`;
      axes[0].value = String(s * 100); axes[1].value = String(v * 100);
    };
    let changed = false;
    const update = () => {
      render();
      const c = v * s, x = c * (1 - Math.abs((h / 60) % 2 - 1)), m = v - c;
      const channels = [[c,x,0], [x,c,0], [0,c,x], [0,x,c], [x,0,c], [c,0,x]][Math.floor(h / 60) % 6];
      input.value = '#' + channels.map(n => Math.round((n + m) * 255).toString(16).padStart(2, '0')).join('');
      changed = true;
      input.dispatchEvent(new Event('input', { bubbles: true }));
    };
    const commit = () => {
      if (changed) { changed = false; input.dispatchEvent(new Event('change', { bubbles: true })); }
    };
    const point = event => {
      const bounds = square.getBoundingClientRect();
      s = Math.max(0, Math.min(1, (event.clientX - bounds.left) / bounds.width));
      v = 1 - Math.max(0, Math.min(1, (event.clientY - bounds.top) / bounds.height));
      update();
    };
    square.addEventListener('pointerdown', event => {
      if (event.button !== 0) return;
      event.preventDefault(); square.setPointerCapture(event.pointerId); point(event);
    });
    square.addEventListener('pointermove', event => { if (square.hasPointerCapture(event.pointerId)) point(event); });
    square.addEventListener('pointerup', event => {
      if (square.hasPointerCapture(event.pointerId)) { square.releasePointerCapture(event.pointerId); commit(); }
    });
    square.addEventListener('pointercancel', commit);
    hue.addEventListener('input', () => { h = Number(hue.value); update(); });
    axes.forEach((slider, i) => slider.addEventListener('input', () => {
      if (i === 0) s = Number(slider.value) / 100; else v = Number(slider.value) / 100;
      update();
    }));
    [hue, ...axes].forEach(slider => slider.addEventListener('change', commit));
    // Everything outside an open modal is behind it and can't be clicked, so the picker
    // goes inside; as a popover it is neither covered nor cut off by the modal.
    (input.closest('dialog[open]') || document.body).append(panel);
    if (panel.showPopover) { panel.popover = 'manual'; panel.showPopover(); }
    active = { panel, input, commit };
    render();
    const anchor = input.getBoundingClientRect(), bounds = panel.getBoundingClientRect();
    panel.style.left = `${Math.max(8, Math.min(anchor.left, innerWidth - bounds.width - 8))}px`;
    panel.style.top = `${Math.max(8, Math.min(anchor.bottom + 6, innerHeight - bounds.height - 8))}px`;
    hue.focus();
  }
  document.addEventListener('click', event => {
    const input = event.target.closest('input[type="color"]');
    if (!input || input.disabled) return;
    event.preventDefault();
    if (active?.input === input) { active.commit(); close(); } else { active?.commit(); open(input); }
  }, true);
  document.addEventListener('pointerdown', event => {
    if (active && !active.panel.contains(event.target) && active.input !== event.target) { active.commit(); close(); }
  }, true);
  document.addEventListener('keydown', event => {
    if (active && event.key === 'Escape') {
      event.preventDefault(); const input = active.input; active.commit(); close(); input.focus();
    }
  });
  window.addEventListener('resize', () => { active?.commit(); close(); });
  document.addEventListener('scroll', event => {
    if (active && !active.panel.contains(event.target)) { active.commit(); close(); }
  }, true);
})();
