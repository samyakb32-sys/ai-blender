"use strict";
const $ = id => document.getElementById(id);
const make = (tag, text, cls) => { const e = document.createElement(tag); if (text !== undefined) e.textContent = text; if (cls) e.className = cls; return e; };
const button = (text, run, cls) => { const b = make("button", text, cls); b.type = "button"; b.onclick = run; return b; };
const words = s => s.replace(/_/g, " ").replace(/^./, c => c.toUpperCase());

let scene = new URLSearchParams(location.search).get("scene") || "";
let now = { nodes: {}, roots: [], materials: {}, lights: {}, cameras: {}, tied: [], fps: 30, end: 0, revision: 0 };
let picked = null, tool = "look", view = null, shown = -1, loading = null, stale = false, kinds = null;
const open = new Set();

// ---- talking to the engine -------------------------------------------------------------------
let noted = 0;
const note = (text, bad) => {
  const n = $("note");
  n.textContent = text; n.className = bad ? "on bad" : "on";
  clearTimeout(noted);
  noted = setTimeout(() => { n.className = ""; }, bad ? 9000 : 3500);
};
const told = e => [e.message, e.hint].filter(Boolean).join(" ");
const send = async (ops, outputs = []) => {
  let r;
  try {
    const res = await fetch("apply", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ version: 1, scene: scene || "default", ops, outputs }) });
    r = await res.json();
  } catch { r = { ok: false, error: { message: "The engine does not answer. Is it still running?" } }; }
  const bad = r.error || r.outputs?.find(o => o.error)?.error;
  if (bad) { note(told(bad), true); log(null, told(bad)); }
  if (!scene && r.ok) { scene = "default"; }
  return bad ? null : r;
};
const state = (cls, text) => { $("state").className = cls; $("state").lastChild.textContent = text; };

// ---- news: what changed and who did it -------------------------------------------------------
let since = "", count = 0;
const listen = async () => {
  for (;;) {
    let n;
    try { n = await (await fetch(`news?scene=${encodeURIComponent(scene)}&log=${count}&since=${encodeURIComponent(since)}`)).json(); }
    catch { state("off", "Not connected"); since = ""; await new Promise(r => setTimeout(r, 1500)); continue; }
    since = n.state;
    const names = Object.keys(n.scenes);
    if (!scene && names.length) { scene = names[0]; since = ""; count = 0; listScenes(names); continue; }
    listScenes(names);
    if (n.count < count) $("log").textContent = "";
    for (const l of n.log) log(l);
    count = n.count;
    const rev = n.scenes[scene];
    state(rev === "busy" ? "busy" : "live", rev === "busy" ? "Working" : "Ready");
    if (typeof rev === "number" && rev !== now.revision) await refresh();
  }
};
const listScenes = names => {
  const all = names.length ? names : [scene || "default"];
  if ([...$("scene").options].map(o => o.value).join("\n") !== all.join("\n")) $("scene").replaceChildren(...all.map(n => new Option(n, n)));
  $("scene").value = scene;
};
$("scene").onchange = e => { location.search = "?scene=" + encodeURIComponent(e.target.value); };
const log = (l, bad) => {
  const box = $("log"), low = box.scrollHeight - box.scrollTop - box.clientHeight < 30;
  if (bad) box.append(make("div", bad, "bad"));
  else for (const o of l.ops) {
    const d = make("details"), s = make("summary");
    s.append(make("span", l.n, "n"), make("span", o.op, "op"), o.id ? " " + o.id : "");
    d.append(s);
    d.ontoggle = () => { if (d.open && !d.querySelector("pre")) d.append(make("pre", o.text + (o.cut ? " …" : ""))); };
    box.append(d);
  }
  while (box.childElementCount > 1500) box.firstChild.remove();
  if (low) box.scrollTop = box.scrollHeight;
};
const refresh = async () => {
  const before = now;
  now = await (await fetch("scene?scene=" + encodeURIComponent(scene))).json();
  document.title = `${scene} – engine3d studio`;
  if (picked && !now.nodes[picked] && !now.lights[picked] && !now.cameras[picked]) picked = null;
  tree(); details(); line();
  $("empty").hidden = Object.keys(now.nodes).length > 0;
  $("empty").style.display = $("empty").hidden ? "none" : "";
  if (shown === before.revision && !loading && small(before)) shown = now.revision;
  else load();
};
// Where things only moved, hid or changed colour, the view takes it over as it is.
const small = before => {
  if (!view || now.solved || before.solved) return false;
  const same = (a, b) => a === b || JSON.stringify(a) === JSON.stringify(b);
  const apart = (was, is, free) => {  // the differences by name; null if in anything not in `free`
    const out = {}, names = Object.keys(is);
    if (names.length !== Object.keys(was).length) return null;
    for (const id of names) {
      const a = was[id], b = is[id];
      if (!a) return null;
      for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
        if (same(a[k], b[k])) continue;
        if (!free.includes(k)) return null;
        (out[id] ??= {})[k] = [a[k], b[k]];
      }
    }
    return out;
  };
  for (const k of ["roots", "lights", "cameras", "fps", "end", "tied"]) if (!same(before[k], now[k])) return false;
  const moved = apart(before.nodes, now.nodes, ["translation", "rotation", "scale", "visible"]);
  const painted = moved && apart(before.materials, now.materials, ["base_color", "roughness", "metallic"]);
  return Boolean(painted) && view.change(moved, painted);
};

// ---- the 3D view: the next one is made ready behind the one that is seen ---------------------
const load = async () => {
  if (loading) { stale = true; return; }
  if (!Object.keys(now.nodes).length) { view = null; $("frames").textContent = ""; shown = now.revision; return; }
  const rev = now.revision, keep = view?.keep(), frame = make("iframe");
  frame.title = "3D view"; frame.className = "next";
  frame.src = `view?scene=${encodeURIComponent(scene)}&preset=${$("light").value}&r=${rev}`;
  $("frames").append(frame);
  loading = frame;
  const ready = await new Promise(done => {
    const t = setInterval(() => {
      const w = frame.contentWindow, wait = frame.contentDocument?.getElementById("wait");
      if (w?.studio) { clearInterval(t); done(w.studio); }
      else if (frame.contentDocument?.readyState === "complete" && (wait ? !/^One moment/.test(wait.textContent) : frame.contentDocument.URL !== "about:blank")) { clearInterval(t); done(null); }
    }, 60);
  });
  loading = null;
  for (const f of [...$("frames").children]) if (f !== frame) f.remove();
  frame.className = "";
  if (!ready) { view = null; note("The 3D view could not be made. Is WebGL turned on in this browser?", true); }
  else {
    view = ready;
    if (keep) view.back(keep); else view.play(now.end > 0);
    Object.assign(view, { onpick: clicked, onchange: moved, onframe: ticked, onkeyed: n => note(`${n} moves by keys, so it cannot be dragged. Change its movement with a command.`) });
    frame.contentWindow.addEventListener("keydown", keys);
    view.select(picked); view.tool(tool);
    sights();
  }
  shown = rev;
  if (stale || now.revision !== rev) { stale = false; load(); }
};
const sights = () => {
  const all = view?.cameras || [];
  $("camera").replaceChildren(new Option("Free view", ""), ...all.map(c => new Option(c, c)));
  $("camera").value = view?.camera || "";
};
$("camera").onchange = e => view?.look(e.target.value);
$("light").onchange = () => load();
$("all").onclick = () => { view?.all(); $("camera").value = ""; };
const choose = t => {
  tool = t; view?.tool(t);
  for (const b of $("tools").children) b.setAttribute("aria-pressed", b.dataset.tool === t);
  if (t !== "look" && !picked) note("Select an object first, then drag it.");
};
for (const b of $("tools").children) b.onclick = () => choose(b.dataset.tool);

// A click takes the whole thing (a person, a car); a second one the part under the pointer.
const clicked = chain => {
  if (!chain.length) return pick(null);
  const at = chain.indexOf(picked), top = chain.length - 1;
  pick(at > 0 ? chain[at - 1] : at === 0 ? chain[top] : chain[top]);
};
const pick = id => {
  picked = id;
  view?.select(id);
  for (let n = now.nodes[id]?.parent; n; n = now.nodes[n]?.parent) open.add(n);
  tree(); details(); line();
  document.querySelector("#tree .on")?.scrollIntoView({ block: "nearest" });
};
const moved = (id, path, value) => send([{ op: "node.update", id, [path]: value }]);

// ---- the list --------------------------------------------------------------------------------
const kindOf = n => n.joint ? "bone" : n.one ? "model" : n.mesh ? "" : n.children.length ? "group" : "point";
const row = (id, depth, n, kind) => {
  const r = make("div", undefined, "row"), name = button(id, () => pick(id), "name");
  r.style.paddingLeft = depth * 14 + "px";
  r.setAttribute("role", "treeitem"); r.setAttribute("aria-selected", id === picked);
  if (id === picked) r.classList.add("on");
  const fold = n?.children.length ? button(open.has(id) ? "▾" : "▸", () => { open.has(id) ? open.delete(id) : open.add(id); tree(); }, "fold") : make("span", "", "fold");
  if (n?.children.length) fold.setAttribute("aria-label", open.has(id) ? "Close " + id : "Open " + id);
  name.ondblclick = () => view?.near(id);
  r.append(fold, name, make("span", kind, "kind"));
  if (n) {
    if (!n.visible) r.classList.add("hid");
    const eye = button(n.visible ? "◉" : "○", () => send([{ op: "node.update", id, visible: !n.visible }]), "eye");
    eye.title = n.visible ? "Hide" : "Show"; eye.setAttribute("aria-label", eye.title + " " + id);
    r.append(eye);
  }
  return r;
};
const MOST = 1500;
const tree = () => {
  const out = [], word = $("find").value.trim().toLowerCase(), { nodes } = now;
  if (word) {
    for (const id in nodes) if (id.toLowerCase().includes(word) && out.length < 300) out.push(row(id, 0, { ...nodes[id], children: [] }, kindOf(nodes[id])));
  } else {
    const walk = (id, depth) => {
      if (out.length > MOST || !nodes[id]) return;
      out.push(row(id, depth, nodes[id], kindOf(nodes[id])));
      if (open.has(id)) nodes[id].children.forEach(c => walk(c, depth + 1));
    };
    now.roots.forEach(id => walk(id, 0));
    if (out.length > MOST) out.push(make("p", "Too many to list. Find one by its name.", "dim"));
  }
  const more = (title, all, kind) => {
    const ids = Object.keys(all).filter(id => !word || id.toLowerCase().includes(word));
    if (ids.length) out.push(make("h3", title), ...ids.slice(0, 200).map(id => row(id, 0, null, kind(all[id]))));
  };
  more("Lights", now.lights, l => l.moon ? "moon" : l.type === "directional" ? "sun" : l.type);
  more("Cameras", now.cameras, () => "");
  const top = $("tree").scrollTop;
  $("tree").replaceChildren(...out);
  $("tree").scrollTop = top;
};
$("find").oninput = tree;

// ---- details of what is picked ---------------------------------------------------------------
const turn = ([x, y, z, w]) => [Math.atan2(2 * (w * x + y * z), 1 - 2 * (x * x + y * y)), Math.asin(Math.max(-1, Math.min(1, 2 * (w * y - z * x)))), Math.atan2(2 * (w * z + x * y), 1 - 2 * (y * y + z * z))].map(a => a * 180 / Math.PI);
const short = v => String(+v.toFixed(3));
const hex = c => "#" + c.slice(0, 3).map(v => Math.round(255 * Math.min(1, v <= 0.0031308 ? v * 12.92 : 1.055 * v ** (1 / 2.4) - 0.055)).toString(16).padStart(2, "0")).join("");
const part = (title, ...rest) => { const p = make("div", undefined, "part"); if (title) p.append(make("h3", title)); p.append(...rest); return p; };
const three = (label, value, run) => {
  const r = make("div", undefined, "three"), all = value.map((v, k) => {
    const i = make("input"); i.type = "number"; i.step = "any"; i.value = short(v); i.setAttribute("aria-label", `${label} ${"XYZ"[k]}`);
    i.onchange = () => { const n = all.map(a => parseFloat(a.value)); if (n.every(Number.isFinite)) run(n); };
    return i;
  });
  r.append(make("span", label), ...all);
  return r;
};
const slide = (label, value, low, high, run, form = v => v.toFixed(2)) => {
  const r = make("label", undefined, "one"), i = make("input"), o = make("output", form(value));
  i.type = "range"; i.min = low; i.max = high; i.step = "any"; i.value = value;
  i.oninput = () => { o.textContent = form(+i.value); }; i.onchange = () => run(+(+i.value).toPrecision(4));
  r.append(make("span", label), i, o);
  return r;
};
const colour = (label, value, run) => {
  const r = make("label", undefined, "one"), i = make("input");
  i.type = "color"; i.value = hex(value); i.onchange = () => run(i.value);
  r.append(make("span", label), i);
  return r;
};
const under = id => { const all = [id]; for (let k = 0; k < all.length; k++) all.push(...(now.nodes[all[k]]?.children || [])); return all; };
const details = () => {
  const d = $("details"), n = now.nodes[picked], l = now.lights[picked], c = now.cameras[picked], out = [];
  if (document.activeElement && d.contains(document.activeElement)) document.activeElement.blur();
  const head = (name, text) => { const h = make("div", undefined, "head"); h.append(make("h2", name), make("p", text)); out.push(h); };
  if (n) {
    const all = under(picked), moves = all.some(i => now.nodes[i]?.keys.length);
    head(picked, [kindOf(n) || "object", all.length > 1 && `${all.length - 1} parts`, moves && "moves"].filter(Boolean).join(", "));
    const up = change => send([{ op: "node.update", id: picked, ...change }]);
    out.push(part("Place", three("Position", n.translation, v => up({ translation: v })), three("Rotation", turn(n.rotation), v => up({ rotation_euler_deg: v })), three("Scale", n.scale, v => up({ scale: v })),
      ...(n.keys.length ? [make("p", "It moves by keys, which win over these numbers while it moves.", "dim")] : [])));
    const acts = make("div", undefined, "acts");
    acts.append(button("Go to it", () => view?.near(picked)), button(n.visible ? "Hide" : "Show", () => up({ visible: !n.visible })),
      button("Copy", async () => {
        const at = [...n.translation], id = fresh(picked + "_copy");
        at[0] += 1;
        if (await send([{ op: "node.copy", id: picked, to: id, translation: at }])) { await refresh(); pick(id); }
      }), button("Delete", () => send([{ op: "node.delete", id: picked, recursive: true }])));
    out.push(part("", acts));
    const mats = [...new Set(all.flatMap(i => { const m = now.nodes[i]; return m ? [m.material, ...Object.values(m.materials || {})] : []; }).filter(Boolean))];
    for (const m of mats.slice(0, 12)) {
      const v = now.materials[m];
      if (!v) continue;
      const set = change => send([{ op: "material.update", id: m, ...change }]);
      out.push(part(m, colour(v.textures?.base_color ? "Tint" : "Colour", v.base_color, c => set({ base_color: c })), slide("Roughness", v.roughness, 0, 1, r => set({ roughness: r })), slide("Metal", v.metallic, 0, 1, r => set({ metallic: r }))));
    }
  } else if (l) {
    const kind = { directional: "sun", point: "lamp", spot: "spot lamp", area: "area lamp" }[l.type] || l.type;
    head(picked, kind);
    // A lamp is changed by making it again with what it had.
    const { type, ...had } = l, set = change => send([{ op: "light." + type, id: picked, ...had, ...change }]);
    if (l.moon || l.profile || l.unseen || now.tied?.includes(picked)) out.push(part("", make("p", "This one is changed with a command.", "dim")));
    else {
      const much = l.lux !== undefined ? ["lux", 1, 120000] : ["lumens", 10, 20000];
      const range = slide("Brightness", Math.log(Math.max(l[much[0]], much[1])), Math.log(much[1]), Math.log(much[2]), v => set({ [much[0]]: Math.round(Math.exp(v)) }), v => String(Math.round(Math.exp(v))));
      out.push(part("Light", range, colour("Colour", l.color, c => set({ color: c })), ...(l.position ? [three("Position", l.position, v => set({ position: v }))] : [])));
    }
    out.push(part("", button("Delete", () => send([{ op: "light.delete", id: picked }]))));
  } else if (c) {
    head(picked, "camera");
    const acts = make("div", undefined, "acts");
    acts.append(button("Look through", () => { view?.look(picked); $("camera").value = picked; }), button("Put it where I look from", () => { const e = view?.eye(); if (e) send([{ op: "camera.look_at", id: picked, eye: e.eye, target: e.target, vertical_fov_deg: c.vertical_fov_deg }]); }), button("Delete", () => send([{ op: "camera.delete", id: picked }])));
    out.push(part("", three("From", c.eye, v => send([{ op: "camera.look_at", id: picked, eye: v, target: c.target, vertical_fov_deg: c.vertical_fov_deg }])), three("Looks at", c.target, v => send([{ op: "camera.look_at", id: picked, eye: c.eye, target: v, vertical_fov_deg: c.vertical_fov_deg }])), acts));
  } else {
    head(scene || "No scene", "Click something in the picture or the list.");
    const count = Object.keys(now.nodes).length, facts = [[count, "objects"], [Object.keys(now.materials).length, "materials"], [Object.keys(now.lights).length, "lights"], [Object.keys(now.cameras).length, "cameras"]];
    out.push(part("In this scene", ...facts.map(([k, t]) => make("p", `${k} ${k === 1 ? t.slice(0, -1) : t}`, "dim")), ...(now.end ? [make("p", `${(now.end / now.fps).toFixed(1)} seconds of movement`, "dim")] : [])));
  }
  d.replaceChildren(...out);
};
const fresh = want => { let id = want, k = 2; while (now.nodes[id] || now.lights[id] || now.cameras[id] || now.materials[id]) id = `${want}_${k++}`; return id; };

// ---- time ------------------------------------------------------------------------------------
const line = () => {
  const end = Math.round(now.end);
  $("time").max = $("frame").max = end; $("end").textContent = end ? `of ${end}` : "";
  for (const i of ["play", "time", "frame"]) $(i).disabled = !end;
  const all = new Set(picked ? under(picked).flatMap(i => now.nodes[i]?.keys || []) : []), marks = [...all];
  const step = Math.ceil(marks.length / 200) || 1;
  $("keys").replaceChildren(...(end ? marks.sort((a, b) => a - b).filter((_, k) => k % step === 0) : []).map(f => { const i = make("i"); i.style.left = f / end * 100 + "%"; return i; }));
};
let drawn = null;
const ticked = t => {
  const f = Math.round(t * now.fps);
  if (document.activeElement !== $("frame")) $("frame").value = f;
  $("time").value = f;
  if (drawn !== view?.playing) { drawn = view?.playing; $("play").textContent = drawn ? "❚❚" : "▶\uFE0E"; $("play").setAttribute("aria-label", drawn ? "Pause" : "Play"); }
  if (($("camera").value || null) !== view?.camera) $("camera").value = view?.camera || "";
};
const toggle = () => { if (view && now.end) { view.play(!view.playing); drawn = null; ticked(view.time); } };
$("play").onclick = toggle;
$("time").oninput = e => view?.at(+e.target.value / now.fps);
$("frame").onchange = e => view?.at(+e.target.value / now.fps);

// ---- adding, rendering, saving ---------------------------------------------------------------
const show = (name, ...body) => { $("boxname").textContent = name; $("boxbody").replaceChildren(...body); if (!$("box").open) $("box").showModal(); };
$("shut").onclick = () => $("box").close();
$("box").onclick = e => { if (e.target === $("box")) $("box").close(); };
const put = async (name, ops) => { $("box").close(); if (await send(ops)) { await refresh(); pick(name); } };
const adding = async () => {
  kinds ??= await (await fetch("kinds")).json();
  const e = view?.eye(), at = e ? [+e.target[0].toFixed(2), 0, +e.target[2].toFixed(2)] : [0, 0, 0], high = [at[0], 0.5, at[2]];
  const shape = (name, op, size) => () => { const id = fresh(name), m = fresh(id + "_mesh"), k = fresh(id + "_colour"); put(id, [{ op, id: m, ...size }, { op: "material.create", id: k, base_color: "#c9ccd1", roughness: 0.5 }, { op: "node.create", id, mesh: m, material: k, translation: high }]); };
  const first = {
    Person: () => { const id = fresh("person"); put(id, [{ op: "character.create", id, at }]); },
    Box: shape("box", "mesh.box", { size: [1, 1, 1] }), Ball: shape("ball", "mesh.sphere", { radius: 0.5 }),
    Cylinder: shape("cylinder", "mesh.cylinder", { radius: 0.4, height: 1 }),
    Floor: () => { const id = fresh("floor"), m = fresh(id + "_mesh"), k = fresh(id + "_colour"); put(id, [{ op: "mesh.plane", id: m, size: [20, 20] }, { op: "material.create", id: k, base_color: "#7c8a6a", roughness: 0.9 }, { op: "node.create", id, mesh: m, material: k }]); },
    Sun: () => { const id = fresh("sun"); put(id, [{ op: "light.sun", id, elevation_deg: 40, azimuth_deg: 40 }]); },
    Lamp: () => { const id = fresh("lamp"); put(id, [{ op: "light.point", id, position: [at[0], 2, at[2]], lumens: 800, color: "#ffd9a8" }]); },
    Camera: () => { const id = fresh("camera"); put(id, [{ op: "camera.look_at", id, eye: e?.eye || [4, 2, 6], target: e?.target || [0, 1, 0], vertical_fov_deg: 40 }]); },
  };
  const grid = list => { const g = make("div", undefined, "kinds"); g.append(...list.map(([t, run]) => button(t, run))); return g; };
  const some = word => {
    const has = t => t.toLowerCase().includes(word), out = [];
    const group = (title, list) => { const l = list.filter(([t]) => has(t)); if (l.length) out.push(make("h3", title), grid(l)); };
    group("Basics", Object.entries(first));
    group("Animals", kinds.animal.map(k => [words(k), () => { const id = fresh(k); put(id, [{ op: "animal.create", id, kind: k, at }]); }]));
    group("Trees and plants", kinds.tree.map(k => [words(k), () => { const id = fresh(k), m = fresh(id + "_mesh"); put(id, [{ op: "mesh.tree", id: m, kind: k }, { op: "node.create", id, mesh: m, translation: at }]); }]));
    group("Furniture, vehicles, buildings", kinds.model.map(k => [words(k), () => { const id = fresh(k); put(id, [{ op: "model.create", id, kind: k, at }]); }]));
    return out.length ? out : [make("p", "Nothing by that name.", "dim")];
  };
  const find = make("input"), list = make("div");
  find.type = "search"; find.placeholder = "Chair, dog, oak…"; find.setAttribute("aria-label", "Find something to add");
  list.style.cssText = "display:grid;gap:10px";
  find.oninput = () => list.replaceChildren(...some(find.value.trim().toLowerCase()));
  list.append(...some(""));
  show("Add", find, list);
};
$("add").onclick = $("add2").onclick = adding;

const keepFile = (id, name) => { const a = make("a"); a.href = "artifact/" + id; a.download = name; document.body.append(a); a.click(); a.remove(); };
$("save").onclick = () => {
  const g = make("div", undefined, "files");
  const file = (title, text, run) => { const b = button("", run); b.append(make("strong", title), make("span", text)); g.append(b); };
  file("Scene (.jsonl)", "Everything as commands. Open it again with: engine3d studio FILE", () => { const a = make("a"); a.href = "recipe?scene=" + encodeURIComponent(scene); a.download = (scene || "scene") + ".jsonl"; a.click(); $("box").close(); });
  for (const [f, t, text] of [["blend", "Blender (.blend)", "Objects, materials, bones and movement"], ["glb", "glTF (.glb)", "Games, web pages, most 3D programs"], ["fbx", "FBX (.fbx)", "Unity, Unreal, Maya"], ["usdz", "USD (.usdz)", "iPhone and iPad, film programs"], ["html", "Web page (.html)", "Opens anywhere, also on a phone"], ["stl", "3D print (.stl)", "The shapes as they stand"]])
    file(t, text, async () => { $("box").close(); note("Making the file…"); const r = await send([], [{ kind: "export", format: f }]); if (r) { const o = r.outputs[0]; keepFile(o.artifacts[0].id, `${scene || "scene"}.${f}`); note(o.warnings?.length ? "Saved, but: " + o.warnings[0] : "Saved."); } });
  show("Save", g);
};
let quality = "high";
$("picture").onclick = async () => {
  if (!view) return note("There is nothing to render yet.");
  const body = make("div"), frame = Math.round(view.time * now.fps), size = innerWidth < 860 ? [960, 720] : [1280, 800];
  let camera = view.camera;
  const e = view.eye();
  view.play(false);
  const how = make("div", undefined, "acts");
  const run = async () => {
    how.replaceChildren(...[["standard", "Quick"], ["high", "High"], ["final", "Final (slow)"]].map(([q, t]) => button(t, () => { quality = q; run(); }, q === quality ? "main" : "")));
    body.replaceChildren(make("p", "Rendering…", "dim"));
    const look = camera ? [] : [{ op: "camera.look_at", id: "studio_view", eye: e.eye, target: e.target, vertical_fov_deg: e.fov }];
    const r = await send(look, [{ kind: "render", camera: camera || "studio_view", size, quality, preset: $("light").value, ...(now.end ? { frames: [frame] } : {}) }]);
    const a = r?.outputs[0].artifacts.find(a => a.mime === "image/png");
    if (!a) return body.replaceChildren(make("p", $("note").textContent));
    const i = make("img"); i.src = "artifact/" + a.id; i.alt = "The rendered picture";
    body.replaceChildren(i);
    how.append(button("Save picture", () => keepFile(a.id, `${scene}_${frame}.png`)));
  };
  show("Picture", how, body);
  run();
};
const undo = op => send([{ op }]);
$("undo").onclick = () => undo("history.undo"); $("redo").onclick = () => undo("history.redo");

// ---- commands --------------------------------------------------------------------------------
$("ask").onsubmit = async e => {
  e.preventDefault();
  const t = $("op").value.trim();
  if (!t) return;
  let v;
  try { v = JSON.parse(t); } catch { try { v = t.split("\n").filter(l => l.trim()).map(l => JSON.parse(l)); } catch (bad) { log(null, "This is not complete JSON: " + bad.message); return; } }
  const ops = Array.isArray(v) ? v : v.ops || (v.op ? [v] : []);
  if (await send(ops, v.outputs || [])) $("op").value = "";
};
$("op").onkeydown = e => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); $("ask").requestSubmit(); } };
const keys = e => {
  if (/^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName) && e.target.type !== "range" || $("box").open) return;
  const k = e.key.toLowerCase();
  if ((e.ctrlKey || e.metaKey) && k === "z") { e.preventDefault(); undo(e.shiftKey ? "history.redo" : "history.undo"); return; }
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  const tools = { q: "look", g: "move", h: "lift", r: "turn", s: "size" };
  if (tools[k]) choose(tools[k]);
  else if (k === " " && e.view === window && e.target.tagName !== "BUTTON") { e.preventDefault(); toggle(); }
  else if (k === "home") $("all").click();
  else if (k === "escape") pick(null);
  else if ((k === "delete" || k === "x") && now.nodes[picked]) send([{ op: "node.delete", id: picked, recursive: true }]);
  else if (k === "f" && picked) view?.near(picked);
};
addEventListener("keydown", keys);
for (const b of document.querySelectorAll("nav button")) b.onclick = () => {
  document.body.dataset.panel = b.dataset.panel;
  for (const o of document.querySelectorAll("nav button")) o.setAttribute("aria-pressed", o === b);
};
document.body.dataset.panel = "objects";
tree(); details(); line(); listen();
