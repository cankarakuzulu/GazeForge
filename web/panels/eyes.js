import { tr } from "../i18n.js";

const FIELDS = [
  ["out", "offset_mm", 0, -15, 15, 0.1],
  ["up", "offset_mm", 1, -15, 15, 0.1],
  ["forward", "offset_mm", 2, -15, 15, 0.1],
  ["pitch", "rotation_deg", 0, -45, 45, 0.5],
  ["yaw", "rotation_deg", 1, -45, 45, 0.5],
  ["roll", "rotation_deg", 2, -45, 45, 0.5],
  ["scale", "scale", -1, 0.5, 1.5, 0.005],
];
const FOLLOW = "makehuman-helper/1";
const LID_GAP = 0.3;
const blank = () => ({ offset_mm: [0, 0, 0], rotation_deg: [0, 0, 0], scale: 1 });
const full = (a) => ({ ...blank(), ...(a || {}), offset_mm: [...(a?.offset_mm || [0, 0, 0])], rotation_deg: [...(a?.rotation_deg || [0, 0, 0])] });
const read = (a, f) => (f[2] < 0 ? a[f[1]] : a[f[1]][f[2]]);
const write = (a, f, x) => { if (f[2] < 0) a[f[1]] = x; else a[f[1]][f[2]] = x; };

window.GF.registerPanel({
  id: "eyes",
  title: "Eyes",
  order: 20,
  mount(root, api) {
    const E = api.eyes;
    let linked = true;
    const spec = () => {
      const s = E.get() || { follow: "none", left: blank(), right: blank() };
      return { ...s, left: full(s.left), right: full(s.right) };
    };
    const commit = (label, before, after) => api.pushUndo({ label, undo: () => E.set(before), redo: () => E.set(after) });
    let inventory = null;
    api.call("eyes.inventory", {}).then((r) => { inventory = r; render(); }).catch(() => {});
    const modelPicker = (s, rig) => {
      if (!inventory || !rig) return "";
      const current = s.model?.id || "";
      const groups = inventory.families.map((f) => `<optgroup label="${tr(`eyes.family.${f}`, null, f)}">${inventory.models.filter((m) => m.family === f)
        .map((m) => `<option value="${m.id}" ${m.id === current ? "selected" : ""}>${tr(`eyes.model.${m.id}`, null, m.name || m.id)}</option>`).join("")}</optgroup>`).join("");
      const radius = s.model?.radius_mm ?? 12;
      const gap = s.lid_clearance_mm ?? LID_GAP;
      const seated = current && E.seated?.(rig);
      return `<label class="eye-row" title="${tr("eyes.model_title")}">${tr("eyes.model")}
          <select class="model"><option value="" ${current ? "" : "selected"}>${E.hasEyes() && !current ? tr("eyes.eyes_file") : tr("eyes.none")}</option>${groups}</select></label>
        ${current ? `<label class="eye-row" title="${tr("eyes.radius_title")}">${tr("eyes.radius")}
          <input type="range" class="radius" min="5" max="20" step="0.1" value="${radius}"><output>${radius}</output></label>` : ""}
        ${seated ? `<label title="${tr("eyes.seat_title")}"><input type="checkbox" class="seat" ${s.seat === false ? "" : "checked"}> ${tr("eyes.seat")}</label>
          <label class="eye-row" title="${tr("eyes.lid_clearance_title")}">${tr("eyes.lid_clearance")}
          <input type="range" class="lid-gap" min="0" max="2" step="0.05" value="${gap}"><output>${gap}</output></label>` : ""}`;
    };
    const render = () => {
      const s = spec(), rig = s.rig || E.rig();
      if (!E.hasEyes() && !rig) { root.innerHTML = `<div class="note">${tr("eyes.no_eyes")}</div>`; return; }
      const sides = linked ? [["both", ["left", "right"]]] : [["left", ["left"]], ["right", ["right"]]];
      root.innerHTML = `<div class="eyes">
        ${modelPicker(s, rig)}
        <label title="${tr("eyes.follow_title")}">
          <input type="checkbox" class="follow" ${s.follow === FOLLOW ? "checked" : ""} ${rig || s.follow === FOLLOW ? "" : "disabled"}> ${tr("eyes.follow")}</label>
        ${rig ? "" : `<div class="note">${tr("eyes.no_rig")}</div>`}
        <label title="${tr("eyes.link_title")}"><input type="checkbox" class="link" ${linked ? "checked" : ""}> ${tr("eyes.link")}</label>
        ${sides.map(([title, which]) => `<div class="eye-side"><b>${tr(`eyes.side.${title}`)}</b>${FIELDS.map((f, i) => `
          <label class="eye-row" title="${tr("eyes.field_title", { field: tr(`eyes.field.${f[0]}`) })}">${tr(`eyes.field.${f[0]}`)}
            <input type="range" data-i="${i}" data-sides="${which.join(",")}" min="${f[3]}" max="${f[4]}" step="${f[5]}" value="${read(s[which[0]], f)}">
            <output>${read(s[which[0]], f)}</output></label>`).join("")}</div>`).join("")}
      </div>`;
      root.querySelector(".follow").addEventListener("change", (e) => {
        const before = E.get(), after = { ...spec(), follow: e.target.checked ? FOLLOW : "none", rig: e.target.checked ? rig : s.rig };
        if (!after.rig) delete after.rig;
        E.set(after, "eyes-panel");
        commit(e.target.checked ? tr("eyes.undo_follow") : tr("eyes.undo_stay"), before, after);
      });
      root.querySelector(".link").addEventListener("change", (e) => { linked = e.target.checked; render(); });
      root.querySelector(".model")?.addEventListener("change", (e) => {
        const before = E.get(), after = spec();
        if (e.target.value) { after.model = { id: e.target.value, radius_mm: after.model?.radius_mm ?? 12 }; after.rig = rig; }
        else delete after.model;
        E.set(after, "eyes-panel");
        commit(e.target.value ? tr("eyes.undo_model", { name: tr(`eyes.model.${e.target.value}`, null, e.target.value) }) : tr("eyes.undo_no_model"), before, after);
        render();
      });
      const radius = root.querySelector(".radius");
      if (radius) {
        let rBefore = null;
        const setRadius = (x) => { const next = spec(); next.model = { ...next.model, radius_mm: x }; E.set(next, "eyes-panel"); radius.nextElementSibling.textContent = x; };
        radius.addEventListener("pointerdown", () => { rBefore = E.get(); });
        radius.addEventListener("input", () => { if (!rBefore) rBefore = E.get(); setRadius(+radius.value); });
        radius.addEventListener("change", () => { commit(tr("eyes.undo_radius", { mm: radius.value }), rBefore, E.get()); rBefore = null; });
        radius.addEventListener("dblclick", () => { const b = E.get(); radius.value = 12; setRadius(12); commit(tr("eyes.undo_radius_back"), b, E.get()); });
      }
      root.querySelector(".seat")?.addEventListener("change", (e) => {
        const before = E.get(), after = spec();
        if (e.target.checked) delete after.seat; else after.seat = false;
        E.set(after, "eyes-panel");
        commit(e.target.checked ? tr("eyes.undo_seat") : tr("eyes.undo_no_seat"), before, after);
      });
      const lidGap = root.querySelector(".lid-gap");
      if (lidGap) {
        let gBefore = null;
        const setGap = (x) => { const next = spec(); if (x === LID_GAP) delete next.lid_clearance_mm; else next.lid_clearance_mm = x; E.set(next, "eyes-panel"); lidGap.nextElementSibling.textContent = x; };
        lidGap.addEventListener("pointerdown", () => { gBefore = E.get(); });
        lidGap.addEventListener("input", () => { if (!gBefore) gBefore = E.get(); setGap(+lidGap.value); });
        lidGap.addEventListener("change", () => { commit(tr("eyes.undo_lid_clearance", { mm: lidGap.value }), gBefore, E.get()); gBefore = null; });
        lidGap.addEventListener("dblclick", () => { const b = E.get(); lidGap.value = LID_GAP; setGap(LID_GAP); commit(tr("eyes.undo_lid_clearance_back"), b, E.get()); });
      }
      let before = null;
      for (const el of root.querySelectorAll("input[type=range][data-i]")) {
        const f = FIELDS[+el.dataset.i], which = el.dataset.sides.split(",");
        const apply = (x) => {
          const next = spec();
          for (const side of which) write(next[side], f, x);
          E.set(next, "eyes-panel");
          el.nextElementSibling.textContent = x;
          return next;
        };
        el.addEventListener("pointerdown", () => { before = E.get(); });
        el.addEventListener("input", () => { if (!before) before = E.get(); apply(+el.value); });
        el.addEventListener("change", () => { const after = E.get(); commit(tr("eyes.undo_field", { side: tr(`eyes.side.${which.length > 1 ? "both" : which[0]}`), field: tr(`eyes.field.${f[0]}`), value: el.value }), before, after); before = null; });
        el.addEventListener("dblclick", () => { const b = E.get(); el.value = f[1] === "scale" ? 1 : 0; const after = apply(+el.value); commit(tr("eyes.undo_field_back", { side: tr(`eyes.side.${which.length > 1 ? "both" : which[0]}`), field: tr(`eyes.field.${f[0]}`) }), b, after); });
      }
    };
    render();
    E.onChange((origin) => { if (origin !== "eyes-panel") render(); });
  },
});
