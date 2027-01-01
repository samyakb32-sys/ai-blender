{  // ---- for `engine3d studio`: picking, an outline round what is picked, moving it -----------
  const IDS = 1024;
  const OUTLINE = `#version 300 es
precision highp float; precision highp int;
uniform sampler2D ids, chosen; uniform vec4 colour; out vec4 o;
float on(ivec2 p){ vec3 c = texelFetch(ids, clamp(p, ivec2(0), textureSize(ids, 0) - 1), 0).rgb * 255. + .5; int i = int(c.r) + int(c.g) * 256 + int(c.b) * 65536 - 1;
  return i < 0 ? 0. : step(.5, texelFetch(chosen, ivec2(i % ${IDS}, i / ${IDS}), 0).r); }
void main(){ ivec2 p = ivec2(gl_FragCoord.xy); float here = on(p), most = 0.;
  for (int y = -2; y <= 2; y++) for (int x = -2; x <= 2; x++) if (x * x + y * y < 7) most = max(most, on(p + ivec2(x, y)));
  if (here > .5 || most < .5) discard; o = colour; }`;
  const edge = program(BACK, OUTLINE);
  const byName = new Map(nodes.map(n => [n.name, n.index]));
  const moves = new Set(clips.flatMap(c => c.channels.filter(k => k.node).map(k => k.node.index + k.path)));
  const plain = (kind, w, h, form, type, bytes) => {
    const t = gl.createTexture();
    gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, t); gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texImage2D(gl.TEXTURE_2D, 0, kind, w, h, 0, form, type, bytes);
    for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, gl.NEAREST);
    return t;
  };
  const marks = new Uint8Array(IDS * Math.max(1, Math.ceil(nodes.length / IDS)));
  const chosen = plain(gl.R8, IDS, marks.length / IDS, gl.RED, gl.UNSIGNED_BYTE, marks);
  let ids = null, frame = null, depth = null, wide = 0, high = 0;
  let picked = -1, any = [], tool = "look", drag = null;
  const below = i => { const all = [i]; for (let k = 0; k < all.length; k++) all.push(...nodes[all[k]].children); return all; };
  const outline = (w, h) => {
    if (!any.length) return;
    if (w !== wide || h !== high) {
      if (ids) { gl.deleteTexture(ids); gl.deleteFramebuffer(frame); gl.deleteRenderbuffer(depth); }
      ids = plain(gl.RGBA8, wide = w, high = h, gl.RGBA, gl.UNSIGNED_BYTE, null);
      frame = gl.createFramebuffer(); gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, ids, 0);
      depth = gl.createRenderbuffer(); gl.bindRenderbuffer(gl.RENDERBUFFER, depth); gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT24, w, h);
      gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, depth);
    }
    const e = eyeNow();
    gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, frame); gl.viewport(0, 0, w, h); gl.disable(gl.BLEND); gl.disable(gl.CULL_FACE); gl.enable(gl.DEPTH_TEST); gl.depthMask(true);
    gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.useProgram(pick.p); gl.uniformMatrix4fv(pick.u.seen, false, mul(e.lens, inverse(e.place)));
    for (const p of any) draw(pick, p);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.viewport(0, 0, w, h); gl.disable(gl.DEPTH_TEST);
    gl.useProgram(edge.p);
    gl.bindTexture(gl.TEXTURE_2D, ids); gl.activeTexture(gl.TEXTURE1); gl.bindTexture(gl.TEXTURE_2D, chosen);
    gl.uniform1i(edge.u.ids, 0); gl.uniform1i(edge.u.chosen, 1); gl.uniform4f(edge.u.colour, 1, 0.66, 0.12, 1);
    gl.bindVertexArray(null); gl.drawArrays(gl.TRIANGLES, 0, 3); gl.enable(gl.DEPTH_TEST);
  };

  // Lamps and cameras have no shape: a sign stands where they are.
  const signs = nodes.filter(n => n.light !== undefined || n.camera !== undefined).map(n => {
    const b = document.createElement("button");
    b.textContent = n.camera !== undefined ? "\u25C8" : "\u2600\uFE0E"; b.title = n.name; b.setAttribute("aria-label", n.name);
    b.style.cssText = "position:fixed;left:0;top:0;width:28px;min-width:0;height:28px;padding:0;border-radius:14px;font-size:14px;line-height:28px;background:#14161a99";
    b.onclick = () => api.onpick?.([n.name]);
    document.body.append(b);
    return { n, b };
  });
  const place2d = (e, p) => {  // where a point of the world is in the picture
    const m = mul(e.lens, inverse(e.place)), q = [0, 1, 2, 3].map(k => m[k] * p[0] + m[k + 4] * p[1] + m[k + 8] * p[2] + m[k + 12]);
    return q[3] > 0 ? [(q[0] / q[3] + 1) / 2 * canvas.clientWidth, (1 - q[1] / q[3]) / 2 * canvas.clientHeight] : null;
  };
  const point2d = () => {
    const e = eyeNow();
    for (const { n, b } of signs) {
      const suns = n.light !== undefined && doc.extensions?.KHR_lights_punctual?.lights?.[n.light]?.type === "directional";
      const own = n.camera !== undefined && view.camera >= 0 && cameras[view.camera].node === n.index;
      const at = suns || own || !api.signs ? null : place2d(e, [n.world[12], n.world[13], n.world[14]]);
      b.style.display = at ? "" : "none";
      if (at) b.style.transform = `translate(${at[0] - 14}px,${at[1] - 14}px)`;
      b.style.color = n.index === picked ? "#ffa91f" : "#fff";
    }
  };

  // After each picture, and when only what is picked has changed.
  let was = "";
  const after = () => {
    requestAnimationFrame(after);
    const now = [canvas.width, canvas.height, time, view.yaw, view.pitch, view.far, view.fov, view.camera, ...view.at, picked, api.signs, drag ? drag.n : 0].join();
    if (now === was) return;
    was = now;
    show(); paint(canvas.width, canvas.height); outline(canvas.width, canvas.height); point2d();
    api.onframe?.(time);
  };

  // ---- moving things with the pointer
  const ray = e => {
    const r = canvas.getBoundingClientRect(), x = (e.clientX - r.left) / r.width * 2 - 1, y = 1 - (e.clientY - r.top) / r.height * 2;
    const m = eyeNow(), back = inverse(mul(m.lens, inverse(m.place)));
    const at = z => { const q = [0, 1, 2, 3].map(k => back[k] * x + back[k + 4] * y + back[k + 8] * z + back[k + 12]); return [q[0] / q[3], q[1] / q[3], q[2] / q[3]]; };
    const from = at(-1);
    return { from, way: unit(sub(at(1), from)) };
  };
  const onFloor = (r, h) => { const t = (h - r.from[1]) / r.way[1]; return t > 0 && t < view.far * 20 ? add(r.from, r.way, t) : null; };
  const spun = (axis, a, q) => {
    const s = Math.sin(a / 2), [x, y, z] = axis.map(v => v * s), w = Math.cos(a / 2), [X, Y, Z, W] = q;
    return [w * X + x * W + y * Z - z * Y, w * Y - x * Z + y * W + z * X, w * Z + x * Y - y * X + z * W, w * W - x * X - y * Y - z * Z];
  };
  const pixel = e => { const r = canvas.getBoundingClientRect(), k = canvas.width / r.width; return touched(Math.floor((e.clientX - r.left) * k), Math.floor((e.clientY - r.top) * k)); };
  const chain = n => { const all = []; for (let i = n ? n.index : -1; i >= 0; i = nodes[i].up) all.push(nodes[i].name); return all; };
  let fingers = 0, still = false, clicked = null;
  canvas.addEventListener("pointerdown", e => {
    fingers++;
    still = fingers === 1 && e.button === 0; clicked = [e.clientX, e.clientY, e.timeStamp];
    if (drag && fingers > 1) { stop(false); return; }
    if (tool === "look" || !still || picked < 0 || e.shiftKey) return;
    const name = nodes[picked].name;
    if (!chain(pixel(e)).includes(name)) return;
    const n = nodes[picked], path = { move: "translation", lift: "translation", turn: "rotation", size: "scale" }[tool];
    if (moves.has(picked + path)) { api.onkeyed?.(name); return; }
    e.stopImmediatePropagation(); canvas.setPointerCapture(e.pointerId);
    play(false); loose();
    const at = [n.world[12], n.world[13], n.world[14]];
    drag = { n: 0, path, x: e.clientX, y: e.clientY, at, hit: onFloor(ray(e), at[1]), rest: { ...n.rest },
      toParent: n.up < 0 ? null : inverse(nodes[n.up].world) };
  }, true);
  const inParent = way => { const m = drag.toParent; return m ? [0, 1, 2].map(k => m[k] * way[0] + m[k + 4] * way[1] + m[k + 8] * way[2]) : way; };
  canvas.addEventListener("pointermove", e => {
    if (!drag) return;
    e.stopImmediatePropagation();
    const n = nodes[picked], dx = e.clientX - drag.x, dy = e.clientY - drag.y, rest = drag.rest;
    const eye = eyeNow().place, k = 2 * Math.tan(view.fov / 2) * size(sub(drag.at, [eye[12], eye[13], eye[14]])) / canvas.clientHeight;
    if (tool === "move") {
      const hit = drag.hit && onFloor(ray(e), drag.at[1]);
      if (hit) n.rest = { ...rest, t: add(rest.t, inParent(sub(hit, drag.hit))) };
    } else if (tool === "lift") n.rest = { ...rest, t: add(rest.t, inParent([0, -dy * k, 0])) };
    else if (tool === "turn") n.rest = { ...rest, q: spun(unit(inParent([0, 1, 0])), dx * 0.01, rest.q) };
    else n.rest = { ...rest, s: rest.s.map(v => v * Math.exp(-dy * 0.006)) };
    drag.n++; posed = -1;
  }, true);
  const stop = keep => {
    const d = drag, n = nodes[picked];
    drag = null;
    if (!keep) { n.rest = d.rest; posed = -1; was = ""; return; }
    if (!d.n) return;
    const now = { translation: n.rest.t, rotation: n.rest.q, scale: n.rest.s };
    api.onchange?.(n.name, d.path, now[d.path].map(v => Math.round(v * 1e5) / 1e5));
  };
  const lift = e => {
    fingers = Math.max(0, fingers - 1);
    if (drag) { e.stopImmediatePropagation(); stop(e.type === "pointerup"); return; }
    if (e.type !== "pointerup" || !still || fingers) return;
    if (Math.hypot(e.clientX - clicked[0], e.clientY - clicked[1]) > 5 || e.timeStamp - clicked[2] > 500) return;
    api.onpick?.(chain(pixel(e)));
  };
  canvas.addEventListener("pointerup", lift, true);
  canvas.addEventListener("pointercancel", lift, true);

  const hidden = new Map();  // what was hidden here, with its size
  const api = {
    signs: true,
    select: name => {
      picked = byName.get(name) ?? -1;
      marks.fill(0);
      const all = picked < 0 ? [] : below(picked), has = new Set(all);
      for (const i of all) marks[i] = 255;
      any = parts.filter(p => p.users.some(u => has.has(u)));
      gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, chosen); gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, IDS, marks.length / IDS, gl.RED, gl.UNSIGNED_BYTE, marks);
      was = "";
    },
    tool: t => { tool = t; canvas.style.cursor = t === "look" ? "" : "move"; },
    play, get playing() { return playing; }, get time() { return time; }, get end() { return clip >= 0 ? clips[clip].end : 0; },
    at: t => { play(false); time = Math.min(Math.max(0, t), clip >= 0 ? clips[clip].end : 0); },
    cameras: cameras.map(c => c.name), get camera() { return view.camera < 0 ? null : cameras[view.camera].name; },
    look: name => { const i = cameras.findIndex(c => c.name === name); spin = false; if (i < 0) loose(); else view.camera = i; meter(); was = ""; },
    all: () => { loose(); frameAll(); },
    near: name => {  // come close to one thing
      const i = byName.get(name);
      if (i === undefined) return;
      let low = [1e9, 1e9, 1e9], high = [-1e9, -1e9, -1e9];
      for (const k of below(i)) {
        const w = nodes[k].world, mine = parts.filter(p => p.users.includes(k) && p.skin === undefined);
        const some = mine.flatMap(p => [0, 1, 2, 3, 4, 5, 6, 7].map(c => point(w, [0, 1, 2].map(a => c >> a & 1 ? p.high[a] : p.low[a]))));
        for (const q of some.length ? some : [[w[12], w[13], w[14]]]) { low = low.map((v, a) => Math.min(v, q[a])); high = high.map((v, a) => Math.max(v, q[a])); }
      }
      loose();
      goal.at = add(low, sub(high, low), 0.5);
      goal.far = Math.max(size(sub(high, low)) / 2, whole * 0.01) / Math.sin(Math.atan(Math.tan(view.fov / 2) * Math.min(1, aspect()))) * 1.3;
    },
    eye: () => {  // where one looks from, as `camera.look_at` takes it
      const e = eyeNow().place, eye = [e[12], e[13], e[14]], own = view.camera < 0;
      return { eye, target: own ? [...view.at] : add(eye, [-e[8], -e[9], -e[10]], view.far), fov: view.fov * 180 / Math.PI };
    },
    // Small changes right here, without making the view anew: `nodes` {id: {translation: [was, is]}},
    // `materials` alike. False, and nothing done, where the view does not hold what was.
    change: (moved, painted) => {
      const near = (a, b) => a.every((v, k) => Math.abs(v - b[k]) < 1e-4 * (1 + Math.abs(v))), todo = [];
      const short = { translation: "t", rotation: "q", scale: "s" };
      for (const id in moved) {
        const n = nodes[byName.get(id) ?? -1], all = moved[id];
        if (!n || n.m) return false;
        if (all.visible) {
          if (all.visible[1] && !hidden.has(n)) return false;
          todo.push(() => {
            if (all.visible[1]) { n.rest = { ...n.rest, s: hidden.get(n) }; hidden.delete(n); }
            else { hidden.set(n, n.rest.s); n.rest = { ...n.rest, s: [1e-6, 1e-6, 1e-6] }; }
          });
        }
        for (const path in short) if (all[path]) {
          const k = short[path], [was, is] = all[path], has = n.rest[k];
          if (hidden.has(n) || moves.has(n.index + path)) return false;
          if (!near(has, was) && !near(has, is) && !(k === "q" && near(has.map(v => -v), was))) return false;
          todo.push(() => { n.rest = { ...n.rest, [k]: is }; });
        }
      }
      for (const id in painted) {
        const m = materials.find(m => m.name === id), p = m?.pbrMetallicRoughness, all = painted[id];
        if (!p) return false;
        for (const [path, name, none] of [["base_color", "baseColorFactor", [1, 1, 1, 1]], ["roughness", "roughnessFactor", 1], ["metallic", "metallicFactor", 1]]) if (all[path]) {
          const [was, is] = all[path];
          if (!near([p[name] ?? none].flat(), [was].flat()) || was[3] !== is[3]) return false;
          todo.push(() => { p[name] = is; });
        }
      }
      todo.forEach(f => f());
      loose(); posed = -1; was = "";
      return true;
    },
    keep: () => ({ goal: { ...goal }, camera: api.camera, time, playing, exposure }),
    back: k => {
      Object.assign(goal, k.goal, { camera: -1 }); Object.assign(view, goal);
      view.camera = k.camera === null ? -1 : cameras.findIndex(c => c.name === k.camera);
      spin = false; time = Math.min(k.time, api.end); posed = -1; meter(); play(k.playing);
    },
  };
  $("bar").style.display = $("name").style.display = "none";
  settings.studio = true;
  window.studio = api;
  play(false);
  after();
}
