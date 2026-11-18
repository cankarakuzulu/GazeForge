import { tr } from '../i18n.js';

function el(tag, attrs, children) {
  const e = document.createElement(tag);
  Object.entries(attrs || {}).forEach(([k, v]) => {
    if (k === 'text') e.textContent = v;
    else e.setAttribute(k, v);
  });
  (children || []).forEach((c) => e.appendChild(c));
  return e;
}

function toLinear(c) {
  return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

function toHex(lin) {
  const srgb = (c) => (c <= 0.0031308 ? 12.92 * c : 1.055 * Math.pow(c, 1 / 2.4) - 0.055);
  return `#${lin.map((c) => Math.round(Math.max(0, Math.min(1, srgb(c))) * 255).toString(16).padStart(2, '0')).join('')}`;
}

function weight(body, id) {
  return (id && body.weights && Number(body.weights[id])) || 0;
}

function pairValue(body, p) {
  return weight(body, p.incr) - weight(body, p.decr);
}

function put(map, key, v) {
  if (v === 0) delete map[key];
  else map[key] = v;
}

function tidy(body) {
  for (const f of ['weights', 'compounds']) if (body[f] && !Object.keys(body[f]).length) delete body[f];
  return body;
}

function withPair(body, p, v) {
  const next = JSON.parse(JSON.stringify(body));
  next.weights = next.weights || {};
  if (p.incr) put(next.weights, p.incr, Math.max(v, 0));
  if (p.decr) put(next.weights, p.decr, Math.max(-v, 0));
  return tidy(next);
}

function withCompound(body, name, v) {
  const next = JSON.parse(JSON.stringify(body));
  next.compounds = next.compounds || {};
  put(next.compounds, name, v);
  return tidy(next);
}

const GROOM_SHOWN = [['strands', 1, 100, 0], ['length_m', 100, 0.5, 1], ['sides_m', 100, 0.1, 1], ['fade_m', 100, 0.1, 1], ['lift', 1, 0.01, 2], ['forehead', 1, 0.01, 2], ['fringe_m', 100, 0.5, 1], ['frame_m', 100, 0.5, 1], ['highlights', 1, 0.01, 2], ['droop', 1, 0.01, 2], ['clumps', 1, 5, 0], ['clump', 1, 0.01, 2], ['curl_radius_m', 1000, 0.1, 1], ['curl_turns_per_m', 1, 0.5, 1], ['frizz_m', 1000, 0.1, 1], ['seed', 1, 1, 0]];

function mount(root, api) {
  let key = '';
  let pairs = [];
  let compounds = [];
  let genitals = [];
  let physics = [];
  let inflateRange = { lo: -20, hi: 40 };
  let storeWear = [];
  let categories = [];
  let fabrics = [];
  let fabricKey = '';
  let wearKey = '';
  const catName = (c) => tr(`wearable.category.${c}`, null, c);
  const rows = new Map();
  const note = el('div', { class: 'gf-body-note' });
  const filter = el('input', { type: 'text', class: 'wide', placeholder: tr('body.filter') });
  const compoundBox = el('div', { class: 'gf-body-compounds' });
  const familyBox = el('div', { class: 'gf-body-families' });
  const reset = el('button', { type: 'button', text: tr('body.reset') });
  const genitalsPick = el('select', { 'data-body': 'genitals' });
  const genitalsRow = el('label', { class: 'gf-stitch-row' }, [el('span', { text: tr('body.genitals') }), genitalsPick]);
  const wearList = el('div', { class: 'gf-body-wear' });
  const wearAdd = el('select', { 'data-body': 'wear-add', 'aria-label': tr('body.wear_add') });
  const wearFind = el('input', { type: 'search', 'data-body': 'wear-find', placeholder: tr('body.wear_find'), 'aria-label': tr('body.wear_find') });
  let freeWear = [];
  wearFind.addEventListener('input', () => fillAdd());
  let groomSchema = null;
  let lastGroom = null;
  const groomInputs = new Map();
  const groomOn = el('input', { type: 'checkbox', 'data-body': 'groom', title: tr('body.groom_on_tip') });
  const groomBox = el('div', { class: 'gf-body-groom' });
  const GARMENT_COLOURS = { headscarf: '#7a2430', shawl: '#5b4a3c', apron: '#c9c2ae', strap: '#5a3a22' };
  const garment = { kind: 'headscarf', colour: GARMENT_COLOURS.headscarf, name: '', tie: 'chin', ears: 'over', tail: 1, front_mm: 10, knot: 'knot', back: 1, front: 1, bib: false, length: 1, width: 1, flare_deg: 6, route: 'left', width_mm: 30, hip: 1, busy: false };
  const garmentOpen = el('button', { type: 'button', 'data-body': 'garment-open', text: tr('garment.open'), title: tr('garment.open_tip') });
  const garmentBox = el('div', { class: 'gf-fabric-form', 'data-body': 'garment-form', role: 'group', 'aria-label': tr('garment.title') });
  garmentBox.hidden = true;
  garmentOpen.addEventListener('click', () => { garmentBox.hidden = !garmentBox.hidden; if (!garmentBox.hidden) buildGarment(); });

  function garmentInput() {
    const g = garment;
    const input = { kind: g.kind, colour: g.colour };
    if (g.kind === 'headscarf') Object.assign(input, { tie: g.tie, ears: g.ears, tail: Number(g.tail), front_mm: Number(g.front_mm) });
    else if (g.kind === 'shawl') Object.assign(input, { knot: g.knot, back: Number(g.back), front: Number(g.front) });
    else if (g.kind === 'strap') Object.assign(input, { route: g.route, width_mm: Number(g.width_mm), hip: Number(g.hip) });
    else Object.assign(input, { bib: g.bib ? 'on' : 'off', length: Number(g.length), width: Number(g.width), flare_deg: Number(g.flare_deg) });
    if (String(g.name).trim()) input.name = String(g.name).trim();
    return input;
  }

  function buildGarment(status) {
    const g = garment;
    const row = (label, input, tip) => el('label', { title: tip || '' }, [el('span', { text: label }), input]);
    const pick = (key, values, label) => {
      const s = el('select', { 'data-garment-field': key });
      s.replaceChildren(...values.map((v) => el('option', { value: v, text: label(v) })));
      s.value = g[key];
      s.disabled = g.busy;
      s.addEventListener('change', () => {
        if (key === 'kind' && g.colour === GARMENT_COLOURS[g.kind]) g.colour = GARMENT_COLOURS[s.value];
        g[key] = s.value;
        if (key === 'kind') buildGarment();
      });
      return s;
    };
    const num = (key, min, max, step) => {
      const i = el('input', { type: 'number', min: String(min), max: String(max), step: String(step), class: 'gf-wear-layer', 'data-garment-field': key });
      i.value = String(g[key]);
      i.disabled = g.busy;
      i.addEventListener('change', () => {
        const v = Number(i.value);
        if (i.value.trim() !== '' && Number.isFinite(v) && v >= min && v <= max) g[key] = v;
        else i.value = String(g[key]);
      });
      return i;
    };
    const fields = [row(tr('garment.kind'), pick('kind', ['headscarf', 'shawl', 'apron', 'strap'], (v) => tr(`garment.kind.${v}`)), tr('garment.kind_tip'))];
    if (g.kind === 'headscarf') {
      fields.push(row(tr('garment.tie'), pick('tie', ['chin', 'nape'], (v) => tr(`garment.tie.${v}`)), tr('garment.tie_tip')),
        row(tr('garment.ears'), pick('ears', ['over', 'behind'], (v) => tr(`garment.ears.${v}`)), tr('garment.ears_tip')),
        row(tr('garment.tail'), num('tail', 0, 2.5, 0.05), tr('garment.tail_tip')),
        row(tr('garment.front_mm'), num('front_mm', 0, 40, 1), tr('garment.front_mm_tip')));
    } else if (g.kind === 'shawl') {
      fields.push(row(tr('garment.knot'), pick('knot', ['knot', 'cross'], (v) => tr(`garment.knot.${v}`)), tr('garment.knot_tip')),
        row(tr('garment.back'), num('back', 0.3, 2, 0.05), tr('garment.back_tip')),
        row(tr('garment.front'), num('front', 0.2, 2.5, 0.05), tr('garment.front_tip')));
    } else if (g.kind === 'strap') {
      fields.push(row(tr('garment.route'), pick('route', ['left', 'right', 'both', 'belt'], (v) => tr(`garment.route.${v}`)), tr('garment.route_tip')),
        row(tr('garment.width_mm'), num('width_mm', 10, 80, 1), tr('garment.width_mm_tip')),
        row(tr('garment.hip'), num('hip', 0.5, 1.6, 0.05), tr('garment.hip_tip')));
    } else {
      const bib = el('input', { type: 'checkbox', 'data-garment-field': 'bib' });
      bib.checked = g.bib;
      bib.disabled = g.busy;
      bib.addEventListener('change', () => { g.bib = bib.checked; });
      fields.push(row(tr('garment.bib'), bib, tr('garment.bib_tip')),
        row(tr('garment.length'), num('length', 0.3, 1.6, 0.05), tr('garment.length_tip')),
        row(tr('garment.width'), num('width', 0.4, 2, 0.05), tr('garment.width_tip')),
        row(tr('garment.flare_deg'), num('flare_deg', 0, 25, 1), tr('garment.flare_deg_tip')));
    }
    const colour = el('input', { type: 'color', 'data-garment-field': 'colour' });
    colour.value = g.colour;
    colour.disabled = g.busy;
    colour.addEventListener('change', () => { g.colour = colour.value; });
    const name = el('input', { type: 'text', 'data-garment-field': 'name', placeholder: tr(`garment.kind.${g.kind}`) });
    name.value = g.name;
    name.disabled = g.busy;
    name.addEventListener('input', () => { g.name = name.value; });
    fields.push(row(tr('garment.colour'), colour), row(tr('garment.name'), name));
    const go = el('button', { type: 'button', 'data-garment-make': '1', text: tr('garment.make'), title: tr('garment.make_tip') });
    go.disabled = g.busy;
    go.addEventListener('click', () => makeGarment());
    const bar = el('div', { class: 'wz-progress', 'data-garment-progress': '1' }, [el('div', { class: 'bar busy' }, [el('i')]), el('span', { class: 'msg' })]);
    bar.hidden = !g.busy;
    const note = el('div', { class: 'gf-body-note', role: 'status', 'data-garment-status': '1' });
    if (status) note.textContent = status;
    garmentBox.replaceChildren(el('div', { class: 'gf-body-head', text: tr('garment.title') }), el('div', { class: 'gf-wear-controls' }, fields), el('div', { class: 'gf-wear-controls' }, [go]), bar, note);
  }

  function garmentProgress(p, text) {
    const bar = garmentBox.querySelector('[data-garment-progress]');
    const note = garmentBox.querySelector('[data-garment-status]');
    if (bar) {
      const counted = p && p.total > 0;
      bar.hidden = false;
      bar.firstChild.classList.toggle('busy', !counted);
      bar.firstChild.firstChild.style.width = counted ? `${Math.round((100 * p.done) / p.total)}%` : '';
      bar.lastChild.textContent = p && p.stage === 'garment' ? tr(`garment.stage.${p.done}`) : '';
    }
    if (note && text) note.textContent = text;
  }

  async function makeGarment() {
    if (garment.busy) return;
    const input = garmentInput();
    garment.busy = true;
    buildGarment(tr('garment.starting'));
    try {
      const c = api.character();
      const values = { store: c.store, pack: c.pack, catalog: c.catalog, game: c.game };
      if (api.option('macro')) values.macro = api.option('macro');
      const run = await api.call('wizards.start', { wizard: 'make_garment', project: api.project ? api.project() : 'untitled', values });
      const save = { ...c, out: `${run.dir}/character.gfchar.json` };
      delete save.eyes;
      await api.call('designer.save', save);
      const state = await api.call('wizards.step', { run: run.run, step: 'make', input });
      const step = state.steps[0];
      if (!step.job) throw new Error(step.error && step.error.message ? step.error.message : 'wearable.make did not start');
      garmentProgress(null, tr('garment.making'));
      let j;
      for (;;) {
        await new Promise((r) => setTimeout(r, 400));
        j = await api.call('jobs.status', { id: step.job });
        garmentProgress(j.progress || null);
        if (['done', 'failed', 'cancelled'].includes(j.state)) break;
      }
      if (j.state !== 'done' || !j.result || j.result.ok !== true) {
        const e = (j.result && j.result.error && j.result.error.message) || (j.error && j.error.message) || j.error || j.state;
        throw new Error(String(e));
      }
      const made = j.result.result;
      const listed = await api.call('wearable.list', { store: c.store });
      storeWear = (listed && listed.wearables) || storeWear;
      categories = (listed && listed.categories) || categories;
      garment.busy = false;
      garmentBox.hidden = true;
      const b = api.body.get();
      if (b) apply(withWear(b, (list) => (list.some((x) => x.asset === made.wearable) ? list : [...list, { asset: made.wearable, hide_body: true }])), tr('body.wear_add_line', { name: wearName(made.wearable) }));
      if (api.toast) api.toast(tr('garment.made', { name: made.name }));
    } catch (e) {
      garment.busy = false;
      buildGarment(tr('garment.failed', { error: e && e.message ? e.message : e }));
    }
  }
  const content = el('div', {}, [
    genitalsRow,
    el('div', { class: 'gf-body-head', text: tr('body.wearables') }), wearList, wearFind, wearAdd, garmentOpen, garmentBox,
    el('div', { class: 'gf-body-head', text: tr('body.groom') }), el('label', { class: 'gf-stitch-row' }, [groomOn, el('span', { text: tr('body.groom_on') })]), groomBox,
    el('div', { class: 'gf-body-head', text: tr('body.compounds') }), compoundBox,
    el('div', { class: 'gf-body-head', text: tr('body.regional') }), filter, familyBox, reset,
  ]);
  root.appendChild(el('div', { class: 'gf-body' }, [note, content]));

  function apply(next, label) {
    const prev = api.body.get();
    if (JSON.stringify(prev) === JSON.stringify(next)) {
      sync();
      return;
    }
    api.body.set(next);
    api.pushUndo({ label, undo: () => { api.body.set(prev); sync(); }, redo: () => { api.body.set(next); sync(); } });
    sync();
  }

  function slider(rowKey, label, lo, hi, commit) {
    const input = el('input', { type: 'range', min: lo, max: hi, step: 0.01, value: 0 });
    const out = el('span', { text: '0' });
    input.addEventListener('input', () => { out.textContent = Number(input.value).toFixed(2); });
    input.addEventListener('change', () => commit(Number(input.value)));
    const row = el('label', { class: 'gf-stitch-row' }, [el('span', { text: label }), input, out]);
    rows.set(rowKey, { input, out, row, label });
    return row;
  }

  function build() {
    rows.clear();
    genitalsPick.replaceChildren(...['none', ...genitals].map((k) => el('option', { value: k, text: tr(`body.genitals.${k}`) })));
    genitalsRow.style.display = genitals.length ? '' : 'none';
    compoundBox.replaceChildren(...compounds.map((name) => {
      const label = tr(`body.compound.${name}`);
      return slider(`c:${name}`, label, -1, 1, (v) => {
        const b = api.body.get();
        if (b) apply(withCompound(b, name, v), `${label} ${v.toFixed(2)}`);
      });
    }));
    const families = [...new Set(pairs.map((p) => p.family))];
    familyBox.replaceChildren(...families.map((family) => {
      const details = el('details', { 'data-family': family }, [el('summary', { text: tr(`body.family.${family}`) })]);
      for (const p of pairs.filter((q) => q.family === family)) {
        const label = tr(`body.slider.${p.id}`);
        details.appendChild(slider(`p:${p.id}`, label, p.decr ? -1 : 0, p.incr ? 1 : 0, (v) => {
          const b = api.body.get();
          if (b) apply(withPair(b, p, v), `${label} ${v.toFixed(2)}`);
        }));
      }
      return details;
    }));
    buildGroom();
    applyFilter();
  }

  function applyFilter() {
    const needle = filter.value.trim().toLowerCase();
    for (const [k, r] of rows) {
      if (!k.startsWith('p:')) continue;
      r.row.style.display = !needle || r.label.toLowerCase().includes(needle) || k.slice(2).includes(needle) ? '' : 'none';
    }
    for (const d of familyBox.querySelectorAll('details')) {
      const shown = [...d.querySelectorAll('label')].some((l) => l.style.display !== 'none');
      d.style.display = shown ? '' : 'none';
      if (needle) d.open = shown;
    }
  }

  const moreOpen = new Set();

  function wearName(asset) {
    const w = storeWear.find((x) => x.wearable === asset);
    const short = asset.replace('sha256:', '').slice(0, 8);
    if (!w) return short;
    return storeWear.some((x) => x.name === w.name && x.wearable !== asset) ? `${w.name} (${short})` : w.name;
  }

  function withWear(body, edit) {
    const next = JSON.parse(JSON.stringify(body));
    next.wearables = edit(next.wearables || []);
    if (!next.wearables.length) delete next.wearables;
    return next;
  }

  function withGroom(body, key, value) {
    const next = JSON.parse(JSON.stringify(body));
    next.groom = { ...(next.groom || {}), [key]: value };
    return next;
  }

  function buildGroom() {
    groomInputs.clear();
    if (!groomSchema) {
      groomBox.replaceChildren();
      return;
    }
    const style = el('select', { 'data-groom': 'style', title: tr('body.groom_style_tip') });
    style.replaceChildren(el('option', { value: 'custom', text: tr('body.groom_style.custom') }), ...(groomSchema.styles || []).map((s) => el('option', { value: s.name, text: tr(`body.groom_style.${s.name}`) })));
    style.addEventListener('change', () => {
      const b = api.body.get();
      const s = (groomSchema.styles || []).find((x) => x.name === style.value);
      if (!b || !b.groom || !s) {
        sync();
        return;
      }
      const next = JSON.parse(JSON.stringify(b));
      if (!s.tie || s.tie === 'none') delete next.groom.tie;
      else next.groom.tie = s.tie;
      if (!s.direction || s.direction === 'part') delete next.groom.direction;
      else next.groom.direction = s.direction;
      if (!s.fringe || s.fringe === 'none') delete next.groom.fringe;
      else next.groom.fringe = s.fringe;
      for (const [k, v] of Object.entries(s.settings)) {
        const f = groomSchema.fields.find((x) => x.key === k);
        next.groom[k] = f && f.integer ? Math.round(v) : v;
      }
      apply(next, tr('body.groom_style_line', { style: tr(`body.groom_style.${s.name}`) }));
    });
    groomInputs.set('style', { input: style });
    const part = el('select', { 'data-groom': 'part' });
    part.replaceChildren(...groomSchema.parts.map((k) => el('option', { value: k, text: tr(`body.groom_part.${k}`) })));
    part.addEventListener('change', () => {
      const b = api.body.get();
      if (b && b.groom) apply(withGroom(b, 'part', part.value), tr('body.groom_set_line', { setting: tr('body.groom_part'), value: tr(`body.groom_part.${part.value}`) }));
    });
    groomInputs.set('part', { input: part });
    const tie = el('select', { 'data-groom': 'tie', title: tr('body.groom_tie_tip') });
    tie.replaceChildren(...(groomSchema.ties || ['none']).map((k) => el('option', { value: k, text: tr(`body.groom_tie.${k}`) })));
    tie.addEventListener('change', () => {
      const b = api.body.get();
      if (!b || !b.groom) return;
      const next = JSON.parse(JSON.stringify(b));
      if (tie.value === 'none') delete next.groom.tie;
      else next.groom.tie = tie.value;
      apply(next, tr('body.groom_set_line', { setting: tr('body.groom_tie'), value: tr(`body.groom_tie.${tie.value}`) }));
    });
    groomInputs.set('tie', { input: tie });
    const fringe = el('select', { 'data-groom': 'fringe', title: tr('body.groom_fringe_tip') });
    fringe.replaceChildren(...(groomSchema.fringes || ['none']).map((k) => el('option', { value: k, text: tr(`body.groom_fringe.${k}`) })));
    fringe.addEventListener('change', () => {
      const b = api.body.get();
      if (!b || !b.groom) return;
      const next = JSON.parse(JSON.stringify(b));
      if (fringe.value === 'none') delete next.groom.fringe;
      else next.groom.fringe = fringe.value;
      apply(next, tr('body.groom_set_line', { setting: tr('body.groom_fringe'), value: tr(`body.groom_fringe.${fringe.value}`) }));
    });
    groomInputs.set('fringe', { input: fringe });
    const direction = el('select', { 'data-groom': 'direction', title: tr('body.groom_direction_tip') });
    direction.replaceChildren(...(groomSchema.directions || ['part']).map((k) => el('option', { value: k, text: tr(`body.groom_direction.${k}`) })));
    direction.addEventListener('change', () => {
      const b = api.body.get();
      if (!b || !b.groom) return;
      const next = JSON.parse(JSON.stringify(b));
      if (direction.value === 'part') delete next.groom.direction;
      else next.groom.direction = direction.value;
      apply(next, tr('body.groom_set_line', { setting: tr('body.groom_direction'), value: tr(`body.groom_direction.${direction.value}`) }));
    });
    groomInputs.set('direction', { input: direction });
    const out = [el('label', { class: 'gf-stitch-row' }, [el('span', { text: tr('body.groom_style') }), style]), el('label', { class: 'gf-stitch-row' }, [el('span', { text: tr('body.groom_part') }), part]), el('label', { class: 'gf-stitch-row' }, [el('span', { text: tr('body.groom_tie') }), tie]), el('label', { class: 'gf-stitch-row' }, [el('span', { text: tr('body.groom_fringe') }), fringe]), el('label', { class: 'gf-stitch-row' }, [el('span', { text: tr('body.groom_direction') }), direction])];
    for (const [k, unit, step, decimals] of GROOM_SHOWN) {
      const f = groomSchema.fields.find((x) => x.key === k);
      if (!f) continue;
      const input = el('input', { type: 'number', min: String(f.lo * unit), max: String(f.hi * unit), step: String(step), class: 'gf-wear-layer', 'data-groom': k, title: tr(`body.groom.${k}_tip`) });
      input.addEventListener('change', () => {
        const b = api.body.get();
        const shown = Number(input.value);
        let v = shown / unit;
        v = f.integer ? Math.round(v) : Math.round(v * 1e6) / 1e6;
        if (!b || !b.groom || !Number.isFinite(shown) || v < f.lo || v > f.hi) {
          if (b && b.groom && api.toast) api.toast(tr('body.groom_range', { setting: tr(`body.groom.${k}`), lo: f.lo * unit, hi: f.hi * unit }));
          sync();
          return;
        }
        apply(withGroom(b, k, v), tr('body.groom_set_line', { setting: tr(`body.groom.${k}`), value: input.value }));
      });
      groomInputs.set(k, { input, unit, decimals, f });
      out.push(el('label', { class: 'gf-stitch-row' }, [el('span', { text: tr(`body.groom.${k}`) }), input]));
    }
    for (const [key, label, tip] of [['colour', tr('body.groom_colour'), tr('body.groom_colour_tip')], ['tip_colour', tr('body.groom_tip_colour'), tr('body.groom_tip_colour_tip')], ['highlight_colour', tr('body.groom_highlight_colour'), tr('body.groom_highlight_colour_tip')]]) {
      const colour = el('input', { type: 'color', 'data-groom': key, title: tip });
      colour.addEventListener('change', () => {
        const b = api.body.get();
        if (b && b.groom) apply(withGroom(b, key, colour.value), tr('body.groom_set_line', { setting: label, value: colour.value }));
      });
      groomInputs.set(key, { input: colour });
      out.push(el('label', { class: 'gf-stitch-row' }, [el('span', { text: label }), colour]));
    }
    const cards = el('button', { type: 'button', 'data-groom': 'cards', text: tr('body.groom_cards'), title: tr('body.groom_cards_tip') });
    cards.addEventListener('click', () => {
      api.tasks.open('groom_cards').catch((e) => { note.textContent = tr('body.groom_cards_failed', { error: e && e.message ? e.message : e }); });
    });
    out.push(cards);
    groomBox.replaceChildren(...out);
  }

  function styleOf(g) {
    const value = (k) => (typeof g[k] === 'number' ? g[k] : (groomSchema.fields.find((f) => f.key === k) || {}).default);
    const hit = (groomSchema.styles || []).find((s) => (s.tie || 'none') === (g.tie || 'none') && (s.direction || 'part') === (g.direction || 'part') && (s.fringe || 'none') === (g.fringe || 'none') && Object.entries(s.settings).every(([k, v]) => Math.abs((value(k) ?? NaN) - v) < 1e-9));
    return hit ? hit.name : 'custom';
  }

  function syncGroom(body) {
    const g = body.groom;
    groomOn.checked = !!g;
    groomOn.disabled = !groomSchema;
    groomBox.style.display = g ? '' : 'none';
    if (!g) return;
    for (const [k, r] of groomInputs) {
      if (k === 'style') r.input.value = styleOf(g);
      else if (k === 'part') r.input.value = g.part || 'centre';
      else if (k === 'tie') r.input.value = g.tie || 'none';
      else if (k === 'direction') r.input.value = g.direction || 'part';
      else if (k === 'fringe') r.input.value = g.fringe || 'none';
      else if (k === 'colour' || k === 'tip_colour' || k === 'highlight_colour') {
        const hex = (v) => (/^#[0-9a-f]{6}$/i.test(v || '') ? v.toLowerCase() : null);
        const root = hex(g.colour) || '#3b2416';
        r.input.value = k === 'colour' ? root : hex(g[k]) || (k === 'tip_colour' ? root : (groomSchema.highlight_default || '#b8925a'));
      }
      else r.input.value = String(Number(((typeof g[k] === 'number' ? g[k] : r.f.default) * r.unit).toFixed(r.decimals)));
    }
  }

  const lookOpen = new Set();
  const drafts = new Map();

  function fabricName(f) {
    const short = f.fabric.replace('sha256:', '').slice(0, 8);
    return fabrics.some((x) => x.name === f.name && x.fabric !== f.fabric) ? `${f.name} (${short})` : f.name;
  }

  async function loadFabrics(store) {
    try {
      const r = await api.call('fabric.list', { store });
      fabrics = (r && r.fabrics) || [];
    } catch (e) {
      fabrics = [];
    }
    fabricKey = store;
  }

  function withMaterial(b, asset, edit) {
    return withWear(b, (list) => list.map((x) => {
      if (x.asset !== asset) return x;
      const next = { ...x };
      const m = edit(JSON.parse(JSON.stringify(x.material || {})));
      if (m.fabric && !m.fabric.asset) delete m.fabric;
      if (Object.keys(m).length) next.material = m;
      else delete next.material;
      return next;
    }));
  }

  function setMaterial(asset, edit, line) {
    const b = api.body.get();
    if (b) apply(withMaterial(b, asset, edit), line);
  }

  function numberField(attrs, value, commit) {
    const input = el('input', { type: 'number', class: 'gf-wear-layer', ...attrs });
    input.value = value === undefined || value === null ? '' : String(value);
    input.addEventListener('change', () => {
      const text = input.value.trim();
      const v = Number(text);
      const lo = Number(attrs.min), hi = Number(attrs.max);
      if (text === '') commit(null);
      else if (Number.isFinite(v) && v >= lo && v <= hi) commit(v);
      else input.value = value === undefined || value === null ? '' : String(value);
    });
    return input;
  }

  function fabricForm(asset) {
    const d = drafts.get(asset) || { name: '', kind: 'plain', colour: '#7a6a58', two: false, colour2: '#d8d0c0', pattern: 'none', pattern_mm: 10, patches: 0, wear: 0, dirt: 0, seed: 1, tile_mm: 100, thread_mm: '', size: 512 };
    drafts.set(asset, d);
    const field = (key, input, label, tip) => {
      input.addEventListener('input', () => { d[key] = input.type === 'checkbox' ? input.checked : input.value; });
      input.addEventListener('change', () => { d[key] = input.type === 'checkbox' ? input.checked : input.value; });
      return el('label', { title: tip || '' }, [el('span', { text: label }), input]);
    };
    const pick = (key, values, label) => {
      const s = el('select', { 'data-fabric-field': key });
      s.replaceChildren(...values.map((v) => el('option', { value: String(v), text: label ? label(v) : String(v) })));
      s.value = String(d[key]);
      return s;
    };
    const num = (key, min, max, step) => {
      const i = el('input', { type: 'number', min: String(min), max: String(max), step: String(step), class: 'gf-wear-layer', 'data-fabric-field': key });
      i.value = String(d[key]);
      return i;
    };
    const colour = (key) => { const i = el('input', { type: 'color', 'data-fabric-field': key }); i.value = d[key]; return i; };
    const name = el('input', { type: 'text', 'data-fabric-field': 'name', placeholder: tr('fabric.name_placeholder') });
    name.value = d.name;
    const two = el('input', { type: 'checkbox', 'data-fabric-field': 'two' });
    two.checked = d.two;
    const status = el('div', { class: 'gf-body-note', role: 'status' });
    const go = el('button', { type: 'button', 'data-fabric-make': asset, text: tr('fabric.make') });
    const cancel = el('button', { type: 'button', class: 'small', text: tr('fabric.cancel') });
    const box = el('div', { class: 'gf-fabric-form', 'data-fabric-form': asset, role: 'group', 'aria-label': tr('fabric.title') }, [
      el('div', { class: 'gf-body-head', text: tr('fabric.title') }),
      el('div', { class: 'gf-wear-controls' }, [
        field('name', name, tr('fabric.name')),
        field('kind', pick('kind', ['plain', 'twill', 'denim', 'knit', 'felt', 'linen', 'canvas', 'leather'], (v) => tr(`fabric.kind.${v}`)), tr('fabric.kind'), tr('fabric.kind_tip')),
        field('colour', colour('colour'), tr('fabric.colour')),
        field('two', two, tr('fabric.colour2_on'), tr('fabric.colour2_tip')),
        field('colour2', colour('colour2'), tr('fabric.colour2')),
        field('pattern', pick('pattern', ['none', 'stripes', 'checks', 'plaid', 'camo'], (v) => tr(`fabric.pattern.${v}`)), tr('fabric.pattern'), tr('fabric.pattern_tip')),
        field('pattern_mm', num('pattern_mm', 1, 1000, 1), tr('fabric.pattern_mm'), tr('fabric.pattern_mm_tip')),
        field('patches', num('patches', 0, 12, 1), tr('fabric.patches'), tr('fabric.patches_tip')),
        field('wear', num('wear', 0, 1, 0.05), tr('fabric.wear')),
        field('dirt', num('dirt', 0, 1, 0.05), tr('fabric.dirt')),
        field('tile_mm', num('tile_mm', 10, 1000, 5), tr('fabric.tile_mm'), tr('fabric.tile_mm_tip')),
        field('thread_mm', (() => { const i = num('thread_mm', 0.3, 20, 0.1); i.placeholder = tr('fabric.thread_default'); return i; })(), tr('fabric.thread_mm'), tr('fabric.thread_mm_tip')),
        field('seed', num('seed', 0, 1e9, 1), tr('fabric.seed')),
        field('size', pick('size', [256, 512, 1024, 2048]), tr('fabric.size'), tr('fabric.size_tip')),
      ]),
      el('div', { class: 'gf-wear-controls' }, [go, cancel]),
      status,
    ]);
    cancel.addEventListener('click', () => { drafts.delete(asset); formOpen.delete(asset); syncWear(api.body.get()); });
    go.addEventListener('click', async () => {
      const store = api.character().store;
      const lin = (h) => [1, 3, 5].map((i) => toLinear(parseInt(h.slice(i, i + 2), 16) / 255));
      const input = { store, kind: d.kind, colour: lin(d.colour), pattern: d.pattern, pattern_mm: Number(d.pattern_mm), patches: Number(d.patches), wear: Number(d.wear), dirt: Number(d.dirt), seed: Number(d.seed), tile_mm: Number(d.tile_mm), size: Number(d.size) };
      if (d.two) input.colour2 = lin(d.colour2);
      if (String(d.thread_mm).trim() !== '') input.thread_mm = Number(d.thread_mm);
      if (String(d.name).trim()) input.name = String(d.name).trim();
      go.disabled = true;
      status.textContent = tr('fabric.making');
      try {
        const r = await api.call('fabric.make', input);
        await loadFabrics(store);
        drafts.delete(asset);
        formOpen.delete(asset);
        setMaterial(asset, (x) => { x.fabric = { ...(x.fabric || {}), asset: r.fabric }; return x; }, tr('body.wear_fabric_line', { name: wearName(asset), fabric: r.name }));
        if (api.toast) api.toast(tr('fabric.made', { name: r.name, mm: r.thread_mm }));
      } catch (e) {
        go.disabled = false;
        status.textContent = tr('fabric.failed', { error: e && e.message ? e.message : e });
      }
    });
    return box;
  }

  const formOpen = new Set();

  function materialBox(w) {
    const m = w.material || {};
    const name = wearName(w.asset);
    const part = (storeWear.find((x) => x.wearable === w.asset) || {}).face_part;
    const hairPart = part === 'eyebrows' || part === 'eyelashes';
    const tint = el('input', { type: 'color', 'data-wear-tint': w.asset, title: tr(hairPart ? 'body.wear_colour_tip' : 'body.wear_tint_tip'), 'aria-label': tr(hairPart ? 'body.wear_colour' : 'body.wear_tint') });
    tint.value = toHex(m.tint || (hairPart && api.wearLooks && api.wearLooks.autoColour ? api.wearLooks.autoColour(w.asset) : null) || [1, 1, 1]);
    tint.addEventListener('change', () => {
      const t = [1, 3, 5].map((i) => Math.round(toLinear(parseInt(tint.value.slice(i, i + 2), 16) / 255) * 1e4) / 1e4);
      setMaterial(w.asset, (x) => { if (t.every((v) => v === 1)) delete x.tint; else x.tint = t; return x; }, tr('body.wear_tint_line', { name, colour: tint.value }));
    });
    const tintReset = el('button', { type: 'button', class: 'small', 'data-wear-tint-reset': w.asset, text: tr(hairPart ? 'body.wear_colour_auto' : 'body.wear_tint_reset') });
    tintReset.disabled = !m.tint;
    tintReset.addEventListener('click', () => setMaterial(w.asset, (x) => { delete x.tint; return x; }, tr('body.wear_tint_reset_line', { name })));
    const fabric = el('select', { 'data-wear-fabric': w.asset, title: tr('body.wear_fabric_tip') });
    fabric.replaceChildren(el('option', { value: '', text: tr('body.wear_fabric_none') }), ...fabrics.map((f) => el('option', { value: f.fabric, text: fabricName(f) })));
    if (m.fabric && !fabrics.some((f) => f.fabric === m.fabric.asset)) fabric.appendChild(el('option', { value: m.fabric.asset, text: m.fabric.asset.replace('sha256:', '').slice(0, 8) }));
    fabric.value = m.fabric ? m.fabric.asset : '';
    fabric.addEventListener('change', () => {
      const label = fabric.options[fabric.selectedIndex].text;
      setMaterial(w.asset, (x) => { if (!fabric.value) delete x.fabric; else x.fabric = { ...(x.fabric || {}), asset: fabric.value }; return x; }, fabric.value ? tr('body.wear_fabric_line', { name, fabric: label }) : tr('body.wear_fabric_off_line', { name }));
    });
    const mode = el('select', { 'data-wear-fabric-mode': w.asset, title: tr('body.wear_fabric_mode_tip') });
    mode.replaceChildren(...['replace', 'multiply'].map((k) => el('option', { value: k, text: tr(`body.wear_fabric_mode.${k}`) })));
    mode.value = (m.fabric && m.fabric.mode) || 'replace';
    mode.disabled = !m.fabric;
    mode.addEventListener('change', () => setMaterial(w.asset, (x) => {
      if (x.fabric) { if (mode.value === 'replace') delete x.fabric.mode; else x.fabric.mode = mode.value; }
      return x;
    }, tr('body.wear_fabric_mode_line', { name, mode: tr(`body.wear_fabric_mode.${mode.value}`) })));
    const own = fabrics.find((f) => m.fabric && f.fabric === m.fabric.asset);
    const scale = numberField({ min: '0.01', max: '1000', step: '0.5', 'data-wear-fabric-scale': w.asset, title: tr('body.wear_fabric_scale_tip'), placeholder: own ? String(own.repeats_per_m) : '' },
      m.fabric ? m.fabric.scale : null, (v) => setMaterial(w.asset, (x) => {
        if (x.fabric) { if (v === null) delete x.fabric.scale; else x.fabric.scale = v; }
        return x;
      }, v === null ? tr('body.wear_fabric_scale_off_line', { name }) : tr('body.wear_fabric_scale_line', { name, scale: v })));
    scale.disabled = !m.fabric;
    const rough = numberField({ min: '0', max: '1', step: '0.05', 'data-wear-roughness': w.asset, title: tr('body.wear_roughness_tip'), placeholder: '0.85' },
      m.roughness, (v) => setMaterial(w.asset, (x) => { if (v === null) delete x.roughness; else x.roughness = v; return x; },
        v === null ? tr('body.wear_roughness_off_line', { name }) : tr('body.wear_roughness_line', { name, value: v })));
    const make = el('button', { type: 'button', class: 'small', 'data-wear-fabric-new': w.asset, text: tr('body.wear_fabric_new') });
    make.addEventListener('click', () => { if (formOpen.has(w.asset)) formOpen.delete(w.asset); else formOpen.add(w.asset); syncWear(api.body.get()); });
    const set = !!(m.tint || m.fabric || typeof m.roughness === 'number');
    const box = el('details', { class: 'gf-wear-more', 'data-wear-look': w.asset }, [
      el('summary', { text: set ? tr('body.wear_material_set') : tr('body.wear_material') }),
      el('div', { class: 'gf-wear-controls' }, hairPart ? [el('label', {}, [el('span', { text: tr('body.wear_colour') }), tint]), tintReset] : [
        el('label', {}, [el('span', { text: tr('body.wear_tint') }), tint]), tintReset,
        el('label', {}, [el('span', { text: tr('body.wear_fabric') }), fabric]), make,
        el('label', {}, [el('span', { text: tr('body.wear_fabric_mode') }), mode]),
        el('label', {}, [el('span', { text: tr('body.wear_fabric_scale') }), scale]),
        el('label', {}, [el('span', { text: tr('body.wear_roughness') }), rough]),
      ]),
      ...(formOpen.has(w.asset) ? [fabricForm(w.asset)] : []),
    ]);
    box.open = lookOpen.has(w.asset) || formOpen.has(w.asset);
    box.addEventListener('toggle', () => { if (box.open) lookOpen.add(w.asset); else lookOpen.delete(w.asset); });
    return box;
  }

  function lookError(asset, box) {
    const e = api.wearLooks ? api.wearLooks.error(asset) : null;
    const div = box || el('div', { class: 'gf-wear-error', role: 'alert', 'data-wear-look-error': asset });
    div.textContent = e ? tr('body.wear_look_failed', { error: e }) : '';
    div.hidden = !e;
    return div;
  }

  if (api.wearLooks) {
    api.wearLooks.onChange((asset) => {
      for (const d of wearList.querySelectorAll('[data-wear-look-error]')) if (d.dataset.wearLookError === asset) lookError(asset, d);
    });
  }

  function syncWear(body) {
    const worn = body.wearables || [];
    wearList.replaceChildren(...(worn.length ? worn.map((w) => {
      const hide = el('input', { type: 'checkbox', 'data-wear-hide': w.asset, title: tr('body.wear_hide_tip') });
      hide.checked = w.hide_body !== false;
      hide.addEventListener('change', () => {
        const b = api.body.get();
        if (b) apply(withWear(b, (list) => list.map((x) => (x.asset === w.asset ? { ...x, hide_body: hide.checked } : x))), tr('body.wear_hide_line', { name: wearName(w.asset), state: hide.checked ? '✓' : '✗' }));
      });
      const kind = el('select', { 'data-wear-physics': w.asset, title: tr('body.wear_physics_tip') });
      kind.replaceChildren(...['none', ...physics].map((k) => el('option', { value: k, text: tr(`body.physics.${k}`) })));
      kind.value = w.physics || 'none';
      kind.addEventListener('change', () => {
        const b = api.body.get();
        if (b) {
          apply(withWear(b, (list) => list.map((x) => {
            if (x.asset !== w.asset) return x;
            const next = { ...x };
            if (kind.value === 'none') delete next.physics;
            else next.physics = kind.value;
            return next;
          })), tr('body.wear_physics_line', { name: wearName(w.asset), kind: tr(`body.physics.${kind.value}`) }));
        }
      });
      const z = (storeWear.find((x) => x.wearable === w.asset) || {}).z_depth ?? 50;
      const setLayer = (layer) => {
        const b = api.body.get();
        if (!b) return;
        apply(withWear(b, (list) => list.map((x) => {
          if (x.asset !== w.asset) return x;
          const next = { ...x };
          if (layer === null) delete next.layer;
          else next.layer = layer;
          return next;
        })), layer === null ? tr('body.wear_layer_off_line', { name: wearName(w.asset), z }) : tr('body.wear_layer_line', { name: wearName(w.asset), layer }));
      };
      const own = el('input', { type: 'checkbox', 'data-wear-layer-on': w.asset, title: tr('body.wear_layer_tip') });
      own.checked = typeof w.layer === 'number';
      own.addEventListener('change', () => setLayer(own.checked ? z : null));
      const layer = el('input', { type: 'number', min: '0', max: '1000', step: '0.5', class: 'gf-wear-layer', 'data-wear-layer': w.asset, title: tr('body.wear_layer_value_tip') });
      layer.value = String(own.checked ? w.layer : z);
      layer.disabled = !own.checked;
      layer.addEventListener('change', () => {
        const v = Number(layer.value);
        if (Number.isFinite(v) && v >= 0 && v <= 1000 && v !== w.layer) setLayer(v);
        else layer.value = String(w.layer);
      });
      const openingM = typeof w.opening_m === 'number' ? w.opening_m : 0.06;
      const opening = el('input', { type: 'number', min: '0', max: '20', step: '0.5', class: 'gf-wear-layer', 'data-wear-opening': w.asset, title: tr('body.wear_opening_tip') });
      opening.value = String(Math.round(openingM * 1000) / 10);
      opening.addEventListener('change', () => {
        const cm = Number(opening.value);
        const b = api.body.get();
        if (!b || !Number.isFinite(cm) || cm < 0 || cm > 20) { opening.value = String(Math.round(openingM * 1000) / 10); return; }
        const m = Math.round(cm * 10) / 1000;
        if (m === openingM) return;
        apply(withWear(b, (list) => list.map((x) => {
          if (x.asset !== w.asset) return x;
          const next = { ...x };
          if (m === 0.06) delete next.opening_m;
          else next.opening_m = m;
          return next;
        })), tr('body.wear_opening_line', { name: wearName(w.asset), cm: Math.round(m * 1000) / 10 }));
      });
      const kindDefault = (storeWear.find((x) => x.wearable === w.asset) || {}).transparent ? 0.5 : 1;
      const coarseNow = typeof w.coarse_power === 'number' ? w.coarse_power : kindDefault;
      const coarse = el('input', { type: 'number', min: '0.25', max: '1', step: '0.05', class: 'gf-wear-layer', 'data-wear-coarse': w.asset, title: tr('body.wear_coarse_tip') });
      coarse.value = String(coarseNow);
      coarse.addEventListener('change', () => {
        const p = Math.round(Number(coarse.value) * 100) / 100;
        const b = api.body.get();
        if (!b || !Number.isFinite(p) || p < 0.25 || p > 1) { coarse.value = String(coarseNow); return; }
        if (p === coarseNow) return;
        apply(withWear(b, (list) => list.map((x) => {
          if (x.asset !== w.asset) return x;
          const next = { ...x };
          if (p === kindDefault) delete next.coarse_power;
          else next.coarse_power = p;
          return next;
        })), tr('body.wear_coarse_line', { name: wearName(w.asset), value: p }));
      });
      const cards = !!(storeWear.find((x) => x.wearable === w.asset) || {}).transparent;
      const facePart = (storeWear.find((x) => x.wearable === w.asset) || {}).face_part;
      const mouth = facePart === 'teeth' || facePart === 'tongue';
      const inflateNow = typeof w.inflate_mm === 'number' ? w.inflate_mm : 0;
      const inflate = el('input', { type: 'number', min: String(inflateRange.lo), max: String(inflateRange.hi), step: '0.5', class: 'gf-wear-layer', 'data-wear-inflate': w.asset, title: tr('body.wear_inflate_tip') });
      inflate.value = String(inflateNow);
      inflate.addEventListener('change', () => {
        const mm = Math.round(Number(inflate.value) * 10) / 10;
        const b = api.body.get();
        if (!b || !Number.isFinite(mm) || mm < inflateRange.lo || mm > inflateRange.hi) { inflate.value = String(inflateNow); return; }
        if (mm === inflateNow) return;
        apply(withWear(b, (list) => list.map((x) => {
          if (x.asset !== w.asset) return x;
          const next = { ...x };
          if (mm === 0) delete next.inflate_mm;
          else next.inflate_mm = mm;
          return next;
        })), tr('body.wear_inflate_line', { name: wearName(w.asset), mm }));
      });
      const cap = el('input', { type: 'checkbox', 'data-wear-cap': w.asset, title: tr('body.wear_cap_tip') });
      cap.checked = w.scalp_cap !== false;
      cap.addEventListener('change', () => {
        const b = api.body.get();
        if (!b) return;
        apply(withWear(b, (list) => list.map((x) => {
          if (x.asset !== w.asset) return x;
          const next = { ...x };
          if (cap.checked) delete next.scalp_cap;
          else next.scalp_cap = false;
          return next;
        })), tr('body.wear_cap_line', { name: wearName(w.asset), state: cap.checked ? '✓' : '✗' }));
      });
      const strands = el('input', { type: 'checkbox', 'data-wear-strands': w.asset, title: tr('body.wear_strands_tip') });
      strands.checked = w.strands === true;
      strands.addEventListener('change', () => {
        const b = api.body.get();
        if (!b) return;
        apply(withWear(b, (list) => list.map((x) => {
          if (x.asset !== w.asset) return x;
          const next = { ...x };
          if (strands.checked) next.strands = true;
          else delete next.strands;
          return next;
        })), tr('body.wear_strands_line', { name: wearName(w.asset), state: strands.checked ? '✓' : '✗' }));
      });
      const hair = el('select', { 'data-wear-hair': w.asset, title: tr('body.wear_hair_tip') });
      hair.replaceChildren(...['tuck', 'hide'].map((k) => el('option', { value: k, text: tr(`body.wear_hair.${k}`) })));
      hair.value = w.hair === 'hide' ? 'hide' : 'tuck';
      hair.addEventListener('change', () => {
        const b = api.body.get();
        if (!b) return;
        apply(withWear(b, (list) => list.map((x) => {
          if (x.asset !== w.asset) return x;
          const next = { ...x };
          if (hair.value === 'hide') next.hair = 'hide';
          else delete next.hair;
          return next;
        })), tr('body.wear_hair_line', { name: wearName(w.asset), mode: tr(`body.wear_hair.${hair.value}`) }));
      });
      const remove = el('button', { type: 'button', class: 'small', 'data-wear-remove': w.asset, text: tr('body.wear_remove') });
      remove.addEventListener('click', () => {
        const b = api.body.get();
        if (!b) return;
        const line = tr('body.wear_remove_line', { name: wearName(w.asset) });
        apply(withWear(b, (list) => list.filter((x) => x.asset !== w.asset)), line);
        if (api.toast) api.toast(tr('designer.undo_hint', { what: line }));
      });
      const cat = el('select', { 'data-wear-category': w.asset, title: tr('body.wear_category_tip') });
      for (const c of categories.length ? categories : ['other']) cat.appendChild(el('option', { value: c, text: catName(c) }));
      cat.value = (storeWear.find((x) => x.wearable === w.asset) || {}).category || 'other';
      cat.addEventListener('change', () => categorize(w.asset, cat.value));
      const look = materialBox(w);
      const more = el('details', { class: 'gf-wear-more' }, [
        el('summary', { text: tr('body.wear_more') }),
        el('div', { class: 'gf-wear-controls' }, [el('label', {}, [el('span', { text: tr('body.wear_category') }), cat]), el('label', {}, [el('span', { text: tr('body.wear_physics') }), kind]), el('label', {}, [own, el('span', { text: tr('body.wear_layer') }), layer]), el('label', {}, [el('span', { text: tr('body.wear_opening') }), opening]), el('label', {}, [el('span', { text: tr('body.wear_coarse') }), coarse]), ...(cards ? [] : [el('label', {}, [el('span', { text: tr('body.wear_hair') }), hair])])]),
      ]);
      more.open = moreOpen.has(w.asset);
      more.addEventListener('toggle', () => { if (more.open) moreOpen.add(w.asset); else moreOpen.delete(w.asset); });
      return el('div', { class: 'gf-wear-item', 'data-wear': w.asset }, [
        el('div', { class: 'gf-wear-name', text: wearName(w.asset), title: wearName(w.asset) }),
        lookError(w.asset),
        el('div', { class: 'gf-wear-controls' }, [el('label', {}, [hide, el('span', { text: tr('body.wear_hide') })]), ...(cards ? [el('label', {}, [cap, el('span', { text: tr('body.wear_cap') })]), el('label', {}, [strands, el('span', { text: tr('body.wear_strands') })])] : []), ...(mouth ? [] : [el('label', { title: tr('body.wear_inflate_tip') }, [el('span', { text: tr('body.wear_inflate') }), inflate])]), remove]),
        look,
        more,
      ]);
    }) : [el('div', { class: 'gf-body-note', text: tr('body.wear_none') })]));
    freeWear = storeWear.filter((x) => !worn.some((w) => w.asset === x.wearable)).sort((a, b) => String(a.name).localeCompare(String(b.name)));
    fillAdd();
  }

  let catQueue = Promise.resolve();
  function catCall(asset, c) {
    const run = async () => {
      const r = await api.call('wearable.categorize', { store: api.character().store, wearable: asset, category: c });
      const w = storeWear.find((x) => x.wearable === asset);
      if (w) { w.category = r.category; w.category_source = r.category_source; }
      syncWear(api.body.get());
      return r;
    };
    const p = catQueue.then(run);
    catQueue = p.catch(() => {});
    return p;
  }

  async function catFailed(e) {
    note.textContent = tr('body.edit_failed', { error: e.message });
    try {
      const listed = await api.call('wearable.list', { store: api.character().store });
      storeWear = (listed && listed.wearables) || storeWear;
    } catch {}
    syncWear(api.body.get());
  }

  function categorize(asset, to) {
    catCall(asset, to).then((r) => {
      const from = r.before ?? '';
      if (from === to) return;
      const label = tr('body.undo.category', { name: wearName(asset), category: catName(r.category) });
      const step = (c) => catCall(asset, c).catch((e) => { catFailed(e); throw e; });
      api.pushUndo({ label, undo: () => step(from), redo: () => step(to) });
    }).catch(catFailed);
  }

  function fillAdd() {
    const want = wearFind.value.trim().toLowerCase();
    const shown = want ? freeWear.filter((x) => wearName(x.wearable).toLowerCase().includes(want)) : freeWear;
    const head = !freeWear.length ? tr('body.wear_store_empty') : want ? tr('body.wear_found', { n: shown.length, all: freeWear.length }) : tr('body.wear_add');
    const groups = new Map();
    for (const x of shown) {
      const c = x.category || 'other';
      if (!groups.has(c)) groups.set(c, []);
      groups.get(c).push(x);
    }
    const rank = (c) => (categories.indexOf(c) < 0 ? categories.length : categories.indexOf(c));
    const opts = [...groups.keys()].sort((a, b) => rank(a) - rank(b)).map((c) => el('optgroup', { label: catName(c) }, groups.get(c).map((x) => el('option', { value: x.wearable, text: wearName(x.wearable) }))));
    wearAdd.replaceChildren(el('option', { value: '', text: head }), ...opts);
    wearAdd.disabled = !shown.length;
    wearAdd.value = '';
  }

  function sync() {
    const body = api.body.get();
    if (!body) return;
    syncWear(body);
    syncGroom(body);
    for (const name of compounds) {
      const r = rows.get(`c:${name}`);
      const v = Number(body.compounds && body.compounds[name]) || 0;
      r.input.value = v;
      r.out.textContent = v.toFixed(2);
    }
    for (const p of pairs) {
      const r = rows.get(`p:${p.id}`);
      const v = pairValue(body, p);
      r.input.value = v;
      r.out.textContent = v.toFixed(2);
    }
    for (const d of familyBox.querySelectorAll('details')) {
      const fam = pairs.filter((p) => p.family === d.dataset.family);
      const set = fam.filter((p) => pairValue(body, p) !== 0).length;
      d.querySelector('summary').textContent = tr('body.family_line', { family: tr(`body.family.${d.dataset.family}`), set, count: fam.length });
    }
    genitalsPick.value = body.genitals || 'none';
    reset.disabled = !body.weights && !body.compounds;
  }

  async function refresh() {
    const character = api.character();
    const body = character.body;
    if (!body || !body.targets) {
      key = '';
      note.textContent = tr('body.no_body');
      content.style.display = 'none';
      return;
    }
    const k = `${character.store}|${body.targets}|${character.catalog}`;
    if (k !== key) {
      key = k;
      try {
        const r = await api.call('body.sliders', { store: character.store, targets: body.targets, catalog: character.catalog });
        pairs = r.pairs || [];
        compounds = (r.compounds || []).filter((c) => !(c.missing && c.missing.length)).map((c) => c.name);
        genitals = r.genitals || [];
        physics = r.physics || [];
        if (r.inflate_mm) inflateRange = r.inflate_mm;
        groomSchema = r.groom || null;
        if (character.store !== wearKey) {
          const listed = await api.call('wearable.list', { store: character.store });
          storeWear = (listed && listed.wearables) || [];
          categories = (listed && listed.categories) || [];
          wearKey = character.store;
        }
        if (character.store !== fabricKey) await loadFabrics(character.store);
        note.textContent = '';
        build();
      } catch (e) {
        pairs = [];
        compounds = [];
        genitals = [];
        groomSchema = null;
        build();
        note.textContent = tr('body.sliders_failed', { error: e && e.message ? e.message : e });
        content.style.display = 'none';
        key = null;
        return;
      }
    }
    content.style.display = '';
    sync();
  }

  filter.addEventListener('input', applyFilter);
  groomOn.addEventListener('change', () => {
    const b = api.body.get();
    if (!b || !groomSchema) return;
    const next = JSON.parse(JSON.stringify(b));
    if (!groomOn.checked) {
      if (next.groom) lastGroom = JSON.parse(JSON.stringify(next.groom));
      delete next.groom;
    } else if (!next.groom) next.groom = JSON.parse(JSON.stringify(lastGroom || groomSchema.starter));
    apply(next, tr('body.groom_line', { state: groomOn.checked ? '✓' : '✗' }));
  });
  wearAdd.addEventListener('change', () => {
    const asset = wearAdd.value;
    const b = api.body.get();
    if (!asset || !b) return;
    apply(withWear(b, (list) => (list.some((x) => x.asset === asset) ? list : [...list, { asset, hide_body: true }])), tr('body.wear_add_line', { name: wearName(asset) }));
  });
  genitalsPick.addEventListener('change', () => {
    const b = api.body.get();
    if (!b) return;
    const next = JSON.parse(JSON.stringify(b));
    if (genitalsPick.value === 'none') delete next.genitals;
    else next.genitals = genitalsPick.value;
    apply(next, tr('body.genitals_line', { kind: tr(`body.genitals.${genitalsPick.value}`) }));
  });
  reset.addEventListener('click', () => {
    const b = api.body.get();
    if (!b) return;
    const next = JSON.parse(JSON.stringify(b));
    delete next.weights;
    delete next.compounds;
    apply(next, tr('body.reset'));
    if (api.toast) api.toast(tr('designer.undo_hint', { what: tr('body.reset') }));
  });
  api.onCharacterChange((c, info) => { if (!info || info.kind !== 'slider') refresh(); });
  refresh();
  return {};
}

window.GF.registerPanel({ id: 'body', title: 'Body shape, clothes and hair', order: 10, mount });
