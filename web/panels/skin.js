import { tr } from '../i18n.js';

const SIZES = [1024, 2048, 4096];

function el(tag, attrs, children) {
  const e = document.createElement(tag);
  Object.entries(attrs || {}).forEach(([k, v]) => {
    if (k === 'text') e.textContent = v;
    else e.setAttribute(k, v);
  });
  (children || []).forEach((c) => e.appendChild(c));
  return e;
}

const copy = (x) => JSON.parse(JSON.stringify(x));
const norm = (s) => (s ? { ...s, layers: (s.layers || []).map((l) => ({ ...l })) } : null);
const toSrgb = (c) => (c <= 0.0031308 ? 12.92 * c : 1.055 * Math.pow(c, 1 / 2.4) - 0.055);
const toLinear = (c) => (c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4));
const hex = (rgb) => '#' + rgb.map((c) => Math.round(Math.min(Math.max(toSrgb(c), 0), 1) * 255).toString(16).padStart(2, '0')).join('');
const unhex = (h) => [1, 3, 5].map((i) => +(toLinear(parseInt(h.slice(i, i + 2), 16) / 255)).toFixed(4));
const isStroke = (m) => m && m.stroke !== undefined;
const isStamp = (m) => m && m.stamp !== undefined;

function uniqueName(spec, want) {
  if (!spec.layers.some((l) => l.name === want)) return want;
  for (let k = 2; ; k++) if (!spec.layers.some((l) => l.name === `${want}_${k}`)) return `${want}_${k}`;
}

function newLayer(spec, kind, style) {
  const base = kind === 'paint' ? 'paint' : style.replace(/-/g, '_');
  return { name: uniqueName(spec, base), kind, style, amount: kind === 'grime' ? 0.5 : 1, variant: 0, seed: 1 + spec.layers.length };
}

function mount(root, api) {
  const box = el('div', { class: 'gf-skin' });
  root.appendChild(box);
  let catalog = null;
  let loadError = null;
  let selected = 0;
  let landmarks = '';
  let lookId = null;

  function commit(next) {
    const prev = api.skin.get();
    if (JSON.stringify(norm(prev)) === JSON.stringify(norm(next))) return;
    const label = tr('history.skin');
    api.skin.set(next);
    api.pushUndo({ label, undo: () => api.skin.set(prev), redo: () => api.skin.set(next) });
  }

  function edit(f) {
    const spec = norm(api.skin.get());
    if (!spec) return;
    const next = copy(spec);
    f(next);
    commit(next);
  }

  function styleOf(kind, style) {
    return catalog?.kinds.find((k) => k.kind === kind)?.styles.find((s) => s.style === style) || null;
  }

  function lookSelect(value, onPick) {
    const sel = el('select', { 'data-skin': 'look' });
    for (const l of catalog.looks) sel.appendChild(el('option', { value: l.id, text: tr(`skin.look.${l.id}`, null, l.id) }));
    if (!catalog.looks.some((l) => l.id === value)) sel.appendChild(el('option', { value, text: value }));
    sel.value = value;
    sel.addEventListener('change', () => onPick(sel.value));
    return el('label', { class: 'gf-stitch-row' }, [el('span', { text: tr('skin.look') }), sel]);
  }

  function statusLine() {
    const s = api.skin.status();
    const text = s.state === 'busy' ? tr('skin.updating') : s.state === 'ready' ? tr('skin.ready') : s.state === 'error' ? tr('skin.failed', { error: s.error }) : tr('skin.none');
    return el('div', { class: 'gf-body-note', 'data-skin': 'status', 'data-state': s.state, text });
  }

  function createUi() {
    box.appendChild(el('div', { class: 'gf-body-note', text: tr('skin.intro') }));
    const path = el('input', { type: 'text', placeholder: tr('skin.landmarks_hint'), 'data-skin': 'landmarks' });
    path.value = landmarks;
    path.addEventListener('input', () => { landmarks = path.value; });
    box.appendChild(el('label', { class: 'gf-stitch-row' }, [el('span', { text: tr('skin.landmarks') }), path]));
    box.appendChild(lookSelect(lookId || catalog.def, (v) => { lookId = v; }));
    const go = el('button', { text: tr('skin.create'), 'data-skin': 'create' });
    go.addEventListener('click', async () => {
      const look = catalog.looks.find((l) => l.id === (lookId || catalog.def));
      if (!look) { api.toast(tr('skin.no_look', { look: lookId || catalog.def })); return; }
      go.disabled = true;
      try {
        const r = await api.call('skin.landmarks', { store: api.option('store'), game: api.skin.game(), landmarks: landmarks.trim() });
        selected = 0;
        commit({ look: copy(look), landmarks: r.landmarks, size: catalog.defaultSize, layers: [] });
        api.toast(tr('skin.created'));
      } catch (e) {
        api.toast(tr('skin.failed', { error: e.message || e }));
      } finally { go.disabled = false; }
    });
    box.appendChild(el('div', { class: 'gf-wear-controls' }, [go]));
  }

  function lookUi(spec) {
    const show = el('input', { type: 'checkbox', 'data-skin': 'show' });
    show.checked = api.skin.shown();
    show.addEventListener('change', () => api.skin.show(show.checked));
    box.appendChild(el('label', { class: 'gf-stitch-row' }, [show, el('span', { text: tr('skin.show') })]));
    box.appendChild(lookSelect(spec.look.id, (v) => {
      const look = catalog.looks.find((l) => l.id === v);
      if (look) edit((s) => { s.look = copy(look); });
    }));
    const sizes = SIZES.map((n) => {
      const b = el('button', { text: String(n), 'data-skin': `size-${n}`, class: spec.size === n ? 'on' : '' });
      b.addEventListener('click', () => edit((s) => { s.size = n; }));
      return b;
    });
    box.appendChild(el('div', { class: 'gf-wear-controls' }, [el('span', { text: tr('skin.export_size') }), ...sizes]));
  }

  function layersUi(spec) {
    box.appendChild(el('div', { class: 'gf-body-head', text: tr('skin.layers') }));
    spec.layers.forEach((l, i) => {
      const row = el('div', { class: `gf-skin-row${i === selected ? ' sel' : ''}`, 'data-skin': `layer-${i}`,
        text: tr('skin.layer_row', { name: l.name, kind: tr(`skin.kind.${l.kind}`), style: tr(`skin.style.${l.style}`) }) });
      row.addEventListener('click', () => { selected = i; render(); });
      box.appendChild(row);
    });
    const adds = catalog.kinds.map((k) => {
      const sel = el('select', { 'data-skin': `add-${k.kind}` });
      sel.appendChild(el('option', { value: '', text: tr(`skin.add.${k.kind}`) }));
      for (const s of k.styles) sel.appendChild(el('option', { value: s.style, text: tr(`skin.style.${s.style}`) }));
      sel.addEventListener('change', () => {
        const style = sel.value;
        sel.value = '';
        if (!style) return;
        edit((s) => { s.layers.push(newLayer(s, k.kind, style)); selected = s.layers.length - 1; });
      });
      return sel;
    });
    const preset = el('select', { 'data-skin': 'add-preset' });
    preset.appendChild(el('option', { value: '', text: tr('skin.add_preset') }));
    for (const p of catalog.presets) preset.appendChild(el('option', { value: p.name, text: tr(`skin.preset.${p.name}`) }));
    preset.addEventListener('change', () => {
      const p = catalog.presets.find((x) => x.name === preset.value);
      preset.value = '';
      if (!p) return;
      edit((s) => {
        for (const l of copy(p.layers)) { l.name = uniqueName(s, l.name); s.layers.push(l); }
      });
    });
    box.appendChild(el('div', { class: 'gf-wear-controls' }, [...adds, preset]));
    if (spec.layers[selected]) layerEditor(spec, selected);
  }

  function range(label, value, key, onCommit) {
    const input = el('input', { type: 'range', min: 0, max: 1, step: 0.01, 'data-skin': key });
    input.value = value;
    const out = el('span', { text: Number(value).toFixed(2) });
    input.addEventListener('input', () => { out.textContent = Number(input.value).toFixed(2); });
    input.addEventListener('change', () => onCommit(Number(input.value)));
    return el('label', { class: 'gf-stitch-row' }, [el('span', { text: label }), input, out]);
  }

  function check(label, title, value, key, onCommit) {
    const input = el('input', { type: 'checkbox', 'data-skin': key });
    input.checked = value;
    input.addEventListener('change', () => onCommit(input.checked));
    return el('label', { title }, [input, el('span', { text: label })]);
  }

  function layerEditor(spec, i) {
    const l = spec.layers[i];
    const style = styleOf(l.kind, l.style);
    const set = (f) => edit((s) => f(s.layers[i]));
    box.appendChild(el('div', { class: 'gf-wear-controls' }, [
      check(tr('skin.live'), tr('skin.live_title'), l.live !== false, 'live', (v) => set((x) => { if (v) delete x.live; else x.live = false; })),
      check(tr('skin.procedural'), tr('skin.procedural_title'), l.procedural !== false, 'procedural', (v) => set((x) => { if (v) delete x.procedural; else x.procedural = false; })),
    ]));
    box.appendChild(range(tr('skin.amount'), l.amount, 'amount', (v) => set((x) => { x.amount = v; })));
    if (style?.variant) box.appendChild(range(tr(`skin.variant.${style.variant.name}`), l.variant || 0, 'variant', (v) => set((x) => { x.variant = v; })));
    const colour = el('input', { type: 'color', 'data-skin': 'colour' });
    colour.value = hex(l.colour || style?.colour || [0.5, 0.5, 0.5]);
    colour.addEventListener('change', () => set((x) => { x.colour = unhex(colour.value); }));
    const parts = [el('span', { text: tr('skin.colour') }), colour];
    if (l.colour) {
      const reset = el('button', { text: tr('skin.colour_reset'), class: 'small', 'data-skin': 'colour-reset' });
      reset.addEventListener('click', () => set((x) => { delete x.colour; }));
      parts.push(reset);
    }
    const seed = el('input', { type: 'number', min: 0, max: 999999, step: 1, class: 'gf-wear-layer', 'data-skin': 'seed' });
    seed.value = l.seed || 0;
    seed.addEventListener('change', () => {
      const v = Math.round(Number(seed.value));
      if (Number.isFinite(v) && v >= 0 && v <= 999999) set((x) => { x.seed = v; });
      else seed.value = l.seed || 0;
    });
    parts.push(el('span', { text: tr('skin.seed') }), seed);
    box.appendChild(el('div', { class: 'gf-wear-controls' }, parts));
    const marks = l.marks || [];
    const strokes = marks.filter(isStroke).length, stamps = marks.filter(isStamp).length;
    box.appendChild(el('div', { class: 'gf-body-note', text: tr('skin.authored', { strokes, stamps }) }));
    const button = (key, text, enabled, f) => {
      const b = el('button', { text, 'data-skin': key });
      b.disabled = !enabled;
      b.addEventListener('click', f);
      return b;
    };
    const keep = (pred) => set((x) => { x.marks = (x.marks || []).filter(pred); if (!x.marks.length) delete x.marks; });
    const move = (d) => {
      const j = i + d;
      if (j < 0 || j >= spec.layers.length) return;
      selected = j;
      edit((s) => { [s.layers[i], s.layers[j]] = [s.layers[j], s.layers[i]]; });
    };
    box.appendChild(el('div', { class: 'gf-wear-controls' }, [
      button('clear-strokes', tr('skin.clear_strokes'), strokes > 0, () => keep((m) => !isStroke(m))),
      button('clear-stamps', tr('skin.clear_stamps'), stamps > 0, () => keep((m) => !isStamp(m))),
      button('up', tr('skin.up'), i > 0, () => move(-1)),
      button('down', tr('skin.down'), i < spec.layers.length - 1, () => move(1)),
      button('remove', tr('skin.remove'), true, () => edit((s) => { s.layers.splice(i, 1); })),
    ]));
  }

  const problems = el('div', { 'data-skin': 'problems' });
  let status = null;
  let shown = undefined;

  function showStatus() {
    const next = statusLine();
    if (status && status.parentNode === box) box.replaceChild(next, status);
    status = next;
    problems.innerHTML = '';
    for (const p of api.skin.status().problems || []) problems.appendChild(el('div', { class: 'gf-skin-problem', text: p }));
  }

  function render() {
    const active = document.activeElement;
    const focused = active && box.contains(active) ? active.dataset.skin : null;
    box.innerHTML = '';
    status = null;
    try { build(); } finally {
      const again = focused && box.querySelector(`[data-skin="${focused}"]`);
      if (again && !again.disabled) again.focus();
    }
  }

  function build() {
    if (loadError) { box.appendChild(el('div', { class: 'gf-body-note', text: tr('skin.failed', { error: loadError }) })); return; }
    if (!catalog) { box.appendChild(el('div', { class: 'gf-body-note', text: tr('skin.updating') })); return; }
    shown = JSON.stringify(api.skin.get());
    const spec = norm(api.skin.get());
    if (!spec) { createUi(); return; }
    selected = Math.min(selected, Math.max(spec.layers.length - 1, 0));
    showStatus();
    box.appendChild(status);
    if (spec.photo) {
      box.appendChild(el('div', { class: 'gf-body-note', 'data-skin': 'photo', text: spec.photo.confidence ? tr('skin.photo_base_blend') : tr('skin.photo_base') }));
    }
    lookUi(spec);
    layersUi(spec);
    box.appendChild(el('div', { class: 'gf-body-note', text: tr('skin.paint_in_studio') }));
    box.appendChild(problems);
  }

  api.skin.onChange(() => {
    if (catalog && JSON.stringify(api.skin.get()) === shown) { if (status) showStatus(); }
    else render();
  });
  Promise.all([api.call('skin.models', {}), api.call('skin.layers', {})]).then(([m, l]) => {
    catalog = { looks: m.looks, def: m.default, kinds: l.kinds, presets: l.presets, defaultSize: l.default_size };
    render();
  }, (e) => { loadError = e.message || String(e); render(); });
  render();
}

window.GF.registerPanel({ id: 'skin', title: 'Skin', order: 35, mount });
