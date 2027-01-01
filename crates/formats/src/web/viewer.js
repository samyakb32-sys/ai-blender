"use strict";
// Shows one GLB file: turn, zoom, play. WebGL 2, nothing from elsewhere.
(async () => {
const $ = id => document.getElementById(id);
const settings = JSON.parse($("settings").textContent);
const fail = m => { $("wait").hidden = false; $("wait").textContent = m; };

// ---- 4x4 matrices by columns, vectors, turns -------------------------------------------------
const mul = (a, b, o = new Float32Array(16)) => {
  for (let c = 0; c < 16; c += 4) {
    const x = b[c], y = b[c + 1], z = b[c + 2], w = b[c + 3];
    for (let r = 0; r < 4; r++) o[c + r] = a[r] * x + a[r + 4] * y + a[r + 8] * z + a[r + 12] * w;
  }
  return o;
};
const compose = (t, q, s) => {
  const [x, y, z, w] = q;
  return new Float32Array([
    (1 - 2 * (y * y + z * z)) * s[0], 2 * (x * y + z * w) * s[0], 2 * (x * z - y * w) * s[0], 0,
    2 * (x * y - z * w) * s[1], (1 - 2 * (x * x + z * z)) * s[1], 2 * (y * z + x * w) * s[1], 0,
    2 * (x * z + y * w) * s[2], 2 * (y * z - x * w) * s[2], (1 - 2 * (x * x + y * y)) * s[2], 0,
    t[0], t[1], t[2], 1]);
};
const inverse = m => {
  const o = new Float32Array(16);
  const b00 = m[0] * m[5] - m[1] * m[4], b01 = m[0] * m[6] - m[2] * m[4], b02 = m[0] * m[7] - m[3] * m[4];
  const b03 = m[1] * m[6] - m[2] * m[5], b04 = m[1] * m[7] - m[3] * m[5], b05 = m[2] * m[7] - m[3] * m[6];
  const b06 = m[8] * m[13] - m[9] * m[12], b07 = m[8] * m[14] - m[10] * m[12], b08 = m[8] * m[15] - m[11] * m[12];
  const b09 = m[9] * m[14] - m[10] * m[13], b10 = m[9] * m[15] - m[11] * m[13], b11 = m[10] * m[15] - m[11] * m[14];
  let d = b00 * b11 - b01 * b10 + b02 * b09 + b03 * b08 - b04 * b07 + b05 * b06;
  if (!d) return o;
  d = 1 / d;
  o[0] = (m[5] * b11 - m[6] * b10 + m[7] * b09) * d; o[1] = (m[2] * b10 - m[1] * b11 - m[3] * b09) * d;
  o[2] = (m[13] * b05 - m[14] * b04 + m[15] * b03) * d; o[3] = (m[10] * b04 - m[9] * b05 - m[11] * b03) * d;
  o[4] = (m[6] * b08 - m[4] * b11 - m[7] * b07) * d; o[5] = (m[0] * b11 - m[2] * b08 + m[3] * b07) * d;
  o[6] = (m[14] * b02 - m[12] * b05 - m[15] * b01) * d; o[7] = (m[8] * b05 - m[10] * b02 + m[11] * b01) * d;
  o[8] = (m[4] * b10 - m[5] * b08 + m[7] * b06) * d; o[9] = (m[1] * b08 - m[0] * b10 - m[3] * b06) * d;
  o[10] = (m[12] * b04 - m[13] * b02 + m[15] * b00) * d; o[11] = (m[9] * b02 - m[8] * b04 - m[11] * b00) * d;
  o[12] = (m[5] * b07 - m[4] * b09 - m[6] * b06) * d; o[13] = (m[0] * b09 - m[1] * b07 + m[2] * b06) * d;
  o[14] = (m[13] * b01 - m[12] * b03 - m[14] * b00) * d; o[15] = (m[8] * b03 - m[9] * b01 + m[10] * b00) * d;
  return o;
};
const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const add = (a, b, k = 1) => [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const size = a => Math.hypot(a[0], a[1], a[2]);
const unit = a => { const l = size(a) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };
const point = (m, p) => [0, 1, 2].map(k => m[k] * p[0] + m[k + 4] * p[1] + m[k + 8] * p[2] + m[k + 12]);
const looking = (eye, at, up) => {
  const z = unit(sub(eye, at));
  let x = cross(up, z);
  if (size(x) < 1e-6) x = cross([0, 0, 1], z);
  x = unit(x);
  const y = cross(z, x);
  return new Float32Array([...x, 0, ...y, 0, ...z, 0, ...eye, 1]);
};
const lens = (yfov, aspect, near, far, [x, y] = [0, 0]) => {  // x, y: shifted by so many heights of the picture
  const f = 1 / Math.tan(yfov / 2);
  return new Float32Array([f / aspect, 0, 0, 0, 0, f, 0, 0, 2 * x / aspect, 2 * y, (far + near) / (near - far), -1, 0, 0, 2 * far * near / (near - far), 0]);
};
const flat = (w, h, near, far, [x, y] = [0, 0]) => new Float32Array([1 / w, 0, 0, 0, 0, 1 / h, 0, 0, 0, 0, 2 / (near - far), 0, -2 * x * h / w, -2 * y, (far + near) / (near - far), 1]);
const between = (a, b, t) => {  // two turns, the short way
  let d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
  const s = d < 0 ? -1 : 1;
  d = Math.min(1, d * s);
  let u = 1 - t, v = t * s;
  if (d < 0.9995) {
    const w = Math.acos(d), n = Math.sin(w);
    u = Math.sin(u * w) / n; v = Math.sin(t * w) / n * s;
  }
  const o = [0, 1, 2, 3].map(k => a[k] * u + b[k] * v), l = Math.hypot(...o) || 1;
  return o.map(k => k / l);
};

// ---- the file --------------------------------------------------------------------------------
const bytes = await (async () => {
  if (!window.DecompressionStream) throw Error("this browser is too old");
  const text = atob($("model").textContent.trim());
  const packed = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) packed[i] = text.charCodeAt(i);
  $("model").textContent = "";
  return new Uint8Array(await new Response(new Blob([packed]).stream().pipeThrough(new DecompressionStream("deflate"))).arrayBuffer());
})();
const jsonLength = new DataView(bytes.buffer).getUint32(12, true);
const doc = JSON.parse(new TextDecoder().decode(bytes.subarray(20, 20 + jsonLength)));
const binAt = 20 + jsonLength + 8;
const list = k => doc[k] || [];
const WIDTH = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4, MAT4: 16 };
const unpack = (p, count, w) => {  // planes of bytes back to numbers: see `pack` in web.rs
  const n = count * w, raw = p.as === "bits";
  const all = p.bytes === 3 ? 0xffffff : -1, whole = p.bytes > 2 ? new Uint32Array(n) : p.bytes === 2 ? new Uint16Array(n) : new Uint8Array(n);
  let at = binAt + p.at;
  for (let c = 0; c < w; c++) {
    for (let b = 0; b < p.bytes; b++) for (let i = c; i < n; i += w) whole[i] |= bytes[at++] << (8 * b);
    if (raw) continue;
    let last = 0;
    for (let i = c; i < n; i += w) { const v = whole[i]; last = whole[i] = (last + ((v >>> 1) ^ -(v & 1))) & all; }
  }
  if (raw) return new Float32Array(whole.buffer);
  if (/^u\d+$/.test(p.as)) return whole;
  const out = new Float32Array(n), from = p.as === "normal" ? new Int16Array(whole.buffer) : whole;
  const step = p.step || 1 / { normal: 2047, weight: 1023, u16n: 65535 }[p.as];
  for (let i = 0; i < n; i++) out[i] = from[i] * step + (p.low ? p.low[i % w] : 0);
  return out;
};
const kept = new Map();
const numbers = i => {  // an accessor as numbers
  if (kept.has(i)) return kept.get(i);
  const a = list("accessors")[i], w = WIDTH[a.type];
  const out = a.pack ? unpack(a.pack, a.count, w) : new Float32Array(a.count * w);
  if (a.sparse) {
    const to = unpack(a.sparse.values, a.sparse.count, w);
    unpack(a.sparse.indices, a.sparse.count, 1).forEach((k, j) => { for (let c = 0; c < w; c++) out[k * w + c] = to[j * w + c]; });
  }
  kept.set(i, out);
  return out;
};

const nodes = list("nodes").map((n, index) => {
  const o = { index, name: n.name || "", children: n.children || [], mesh: n.mesh, skin: n.skin, camera: n.camera, up: -1, world: new Float32Array(16),
    light: n.extensions?.KHR_lights_punctual?.light, t: n.translation || [0, 0, 0], q: n.rotation || [0, 0, 0, 1], s: n.scale || [1, 1, 1], m: n.matrix };
  o.rest = { t: o.t, q: o.q, s: o.s };
  o.w = o.restW = n.weights || list("meshes")[n.mesh]?.weights || [];
  return o;
});
nodes.forEach((n, i) => n.children.forEach(c => { nodes[c].up = i; }));
const order = [];
{
  const open = nodes.filter(n => n.up < 0).map(n => n.index).reverse();
  while (open.length) { const i = open.pop(); order.push(i); open.push(...nodes[i].children); }
}
const place = () => {
  for (const i of order) {
    const n = nodes[i], own = n.m || compose(n.t, n.q, n.s);
    if (n.up < 0) n.world.set(own); else mul(nodes[n.up].world, own, n.world);
  }
};

// ---- movement --------------------------------------------------------------------------------
const follow = path => {  // "/materials/0/emissiveFactor": where it is and its last step
  const parts = path.split("/").slice(1);
  let at = doc;
  for (const p of parts.slice(0, -1)) {
    if (at[p] === undefined) at[p] = {};
    at = at[p];
  }
  return [at, parts[parts.length - 1]];
};
const clips = list("animations").map(a => {
  let end = 0;
  const channels = a.channels.map(c => {
    const s = a.samplers[c.sampler], times = numbers(s.input), values = numbers(s.output), cubic = s.interpolation === "CUBICSPLINE";
    end = Math.max(end, times[times.length - 1]);
    const path = c.target.path, pointer = c.target.extensions?.KHR_animation_pointer?.pointer;
    return { node: nodes[c.target.node], path, times, values, how: s.interpolation || "LINEAR", width: values.length / times.length / (cubic ? 3 : 1), to: pointer && follow(pointer) };
  });
  return { name: a.name || "", channels, end };
});
const sample = (c, t) => {
  const T = c.times, w = c.width, V = c.values, last = T.length - 1, cubic = c.how === "CUBICSPLINE";
  const at = k => Array.from(V.subarray((cubic ? 3 * k + 1 : k) * w, (cubic ? 3 * k + 1 : k) * w + w));
  if (t <= T[0]) return at(0);
  if (t >= T[last]) return at(last);
  let lo = 0, hi = last;
  while (hi - lo > 1) { const m = (lo + hi) >> 1; if (T[m] <= t) lo = m; else hi = m; }
  if (c.how === "STEP") return at(lo);
  const d = T[hi] - T[lo], u = (t - T[lo]) / d, a = at(lo), b = at(hi);
  if (cubic) {
    const u2 = u * u, u3 = u2 * u, out = [];
    for (let k = 0; k < w; k++) out.push((2 * u3 - 3 * u2 + 1) * a[k] + (u3 - 2 * u2 + u) * d * V[(3 * lo + 2) * w + k] + (3 * u2 - 2 * u3) * b[k] + (u3 - u2) * d * V[3 * hi * w + k]);
    if (c.path !== "rotation") return out;
    const l = Math.hypot(...out) || 1;
    return out.map(v => v / l);
  }
  return c.path === "rotation" ? between(a, b, u) : a.map((v, k) => v + (b[k] - v) * u);
};
const pose = (clip, t) => {
  for (const n of nodes) { n.t = n.rest.t; n.q = n.rest.q; n.s = n.rest.s; n.w = n.restW; }
  for (const c of clip ? clip.channels : []) {
    const v = sample(c, t);
    if (c.to) c.to[0][c.to[1]] = v.length === 1 ? v[0] : v;
    else if (!c.node) continue;
    else if (c.path === "translation") c.node.t = v;
    else if (c.path === "rotation") c.node.q = v;
    else if (c.path === "scale") c.node.s = v;
    else if (c.path === "weights") c.node.w = v;
  }
  place();
};

// ---- WebGL -----------------------------------------------------------------------------------
const canvas = $("view");
const gl = canvas.getContext("webgl2", { antialias: true, alpha: false, powerPreference: "high-performance" });
if (!gl) return fail("This browser cannot show 3D (it has no WebGL 2).");
canvas.addEventListener("webglcontextlost", e => { e.preventDefault(); fail("The 3D view was stopped to save memory. Load the page again."); });
const LIGHTS = 8;
const VERTEX = `#version 300 es
precision highp float; precision highp sampler2D;
layout(location=0) in vec3 position; layout(location=1) in vec3 normal; layout(location=2) in vec2 uv; layout(location=3) in vec4 tint;
layout(location=4) in vec4 joints; layout(location=5) in vec4 weights; layout(location=6) in mat4 place; layout(location=10) in float who;
uniform mat4 seen; uniform bool skinned; uniform int first; uniform sampler2D bones;
centroid out vec3 P; centroid out vec3 N; centroid out vec2 U; centroid out vec4 C; flat out float W; out vec2 spread;
mat4 bone(float j){int i=(int(j)+first)*4;return mat4(texelFetch(bones,ivec2(i&1023,i>>10),0),texelFetch(bones,ivec2((i+1)&1023,(i+1)>>10),0),texelFetch(bones,ivec2((i+2)&1023,(i+2)>>10),0),texelFetch(bones,ivec2((i+3)&1023,(i+3)>>10),0));}
void main(){
  mat4 m=place;
  if(skinned){vec4 w=weights/dot(weights,vec4(1.));m=bone(joints.x)*w.x+bone(joints.y)*w.y+bone(joints.z)*w.z+bone(joints.w)*w.w;}
  vec4 p=m*vec4(position,1.); P=p.xyz;
  mat3 n=mat3(m); N=mat3(cross(n[1],n[2]),cross(n[2],n[0]),cross(n[0],n[1]))*normal*sign(determinant(n));
  U=spread=uv; C=tint; W=who; gl_Position=seen*p;
}`;
// Light from all around, with no picture: how bright it is that way, blurred for rough things.
const AROUND = `
uniform int look; uniform vec3 zenith, horizon, below; uniform vec3 sunWay; uniform float sunGlow;
float box(float v,float a,float b,float r){return smoothstep(a-r,a+r,v)*(1.-smoothstep(b-r,b+r,v));}
vec3 around(vec3 d,float rough){
  float soft=.02+rough*.9; float up=smoothstep(-soft,soft,d.y);
  vec3 sky=mix(horizon,zenith,pow(clamp(d.y*(1.-rough*.5)+rough*.25,0.,1.),.55));
  vec3 c=mix(mix(horizon*.85,below,smoothstep(0.,.5+rough*.3,-d.y)),sky,up);
  if(look==1){ // a studio: a large soft light above, one at each side
    float r=.03+rough*.7, k=1./(1.+rough*3.);
    float yaw=atan(d.x,d.z);
    c+=zenith*3.*k*box(d.y,.62,.93,r)*box(abs(yaw),-1.,2.2,r+.1);
    c+=zenith*2.2*k*box(d.y,-.05,.55,r)*box(abs(yaw-.9),-1.,.28,r)+zenith*1.6*k*box(d.y,-.05,.6,r)*box(abs(yaw+1.6),-1.,.3,r);
  }else{ float g=max(dot(d,sunWay),0.); c+=sunGlow*horizon*pow(g,mix(60.,3.,rough)); }
  return c;
}`;
const TONE = `
uniform float exposure; uniform int tone;
vec3 curve(vec3 c){
  c*=exposure;
  if(tone==0){ // a film curve that keeps hues
    mat3 a=mat3(.59719,.076,.0284,.35458,.90834,.13383,.04823,.01566,.83777), b=mat3(1.60475,-.10208,-.00327,-.53108,1.10813,-.07276,-.07367,-.00605,1.07602);
    c=a*c*1.15; c=(c*(c+.0245786)-.000090537)/(c*(.983729*c+.432951)+.238081); c=b*c;
  }else if(tone==3)c=c*(2.51*c+.03)/(c*(2.43*c+.59)+.14); // as in our renders
  else if(tone==1){ float p=max(c.r,max(c.g,c.b)); if(p>.76){float n=1.-.0576/(p+.24-.76); c*=n/p; c=mix(vec3(n),c,1./(1.+.15*(p-n)));} }
  c=clamp(c,0.,1.);
  return mix(c*12.92,1.055*pow(c,vec3(1./2.4))-.055,step(.0031308,c));
}
uniform bool metering;
vec4 shown(vec3 c,float a){
  if(metering){float l=dot(c,vec3(.2126,.7152,.0722));return vec4(vec3(clamp((log2(max(l,1e-6))+20.)/40.,0.,1.)),1.);}
  c=curve(c); c+=(fract(sin(dot(gl_FragCoord.xy,vec2(12.9898,78.233)))*43758.5453)-.5)/255.;
  return vec4(c*a,a);
}`;
const FRAGMENT = `#version 300 es
precision highp float; precision highp sampler2D; precision highp sampler2DShadow;
centroid in vec3 P; centroid in vec3 N; centroid in vec2 U; centroid in vec4 C; flat in float W; in vec2 spread; out vec4 color;
uniform vec3 eye; uniform bool straight; uniform vec3 ahead;
uniform vec4 base; uniform vec3 glow; uniform vec4 surface; /* metal, rough, reflectance, coat */
uniform vec4 clear; /* see-through, coat roughness, cut-out, normal strength */
uniform vec3 through; uniform vec3 fuzz; uniform float occlusion;
uniform int has; uniform sampler2D baseMap, metalMap, normalMap, glowMap, occlusionMap;
uniform mat3 uvs[5];
uniform vec4 lampAt[${LIGHTS}]; uniform vec4 lampColor[${LIGHTS}]; uniform vec4 lampWay[${LIGHTS}]; uniform vec2 lampCone[${LIGHTS}]; uniform int lamps;
uniform sampler2DShadow sunMap, skyMap; uniform mat4 sunSeen, skySeen; uniform float texel; uniform int shaded; uniform float skyShade;
uniform mediump sampler2DArray viewMap; uniform vec3 viewAt[12]; uniform int views; uniform float viewScale; uniform bool baked; uniform int live; uniform sampler2DShadow liveMap, liveSun; uniform mat4 liveSeen;
${AROUND}${TONE}
// What was seen from the nearest places that see this one, in place of a guessed sky.
ivec2 from; vec2 much;
vec4 seenFrom(int i,vec3 d,int k){return texture(viewMap,vec3(atan(d.z,d.x)/6.28318531,acos(clamp(d.y,-1.,1.))/3.14159265,float(i*4+k)));}
void nearest(vec3 p){
  from=ivec2(0); much=vec2(0.);
  for(int i=0;i<views;i++){
    vec3 d=p-viewAt[i]; float q=length(d),s=seenFrom(i,d/max(q,1e-4),0).a; float w=(smoothstep(1.3,1.02,q/max(s,1e-4))+1e-5)/(q*q*q+1e-3);
    if(w>much.x){much.y=much.x;from.y=from.x;much.x=w;from.x=i;}else if(w>much.y){much.y=w;from.y=i;}
  }
  much/=max(much.x+much.y,1e-20);
}
vec3 light(vec3 d,float rough){
  if(views==0)return around(d,rough);
  float k=clamp(rough,0.,1.)*3.; int a=int(min(k,2.)); float u=k-float(a);
  vec3 c=vec3(0.);
  for(int j=0;j<2;j++)if(much[j]>.001)c+=much[j]*mix(seenFrom(from[j],d,a).rgb,seenFrom(from[j],d,a+1).rgb,u);
  return c*viewScale;
}
float under(vec3 p,vec3 n){ // what moves stands above and takes some of the light kept here
  vec4 q=liveSeen*vec4(p+n*texel*2.,1.); vec3 s=q.xyz*.5+.5; if(any(greaterThan(abs(q.xyz),vec3(1.))))return 1.;
  float o=0.,a=fract(52.9829189*fract(dot(gl_FragCoord.xy,vec2(.06711056,.00583715))))*6.2832,wide=.14*length(vec3(liveSeen[0][0],liveSeen[1][0],liveSeen[2][0]))*.5;
  for(int i=0;i<16;i++){float r=sqrt((float(i)+.5)/16.)*wide,t=a+float(i)*2.39996;o+=texture(liveMap,vec3(s.xy+r*vec2(cos(t),sin(t)),s.z-.0008));}
  return mix(1.,o/16.,.5*max(n.y,0.));
}
vec2 at(int k){return (uvs[k]*vec3(U,1.)).xy;}
// How fine a picture is read goes by this: U jumps at the edges of things, where it stays inside.
#define seen(m,k) textureGrad(m,at(k),mat2(uvs[k])*dFdx(spread),mat2(uvs[k])*dFdy(spread))
float turnBy(){return fract(52.9829189*fract(dot(gl_FragCoord.xy,vec2(.06711056,.00583715))))*6.2832;}
float sun(vec3 p,vec3 n){
  vec4 q=sunSeen*vec4(p+n*texel*2.,1.); vec3 s=q.xyz*.5+.5; if(any(greaterThan(abs(q.xyz),vec3(1.))))return 1.;
  float o=0.,a=turnBy();
  for(int i=0;i<12;i++){float r=sqrt((float(i)+.5)/12.)*2.2/float(textureSize(sunMap,0).x),t=a+float(i)*2.39996;vec3 w=vec3(s.xy+r*vec2(cos(t),sin(t)),s.z-.0004);o+=texture(sunMap,w)*(live>0?texture(liveSun,w):1.);}
  return o/12.;
}
float taken(vec3 p,vec3 n){ // how much of the sunlight that falls here something that moves keeps away
  vec4 q=sunSeen*vec4(p+n*texel*2.,1.); vec3 s=q.xyz*.5+.5; if(any(greaterThan(abs(q.xyz),vec3(1.))))return 0.;
  float o=0.,a=turnBy();
  for(int i=0;i<12;i++){float r=sqrt((float(i)+.5)/12.)*2.2/float(textureSize(sunMap,0).x),t=a+float(i)*2.39996;vec3 w=vec3(s.xy+r*vec2(cos(t),sin(t)),s.z-.0004);o+=texture(sunMap,w)*(1.-texture(liveSun,w));}
  return o/12.;
}
float open(vec3 p,vec3 n){ // how much of the sky it sees, from a depth picture taken from above
  vec4 q=skySeen*vec4(p+n*texel*3.,1.); vec3 s=q.xyz*.5+.5; if(any(greaterThan(abs(q.xyz),vec3(1.))))return 1.;
  float o=0.,a=turnBy();
  for(int i=0;i<24;i++){float r=sqrt((float(i)+.5)/24.)*.045,t=a+float(i)*2.39996;o+=texture(skyMap,vec3(s.xy+r*vec2(cos(t),sin(t)),s.z-.001-r*.12));}
  return o/24.;
}
float D(float nh,float a){float d=(nh*a-nh)*nh+1.;return a/(3.14159*d*d);}
float V(float nv,float nl,float a){return .5/(nl*sqrt(nv*nv*(1.-a)+a)+nv*sqrt(nl*nl*(1.-a)+a)+1e-5);}
vec2 split(float nv,float r){vec4 c=r*vec4(-1.,-.0275,-.572,.022)+vec4(1.,.0425,1.04,-.04);float a=min(c.x*c.x,exp2(-9.28*nv))*c.x+c.y;return vec2(-1.04,1.04)*a+c.zw;}
void main(){
  vec4 b=base*C; if((has&1)!=0)b*=seen(baseMap,0);
  if(clear.z>0.){ if(b.a<clear.z)discard; b.a=1.; }
  vec3 v=straight?-ahead:normalize(eye-P), n=normalize(N), g=n;
  if(!gl_FrontFacing){n=-n;g=-g;}
  float metal=surface.x, rough=surface.y;
  if((has&2)!=0){vec4 m=seen(metalMap,1);metal*=m.b;rough*=m.g;}
  if((has&4)!=0){
    vec2 t=at(2); vec3 dp=dFdx(P),dq=dFdy(P); vec2 du=dFdx(t),dv=dFdy(t);
    vec3 x=cross(dq,n)*du.x+cross(n,dp)*dv.x, y=cross(dq,n)*du.y+cross(n,dp)*dv.y; float k=max(dot(x,x),dot(y,y));
    if(k>0.){k=inversesqrt(k);vec3 m=seen(normalMap,2).xyz*2.-1.;m.xy*=clear.w;n=normalize(mat3(x*k,-y*k,n)*m);}
  }
  float o=1.; if((has&16)!=0)o=1.+occlusion*(seen(occlusionMap,4).r-1.);
  vec3 dn=fwidth(n); rough=clamp(sqrt(rough*rough+min(.25*dot(dn,dn),.18)),.045,1.);
  float a=rough*rough*rough*rough, nv=max(dot(n,v),1e-3), coat=surface.w, ca=pow(clamp(clear.y,.05,1.),4.);
  vec3 f0=mix(vec3(surface.z),b.rgb,metal), body=b.rgb*(1.-metal);
  float see=clear.x*(1.-metal);
  vec3 matte=vec3(0.), shine=vec3(0.);
  if(views>0)nearest(P+g*texel*2.);
  float up=views>0?1.:open(P,g), sky=mix(1.-skyShade,1.,up);
  for(int i=0;i<lamps;i++){
    vec3 l; float e=1.;
    if(lampAt[i].w==0.)l=-lampWay[i].xyz; else{
      vec3 d=lampAt[i].xyz-P; float q=dot(d,d); l=d/sqrt(q); e=1./max(q,.0001);
      if(lampColor[i].w>0.){float f=q/(lampColor[i].w*lampColor[i].w);f=clamp(1.-f*f,0.,1.);e*=f*f;}
      if(lampAt[i].w==2.)e*=pow(clamp((dot(-l,lampWay[i].xyz)-lampCone[i].y)/max(lampCone[i].x-lampCone[i].y,1e-4),0.,1.),2.);
    }
    float nl=dot(n,l); if(nl<=0.||e<=0.)continue;
    if(i==0&&shaded>0)e*=sun(P,g);
    vec3 h=normalize(l+v); float nh=max(dot(n,h),0.),vh=max(dot(v,h),0.); vec3 light=lampColor[i].rgb*e*nl;
    vec3 f=f0+(1.-f0)*pow(1.-vh,5.); float fc=coat*(.04+.96*pow(1.-vh,5.));
    matte+=light*(1.-f)*(1.-fc)/3.14159; shine+=light*(f*D(nh,a)*V(nv,nl,a)*(1.-fc)+fc*D(nh,ca)*V(nv,nl,ca));
  }
  vec3 r=reflect(-v,n); vec2 s=split(nv,rough); vec3 f=f0*s.x+s.y; float fc=coat*(.04+.96*pow(1.-nv,5.));
  vec3 air=light(n,1.); // under a roof the light comes from walls, not from the blue sky
  if(views==0)air=mix(dot(air,vec3(.2126,.7152,.0722))*vec3(1.03,1.,.95),air,.25+.75*up);
  matte+=air*(1.-f)*(1.-fc)*sky*o;
  float hid=mix(sky,1.,.35*(1.-rough))*o;
  shine+=(light(r,rough)*f*(1.-fc)+light(r,clear.y)*fc)*hid;
  shine+=fuzz*pow(1.-nv,3.)*air*sky;
  vec3 e=glow; if((has&8)!=0)e*=seen(glowMap,3).rgb;
  if(baked&&live>0){
    e*=under(P,g);
    if(shaded>0){ // the light kept here is the sun's and all the rest: what is left without the sun
      float nl=dot(n,-lampWay[0].xyz);
      if(nl>0.){vec3 s=lampColor[0].rgb*nl/3.14159*taken(P,g);e*=1.-s/max(lampColor[0].rgb*nl/3.14159+light(n,1.),vec3(1e-6));}
    }
  }
  vec3 c=body*matte*(1.-see)+shine+e; float alpha=b.a;
  if(see>0.){ // glass: what is behind shows through, tinted; its shine stays
    float left=1.-see*(1.-.25*pow(1.-nv,4.)); vec3 t=b.rgb*through;
    float dark=1.-dot(t,vec3(.2126,.7152,.0722)); alpha=clamp(max(left,dark*.85)+dot(f,vec3(.333))*.5,0.,1.);
    c=body*matte*(1.-see)+shine+e+t*light(-v,rough)*dark*.35*see;
    vec4 z=shown(c/max(alpha,.05),1.); color=vec4(z.rgb*alpha,alpha); return;
  }
  color=shown(c,alpha);
}`;
const SHADOW = `#version 300 es
precision highp float; centroid in vec2 U; centroid in vec4 C; centroid in vec3 P; centroid in vec3 N; flat in float W; uniform vec4 base; uniform vec4 clear; uniform int has; uniform sampler2D baseMap; uniform mat3 uvs[5];
void main(){ if(clear.z>0.){float a=base.a*C.a; if((has&1)!=0)a*=texture(baseMap,(uvs[0]*vec3(U,1.)).xy).a; if(a<clear.z)discard;} }`;
const PICK = `#version 300 es
precision highp float; flat in float W; centroid in vec2 U; centroid in vec4 C; centroid in vec3 P; centroid in vec3 N; out vec4 color;
void main(){float i=W+1.; color=vec4(mod(i,256.),mod(floor(i/256.),256.),floor(i/65536.),255.)/255.;}`;
const BACK = `#version 300 es
void main(){gl_Position=vec4(vec2(gl_VertexID&1,gl_VertexID>>1)*4.-1.,.99999,1.);}`;
const BACKGROUND = `#version 300 es
precision highp float; out vec4 color; uniform mat4 unseen; uniform vec2 pixels; uniform bool plain; uniform vec3 paint;
${AROUND}${TONE}
void main(){
  if(plain){color=vec4(paint,1.);return;}
  vec4 p=unseen*vec4(gl_FragCoord.xy/pixels*2.-1.,1.,1.),q=unseen*vec4(gl_FragCoord.xy/pixels*2.-1.,-1.,1.); vec3 d=normalize(p.xyz/p.w-q.xyz/q.w);
  vec3 c=look==1?mix(below,horizon,smoothstep(-.6,.5,d.y))*.75:around(d,0.);
  color=shown(c,1.);
}`;
const GROUND = `#version 300 es
precision highp float; precision highp sampler2DShadow; centroid in vec3 P; centroid in vec3 N; centroid in vec2 U; centroid in vec4 C; flat in float W; out vec4 color;
uniform sampler2DShadow sunMap, skyMap, liveSun; uniform int live; uniform mat4 sunSeen, skySeen; uniform vec3 middle; uniform float reach; uniform float skyShade; uniform int shaded; uniform float sunShare;
void main(){
  float a=fract(52.9829189*fract(dot(gl_FragCoord.xy,vec2(.06711056,.00583715))))*6.2832,s=1.,k=1.;
  vec4 q=sunSeen*vec4(P,1.),w=skySeen*vec4(P,1.);
  if(all(lessThan(abs(q.xyz),vec3(1.)))){s=0.;for(int i=0;i<12;i++){float r=sqrt((float(i)+.5)/12.)*3./float(textureSize(sunMap,0).x),t=a+float(i)*2.39996;vec3 l=vec3(q.xy*.5+.5+r*vec2(cos(t),sin(t)),q.z*.5+.4994);s+=texture(sunMap,l)*(live>0?texture(liveSun,l):1.);}s/=12.;}
  if(all(lessThan(abs(w.xyz),vec3(1.)))){k=0.;for(int i=0;i<16;i++){float r=sqrt((float(i)+.5)/16.)*.05,t=a+float(i)*2.39996;k+=texture(skyMap,vec3(w.xy*.5+.5+r*vec2(cos(t),sin(t)),w.z*.5+.499-r*.05));}k/=16.;}
  float light=mix(1.-skyShade,1.,k)*(1.-sunShare)+s*sunShare;
  color=vec4(0.,0.,0.,(1.-light)*.8*(1.-smoothstep(reach*.6,reach,distance(P,middle))));
}`;
const program = (v, f) => {
  const p = gl.createProgram();
  for (const [kind, text] of [[gl.VERTEX_SHADER, v], [gl.FRAGMENT_SHADER, f]]) {
    const s = gl.createShader(kind);
    gl.shaderSource(s, text); gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS) && !gl.isContextLost()) throw Error(gl.getShaderInfoLog(s));
    gl.attachShader(p, s);
  }
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS) && !gl.isContextLost()) throw Error(gl.getProgramInfoLog(p));
  const u = {};
  for (let i = 0; i < gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS); i++) {
    const n = gl.getActiveUniform(p, i).name;
    u[n.replace(/\[0\]$/, "")] = gl.getUniformLocation(p, n);
  }
  return { p, u };
};
const main = program(VERTEX, FRAGMENT), shadow = program(VERTEX, SHADOW), pick = program(VERTEX, PICK), back = program(BACK, BACKGROUND), ground = program(VERTEX, GROUND);
const SLOTS = ["baseMap", "metalMap", "normalMap", "glowMap", "occlusionMap"];
for (const s of [main, shadow]) {
  gl.useProgram(s.p);
  SLOTS.forEach((n, i) => s.u[n] && gl.uniform1i(s.u[n], i));
}
for (const s of [main, shadow, pick, ground]) { gl.useProgram(s.p); if (s.u.bones) gl.uniform1i(s.u.bones, 5); if (s.u.sunMap) { gl.uniform1i(s.u.sunMap, 6); gl.uniform1i(s.u.skyMap, 7); } if (s.u.viewMap) { gl.uniform1i(s.u.viewMap, 8); gl.uniform1i(s.u.liveMap, 9); } if (s.u.liveSun) gl.uniform1i(s.u.liveSun, 10); }

// ---- pictures and materials ------------------------------------------------------------------
const white = gl.createTexture();
gl.bindTexture(gl.TEXTURE_2D, white);
gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([255, 255, 255, 255]));
const pictures = new Map();
const most = Math.min(gl.getParameter(gl.MAX_TEXTURE_SIZE), 4096), wide = gl.getExtension("EXT_texture_filter_anisotropic");
const loading = [];
const picture = (index, colour) => {
  const key = index + (colour ? "c" : "n");
  if (pictures.has(key)) return pictures.get(key);
  const slot = { t: white };
  pictures.set(key, slot);
  const t = list("textures")[index], image = list("images")[t.source], s = list("samplers")[t.sampler] || {}, from = binAt + image.pack[0];
  const blob = new Blob([bytes.subarray(from, from + image.pack[1])], { type: image.mimeType });
  loading.push(createImageBitmap(blob, { colorSpaceConversion: "none", premultiplyAlpha: "none" }).then(async bitmap => {
    const k = most / Math.max(bitmap.width, bitmap.height);
    if (k < 1) bitmap = await createImageBitmap(bitmap, { resizeWidth: Math.max(1, bitmap.width * k | 0), resizeHeight: Math.max(1, bitmap.height * k | 0) });
    slot.t = gl.createTexture();
    gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, slot.t);
    gl.texImage2D(gl.TEXTURE_2D, 0, colour ? gl.SRGB8_ALPHA8 : gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, bitmap);
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, s.wrapS || gl.REPEAT);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, s.wrapT || gl.REPEAT);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, s.magFilter || gl.LINEAR);
    if (wide) gl.texParameterf(gl.TEXTURE_2D, wide.TEXTURE_MAX_ANISOTROPY_EXT, 8);
    bitmap.close();
  }).catch(() => {}));
  return slot;
};
const uvMatrix = info => {
  const t = info?.extensions?.KHR_texture_transform || {}, [ox, oy] = t.offset || [0, 0], [sx, sy] = t.scale || [1, 1], c = Math.cos(t.rotation || 0), s = Math.sin(t.rotation || 0);
  return [c * sx, -s * sx, 0, s * sy, c * sy, 0, ox, oy, 1];
};
const wearing = m => {  // numbers of a material, read anew each time as they may be moving
  const p = m.pbrMetallicRoughness || {}, x = m.extensions || {}, ior = x.KHR_materials_ior?.ior ?? 1.5, r = ((ior - 1) / (ior + 1)) ** 2;
  const maps = [p.baseColorTexture, p.metallicRoughnessTexture, m.normalTexture, m.emissiveTexture, m.occlusionTexture];
  const see = x.KHR_materials_transmission?.transmissionFactor || 0, strength = x.KHR_materials_emissive_strength?.emissiveStrength ?? 1;
  const volume = x.KHR_materials_volume, thick = volume?.thicknessFactor || 0, tint = volume?.attenuationColor || [1, 1, 1], far = volume?.attenuationDistance || Infinity;
  const base = p.baseColorFactor || [1, 1, 1, 1];
  return { maps, base: m.alphaMode === "BLEND" || m.alphaMode === "MASK" ? base : [base[0], base[1], base[2], 1],
    glow: (m.emissiveFactor || [0, 0, 0]).map(v => v * strength),
    surface: [p.metallicFactor ?? 1, p.roughnessFactor ?? 1, r, x.KHR_materials_clearcoat?.clearcoatFactor || 0],
    clear: [see, x.KHR_materials_clearcoat?.clearcoatRoughnessFactor || 0, m.alphaMode === "MASK" ? m.alphaCutoff ?? 0.5 : 0, m.normalTexture?.scale ?? 1],
    through: tint.map(v => Math.pow(Math.max(v, 1e-4), far === Infinity ? 0 : thick / far)), fuzz: x.KHR_materials_sheen?.sheenColorFactor || [0, 0, 0],
    occlusion: m.occlusionTexture?.strength ?? 1 };
};
const materials = [...list("materials"), {}];

// ---- shapes ----------------------------------------------------------------------------------
const buffer = (data, target = gl.ARRAY_BUFFER, how = gl.STATIC_DRAW) => { const b = gl.createBuffer(); gl.bindBuffer(target, b); gl.bufferData(target, data, how); return b; };
const attribute = (at, data, width, how) => {
  const b = buffer(data, gl.ARRAY_BUFFER, how), kind = { Float32Array: gl.FLOAT, Uint16Array: gl.UNSIGNED_SHORT, Uint8Array: gl.UNSIGNED_BYTE, Uint32Array: gl.UNSIGNED_INT }[data.constructor.name];
  gl.enableVertexAttribArray(at);
  gl.vertexAttribPointer(at, width, kind, false, 0, 0);
  return b;
};
const facets = (p, idx) => {
  const n = new Float32Array(p.length), count = idx ? idx.length : p.length / 3;
  for (let i = 0; i < count; i += 3) {
    const [a, b, c] = [0, 1, 2].map(k => (idx ? idx[i + k] : i + k) * 3), at = k => [p[k], p[k + 1], p[k + 2]];
    const f = cross(sub(at(b), at(a)), sub(at(c), at(a)));
    for (const k of [a, b, c]) for (let j = 0; j < 3; j++) n[k + j] += f[j];
  }
  return n;
};
const parts = [];  // what is drawn at once: one shape, one material, everywhere it stands
const INSTANCE = 17;
const driven = new Set(clips.flatMap(c => c.channels.map(c => c.node)));
const moves = i => { // itself, or what it hangs on
  const n = nodes[i];
  return n.skin !== undefined || driven.has(n) || (n.mesh !== undefined && list("meshes")[n.mesh].primitives.some(p => p.targets)) || (n.up >= 0 && moves(n.up));
};
const make = (prim, users, alone) => {
  const g = prim.attributes, p = numbers(g.POSITION), idx = prim.indices === undefined ? null : numbers(prim.indices);
  const part = { mode: prim.mode ?? 4, count: idx ? idx.length : p.length / 3, users, skin: alone ? nodes[users[0]].skin : undefined, m: materials[prim.material ?? materials.length - 1], vao: gl.createVertexArray() };
  gl.bindVertexArray(part.vao);
  const n = g.NORMAL === undefined ? facets(p, idx) : numbers(g.NORMAL), targets = alone && prim.targets;
  part.position = attribute(0, p, 3, targets ? gl.DYNAMIC_DRAW : gl.STATIC_DRAW);
  part.normal = attribute(1, n, 3, targets ? gl.DYNAMIC_DRAW : gl.STATIC_DRAW);
  if (g.TEXCOORD_0 !== undefined) attribute(2, numbers(g.TEXCOORD_0), 2);
  if (g.COLOR_0 !== undefined) { const c = numbers(g.COLOR_0); attribute(3, c, WIDTH[list("accessors")[g.COLOR_0].type]); } else gl.vertexAttrib4f(3, 1, 1, 1, 1);
  if (part.skin !== undefined) { attribute(4, numbers(g.JOINTS_0), 4); attribute(5, numbers(g.WEIGHTS_0), 4); }
  part.places = new Float32Array(users.length * INSTANCE);
  part.own = buffer(part.places, gl.ARRAY_BUFFER, gl.DYNAMIC_DRAW);
  for (let k = 0; k < 5; k++) { gl.enableVertexAttribArray(6 + k); gl.vertexAttribPointer(6 + k, k < 4 ? 4 : 1, gl.FLOAT, false, INSTANCE * 4, k * 16); gl.vertexAttribDivisor(6 + k, 1); }
  if (idx) { part.kind = idx instanceof Uint32Array ? gl.UNSIGNED_INT : idx instanceof Uint16Array ? gl.UNSIGNED_SHORT : gl.UNSIGNED_BYTE; buffer(idx, gl.ELEMENT_ARRAY_BUFFER); }
  gl.bindVertexArray(null);
  if (targets) part.change = { p, n, targets: prim.targets, last: "", np: new Float32Array(p), nn: new Float32Array(n) };
  const a = list("accessors")[g.POSITION];
  part.low = a.min || [-1, -1, -1]; part.high = a.max || [1, 1, 1];
  const w = wearing(part.m);
  w.maps.forEach((t, i) => t && picture(t.index, i === 0 || i === 3));
  part.sheer = w.clear[0] > 0 || part.m.alphaMode === "BLEND";
  part.baked = !!settings.views && /_lit\d+_*$/.test(part.m.name || "");
  part.live = users.some(moves);
  parts.push(part);
};
{
  const by = new Map();
  for (const i of order) {
    const n = nodes[i];
    if (n.mesh === undefined) continue;
    if (n.skin !== undefined || list("meshes")[n.mesh].primitives.some(p => p.targets)) list("meshes")[n.mesh].primitives.forEach(p => make(p, [i], true));
    else by.set(n.mesh, [...(by.get(n.mesh) || []), i]);
  }
  for (const [m, users] of by) for (const p of list("meshes")[m].primitives) {
    const m = materials[p.material ?? -1] || {}, sheer = m.alphaMode === "BLEND" || m.extensions?.KHR_materials_transmission;
    if (sheer) users.forEach(u => make(p, [u], false)); // the far ones first
    else if (!settings.views) make(p, users, false);
    else for (const live of [false, true]) { const some = users.filter(u => moves(u) === live); if (some.length) make(p, some, false); }
  }
}
const skins = list("skins").map(s => ({ joints: s.joints, back: s.inverseBindMatrices === undefined ? null : numbers(s.inverseBindMatrices), at: 0 }));
let bones = null, bonesData = null;
{
  let n = 0;
  for (const s of skins) { s.at = n; n += s.joints.length; }
  if (n) {
    const h = Math.ceil(n * 4 / 1024);
    bonesData = new Float32Array(1024 * h * 4);
    bones = gl.createTexture();
    gl.activeTexture(gl.TEXTURE5); gl.bindTexture(gl.TEXTURE_2D, bones);
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA32F, 1024, h);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  }
}
const boxOf = () => {  // of everything as it is now, and of what stands on the ground
  const all = [];
  for (const p of parts) {
    if (p.skin !== undefined) { all.push(skins[p.skin].joints.map(j => [12, 13, 14].map(k => nodes[j].world[k]))); continue; }
    for (const u of p.users) {
      const w = nodes[u].world;
      if (!(Math.abs(w[0]) + Math.abs(w[1]) + Math.abs(w[2]) > 1e-9)) continue;
      all.push([0, 1, 2, 3, 4, 5, 6, 7].map(k => point(w, [k & 1 ? p.high[0] : p.low[0], k & 2 ? p.high[1] : p.low[1], k & 4 ? p.high[2] : p.low[2]])));
    }
  }
  const around = some => {
    const low = [1e9, 1e9, 1e9], high = [-1e9, -1e9, -1e9];
    for (const q of some.flat()) for (let k = 0; k < 3; k++) { low[k] = Math.min(low[k], q[k]); high[k] = Math.max(high[k], q[k]); }
    return low[0] > high[0] ? null : [low, high];
  };
  const flat = q => { const [low, high] = around([q]), s = sub(high, low); return s[1] < 0.03 * Math.min(s[0], s[2]); };
  const box = around(all) || [[-1, 0, -1], [1, 1, 1]], core = around(all.filter(q => !flat(q))) || box;
  return [box, size(sub(core[1], core[0])) < 0.5 * size(sub(box[1], box[0])) ? core : box];
};
const update = () => {  // places, bones and changing shapes to the graphics chip
  for (const p of parts) {
    p.users.forEach((u, i) => { p.places.set(nodes[u].world, i * INSTANCE); p.places[i * INSTANCE + 16] = u; });
    gl.bindBuffer(gl.ARRAY_BUFFER, p.own); gl.bufferSubData(gl.ARRAY_BUFFER, 0, p.places);
    const c = p.change;
    if (!c) continue;
    const w = nodes[p.users[0]].w, on = [];
    c.targets.forEach((t, k) => { if (Math.abs(w[k] || 0) > 1e-5) on.push(k); });
    const now = on.map(k => k + ":" + w[k].toFixed(5)).join();
    if (now === c.last) continue;
    c.last = now;
    c.np.set(c.p); c.nn.set(c.n);
    for (const k of on) for (const [name, to] of [["POSITION", c.np], ["NORMAL", c.nn]]) {
      if (c.targets[k][name] === undefined) continue;
      const d = numbers(c.targets[k][name]), f = w[k];
      for (let i = 0; i < to.length; i++) to[i] += d[i] * f;
    }
    gl.bindBuffer(gl.ARRAY_BUFFER, p.position); gl.bufferSubData(gl.ARRAY_BUFFER, 0, c.np);
    gl.bindBuffer(gl.ARRAY_BUFFER, p.normal); gl.bufferSubData(gl.ARRAY_BUFFER, 0, c.nn);
  }
  if (!bones) return;
  const m = new Float32Array(16);
  for (const s of skins) s.joints.forEach((j, i) => {
    if (s.back) mul(nodes[j].world, s.back.subarray(i * 16, i * 16 + 16), m); else m.set(nodes[j].world);
    bonesData.set(m, (s.at + i) * 16);
  });
  gl.activeTexture(gl.TEXTURE5); gl.bindTexture(gl.TEXTURE_2D, bones);
  gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 1024, bonesData.length / 4096, gl.RGBA, gl.FLOAT, bonesData);
};

// ---- light -----------------------------------------------------------------------------------
const depthMap = n => {
  const t = gl.createTexture(), f = gl.createFramebuffer();
  gl.activeTexture(gl.TEXTURE6); gl.bindTexture(gl.TEXTURE_2D, t);
  gl.texStorage2D(gl.TEXTURE_2D, 1, gl.DEPTH_COMPONENT24, n, n);
  for (const [k, v] of [[gl.TEXTURE_COMPARE_MODE, gl.COMPARE_REF_TO_TEXTURE], [gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
  gl.bindFramebuffer(gl.FRAMEBUFFER, f);
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.TEXTURE_2D, t, 0);
  gl.drawBuffers([gl.NONE]); gl.readBuffer(gl.NONE);
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  return { t, f, n, seen: new Float32Array(16) };
};
const sunMap = depthMap(2048), skyMap = depthMap(512), liveMap = depthMap(settings.views ? 1024 : 1), liveSun = depthMap(settings.views ? 2048 : 1);
// Light found beforehand from some places, in four degrees of blur: see `views` in web.rs.
const probes = (() => {
  const w = 64, h = 32, t = gl.createTexture(), at = settings.views?.at || [];
  gl.activeTexture(gl.TEXTURE8); gl.bindTexture(gl.TEXTURE_2D_ARRAY, t);
  gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.RGBA16F, at.length ? w : 1, at.length ? h : 1, Math.max(at.length * 4, 1));
  for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.REPEAT], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D_ARRAY, k, v);
  if (!at.length) return { t, at };
  const data = atob(settings.views.data), byte = i => data.charCodeAt(i);
  const way = (x, y, w, h) => { const a = (x + 0.5) / w * 2 * Math.PI, b = (y + 0.5) / h * Math.PI; return [Math.cos(a) * Math.sin(b), Math.cos(b), Math.sin(a) * Math.sin(b), Math.sin(b)]; };
  const ways = [], rough = [];
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) ways.push(way(x, y, w, h));
  for (let y = 0; y < 16; y++) for (let x = 0; x < 32; x++) rough.push(way(x, y, 32, 16));
  at.forEach((_, p) => {
    const sharp = new Float32Array(w * h * 4), small = new Float32Array(32 * 16 * 4);
    for (let i = 0; i < w * h; i++) {
      const o = (p * w * h + i) * 5, f = 2 ** (byte(o + 3) - 136);
      for (let c = 0; c < 3; c++) sharp[i * 4 + c] = (byte(o + c) + 0.5) * f;
      sharp[i * 4 + 3] = 2 ** (byte(o + 4) / 10) / 1000;
      for (let c = 0; c < 4; c++) small[((i / w >> 1) * 32 + (i % w >> 1)) * 4 + c] += sharp[i * 4 + c] / 4;
    }
    const put = (k, d) => gl.texSubImage3D(gl.TEXTURE_2D_ARRAY, 0, 0, 0, p * 4 + k, w, h, 1, gl.RGBA, gl.FLOAT, d);
    put(0, sharp);
    [60, 8, 1].forEach((power, k) => {
      const out = new Float32Array(w * h * 4);
      ways.forEach((a, i) => {
        let sum = 0, r = 0, g = 0, b = 0, far = 0;
        for (let j = 0; j < 512; j++) {
          const c = rough[j], d = a[0] * c[0] + a[1] * c[1] + a[2] * c[2];
          if (d <= 0) continue;
          const s = (power === 1 ? d : d ** power) * c[3];
          sum += s; r += small[j * 4] * s; g += small[j * 4 + 1] * s; b += small[j * 4 + 2] * s; far += small[j * 4 + 3] * s;
        }
        out.set([r / sum, g / sum, b / sum, far / sum], i * 4);
      });
      put(k + 1, out);
    });
  });
  return { t, at };
})();
const lampsNow = () => {
  const defs = doc.extensions?.KHR_lights_punctual?.lights || [], out = [];
  for (const n of nodes) {
    if (n.light === undefined) continue;
    const l = defs[n.light], w = n.world, way = unit([-w[8], -w[9], -w[10]]), c = (l.color || [1, 1, 1]).map(v => v * (l.intensity ?? 1));
    if (Math.max(...c) <= 0) continue;
    const cone = [Math.cos(l.spot?.innerConeAngle || 0), Math.cos(l.spot?.outerConeAngle ?? Math.PI / 4)];
    out.push({ kind: { directional: 0, point: 1, spot: 2 }[l.type], at: [w[12], w[13], w[14]], way, c, reach: l.range || 0, cone });
  }
  return out;
};
let air = null;
const lighten = lamps => {  // the light all around, from the preset and how bright the sun is
  const suns = lamps.filter(l => l.kind === 0), lit = suns.reduce((s, l) => s + Math.max(...l.c), 0);
  const tone = l => 0.2126 * l.c[0] + 0.7152 * l.c[1] + 0.0722 * l.c[2];
  const inside = !lit && lamps.length > 0;
  const k = settings.around ?? (lit ? lit * 0.09 : inside ? 6 : 900);
  const sky = settings.look === "sky";
  air = { look: sky ? 0 : 1, k, zenith: sky ? [0.55 * k, 0.8 * k, 1.35 * k] : [k, k, k], horizon: sky ? [1.1 * k, 1.25 * k, 1.4 * k] : [0.8 * k, 0.8 * k, 0.82 * k],
    below: sky ? [0.62 * k, 0.6 * k, 0.55 * k] : [0.32 * k, 0.32 * k, 0.33 * k], sunGlow: suns.length && sky ? 0.8 : 0, sunWay: suns.length ? suns[0].way.map(v => -v) : [0, 1, 0],
    share: suns.length ? tone(suns[0]) / (tone(suns[0]) + k * 3.5) : 0 };
};

// ---- where one looks from --------------------------------------------------------------------
let clip = clips.length ? 0 : -1, time = 0, playing = false, dirty = true, posed = -1;
const view = { at: [0, 0, 0], yaw: 0.6, pitch: 0.25, far: 5, fov: 40 * Math.PI / 180, own: true, camera: -1 };
let box = null, whole = 1, middle = [0, 0, 0], half = [1, 1, 1], near = 1;  // everything, half its size, and of what matters
const aspect = () => canvas.width / canvas.height;
const goal = { ...view };
const frameAll = () => {
  const half = Math.atan(Math.tan(view.fov / 2) * Math.min(1, aspect()));
  Object.assign(goal, { at: middle, yaw: settings.yaw ?? 0.6, pitch: 0.28, far: near / Math.sin(half) * 0.95, own: true, camera: -1 });
};
const fromCamera = i => {  // turning goes on from where a camera stands
  const n = nodes[cameras[i].node], w = n.world, eye = [w[12], w[13], w[14]], way = unit([-w[8], -w[9], -w[10]]);
  const c = list("cameras")[n.camera], to = sub(middle, eye);
  const d = seenAt(eye, way) || Math.max(to[0] * way[0] + to[1] * way[1] + to[2] * way[2], near * 0.1);
  Object.assign(goal, { at: add(eye, way, d), yaw: Math.atan2(-way[0], -way[2]), pitch: Math.asin(-way[1]), far: d, own: true, camera: -1 });
  Object.assign(view, goal, { fov: c.perspective ? c.perspective.yfov : view.fov });
};
const seenAt = (eye, way) => {  // distance to the nearest box ahead
  let best = 0;
  for (const p of parts) for (const u of p.users) {
    if (p.skin !== undefined) continue;
    const back = inverse(nodes[u].world), o = point(back, eye), e = point(back, add(eye, way)), d = sub(e, o);
    let a = 0, b = 1e9;
    for (let k = 0; k < 3; k++) { const x = (p.low[k] - o[k]) / (d[k] || 1e-12), y = (p.high[k] - o[k]) / (d[k] || 1e-12); a = Math.max(a, Math.min(x, y)); b = Math.min(b, Math.max(x, y)); }
    if (a > 0 && a <= b && (!best || a < best)) best = a;
  }
  return best;
};
const cameras = nodes.filter(n => n.camera !== undefined).map(n => ({ node: n.index, name: n.name || "camera" }));
const clear = eye => 0.6 * Math.hypot(...[0, 1, 2].map(k => Math.max(box[0][k] - eye[k], eye[k] - box[1][k], 0)));  // nothing is nearer than this
const eyeNow = () => {
  if (view.camera >= 0) {
    const n = nodes[cameras[view.camera].node], w = new Float32Array(n.world), c = list("cameras")[n.camera], a = aspect(), by = (c.extras && c.extras.lens_shift) || [0, 0];
    for (const k of [0, 4, 8]) { const l = Math.hypot(w[k], w[k + 1], w[k + 2]) || 1; for (let j = 0; j < 3; j++) w[k + j] /= l; }
    if (c.orthographic) { const o = c.orthographic, h = Math.max(o.ymag, o.xmag / a); return { place: w, lens: flat(h * a, h, -whole * 4, o.zfar, by.map(v => v * o.ymag / h)), straight: true }; }
    // As wide as it was made for, also on a phone held upright.
    const y = c.perspective.yfov, want = c.perspective.aspectRatio || 1.5, fov = a < want ? 2 * Math.atan(Math.tan(y / 2) * Math.min(want / a, 2.2)) : y;
    return { place: w, lens: lens(fov, a, Math.max(c.perspective.znear, whole / 5000, clear([w[12], w[13], w[14]])), Math.max(c.perspective.zfar || 0, whole * 6), by.map(v => v * Math.tan(y / 2) / Math.tan(fov / 2))), straight: false };
  }
  const c = Math.cos(view.pitch), way = [Math.sin(view.yaw) * c, Math.sin(view.pitch), Math.cos(view.yaw) * c];
  const eye = add(view.at, way, view.far);
  return { place: looking(eye, view.at, [0, 1, 0]), lens: lens(view.fov, aspect(), Math.max(view.far / 200, whole / 1e5, clear(eye)), view.far + whole * 6), straight: false };
};

// ---- drawing ---------------------------------------------------------------------------------
const wear = (s, p) => {
  const w = wearing(p.m), u = s.u;
  let has = 0;
  w.maps.forEach((t, i) => {
    if (!t) return;
    has |= 1 << i;
    if (!u[SLOTS[i]]) return;
    gl.activeTexture(gl.TEXTURE0 + i); gl.bindTexture(gl.TEXTURE_2D, pictures.get(t.index + (i === 0 || i === 3 ? "c" : "n")).t);
  });
  if (u.uvs) gl.uniformMatrix3fv(u.uvs, false, w.maps.flatMap(uvMatrix));
  gl.uniform4fv(u.base, w.base); gl.uniform4fv(u.clear, w.clear); gl.uniform1i(u.has, has);
  if (u.glow) { gl.uniform3fv(u.glow, w.glow); gl.uniform4fv(u.surface, w.surface); gl.uniform3fv(u.through, w.through); gl.uniform3fv(u.fuzz, w.fuzz); gl.uniform1f(u.occlusion, w.occlusion); gl.uniform1i(u.baked, p.baked ? 1 : 0); }
  gl.disable(gl.CULL_FACE);
};
const draw = (s, p) => {
  gl.uniform1i(s.u.skinned, p.skin !== undefined ? 1 : 0);
  if (p.skin !== undefined) gl.uniform1i(s.u.first, skins[p.skin].at);
  gl.bindVertexArray(p.vao);
  gl.vertexAttrib4f(3, 1, 1, 1, 1);
  if (p.kind) gl.drawElementsInstanced(p.mode, p.count, p.kind, 0, p.users.length); else gl.drawArraysInstanced(p.mode, 0, p.count, p.users.length);
};
const cast = (map, way, up, only) => {  // a depth picture along a light
  const w = eyeNow().place, eye = [w[12], w[13], w[14]], own = view.camera < 0;
  const d = own ? view.far : Math.max(Math.min(size(sub(middle, eye)), whole), near * 0.3);
  // Inside a house its far walls must be in it too; from outside, what one looks at, sharply.
  const inside = Math.hypot(...[0, 1, 2].map(k => Math.max(Math.abs(eye[k] - middle[k]) - half[k], 0))) < 0.05 * near;
  let r = inside ? near * 1.05 : Math.max(d * (own ? 2 : 1.3), whole * 0.005), mid = inside ? middle : own ? view.at : add(eye, [-w[8], -w[9], -w[10]], d * 0.8);
  if (r >= whole) { r = whole; mid = add(box[0], sub(box[1], box[0]), 0.5); }
  const at = looking(add(mid, way, -whole * 2), mid, up);
  mul(flat(r, r, 0, whole * 4), inverse(at), map.seen);
  gl.bindFramebuffer(gl.FRAMEBUFFER, map.f);
  gl.viewport(0, 0, map.n, map.n);
  gl.clear(gl.DEPTH_BUFFER_BIT);
  gl.useProgram(shadow.p);
  gl.uniformMatrix4fv(shadow.u.seen, false, map.seen);
  gl.enable(gl.POLYGON_OFFSET_FILL); gl.polygonOffset(1.5, 3);
  for (const p of parts) {
    if (only !== undefined && p.live !== only) continue;
    if (p.sheer && (p.m.extensions?.KHR_materials_transmission || (p.m.pbrMetallicRoughness?.baseColorFactor?.[3] ?? 1) < 0.5)) continue;
    wear(shadow, p); gl.disable(gl.CULL_FACE); draw(shadow, p);
  }
  gl.disable(gl.POLYGON_OFFSET_FILL);
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  return 2 * r / map.n;
};
const surroundings = u => {
  gl.uniform1i(u.look, air.look); gl.uniform3fv(u.zenith, air.zenith); gl.uniform3fv(u.horizon, air.horizon); gl.uniform3fv(u.below, air.below);
  gl.uniform3fv(u.sunWay, air.sunWay); gl.uniform1f(u.sunGlow, air.sunGlow);
  gl.uniform1f(u.exposure, exposure); gl.uniform1i(u.tone, settings.tone); gl.uniform1i(u.metering, metering ? 1 : 0);
};
let exposure = 1, metering = false;
const floor = (() => {  // a square under everything that only shows shadows
  const vao = gl.createVertexArray();
  gl.bindVertexArray(vao);
  attribute(0, new Float32Array([-1, 0, -1, -1, 0, 1, 1, 0, -1, 1, 0, 1]), 3);
  gl.bindVertexArray(null);
  return vao;
})();
const paint = (w, h) => {
  const lamps = lampsNow();
  lighten(lamps);
  lamps.sort((a, b) => (a.kind !== 0) - (b.kind !== 0) || (a.kind === 0 ? Math.max(...b.c) - Math.max(...a.c) : Math.max(...b.c) / (1 + size(sub(b.at, view.at)) ** 2) - Math.max(...a.c) / (1 + size(sub(a.at, view.at)) ** 2)));
  const use = lamps.slice(0, LIGHTS), hasSun = use[0]?.kind === 0;
  gl.enable(gl.DEPTH_TEST); gl.depthMask(true); gl.disable(gl.BLEND);
  const live = probes.at.length && parts.some(p => p.live && !p.sheer) ? 1 : 0;
  // With kept light, what moves has a shadow picture of its own: it shades surfaces that know the rest.
  const sunWay = hasSun ? use[0].way : [0, -1, 0];
  const texel = cast(sunMap, sunWay, [0, 1, 0], live ? false : undefined);
  cast(skyMap, [0, -1, 0], [0, 0, 1]);
  if (live) { cast(liveMap, [0, -1, 0], [0, 0, 1], true); cast(liveSun, sunWay, [0, 1, 0], true); }
  const e = eyeNow(), seen = mul(e.lens, inverse(e.place)), eye = [e.place[12], e.place[13], e.place[14]];
  gl.bindFramebuffer(gl.FRAMEBUFFER, target);
  gl.viewport(0, 0, w, h);
  gl.clearColor(0, 0, 0, 1); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
  gl.activeTexture(gl.TEXTURE6); gl.bindTexture(gl.TEXTURE_2D, sunMap.t); gl.activeTexture(gl.TEXTURE7); gl.bindTexture(gl.TEXTURE_2D, skyMap.t);
  gl.activeTexture(gl.TEXTURE8); gl.bindTexture(gl.TEXTURE_2D_ARRAY, probes.t); gl.activeTexture(gl.TEXTURE9); gl.bindTexture(gl.TEXTURE_2D, liveMap.t);
  gl.activeTexture(gl.TEXTURE10); gl.bindTexture(gl.TEXTURE_2D, liveSun.t);
  gl.useProgram(back.p);
  surroundings(back.u);
  gl.uniformMatrix4fv(back.u.unseen, false, inverse(seen)); gl.uniform2f(back.u.pixels, w, h);
  gl.uniform1i(back.u.plain, settings.background ? 1 : 0); gl.uniform3fv(back.u.paint, settings.background || [0, 0, 0]);
  gl.disable(gl.DEPTH_TEST); gl.disable(gl.CULL_FACE); gl.bindVertexArray(null); if (!metering) gl.drawArrays(gl.TRIANGLES, 0, 3); gl.enable(gl.DEPTH_TEST);
  gl.useProgram(main.p);
  const u = main.u;
  surroundings(u);
  gl.uniformMatrix4fv(u.seen, false, seen); gl.uniform3fv(u.eye, eye); gl.uniform1i(u.straight, e.straight ? 1 : 0); gl.uniform3fv(u.ahead, [-e.place[8], -e.place[9], -e.place[10]]);
  gl.uniform1i(u.lamps, use.length);
  if (use.length) {
    gl.uniform4fv(u.lampAt, use.flatMap(l => [...l.at, l.kind])); gl.uniform4fv(u.lampColor, use.flatMap(l => [...l.c, l.reach]));
    gl.uniform4fv(u.lampWay, use.flatMap(l => [...l.way, 0])); gl.uniform2fv(u.lampCone, use.flatMap(l => l.cone));
  }
  const skyShade = 0.72;
  gl.uniformMatrix4fv(u.sunSeen, false, sunMap.seen); gl.uniformMatrix4fv(u.skySeen, false, skyMap.seen); gl.uniform1f(u.texel, texel); gl.uniform1f(u.skyShade, skyShade);
  gl.uniform1i(u.shaded, hasSun ? 1 : 0);
  gl.uniform1i(u.views, probes.at.length); gl.uniform1i(u.live, live); gl.uniformMatrix4fv(u.liveSeen, false, liveMap.seen);
  if (probes.at.length) { gl.uniform3fv(u.viewAt, probes.at.flat()); gl.uniform1f(u.viewScale, 1 / settings.exposure); }
  for (const p of parts) if (!p.sheer) { wear(main, p); draw(main, p); }
  if (settings.ground && !metering && box[0][1] <= eye[1]) {
    const r = whole * 2.2, mid = add(box[0], sub(box[1], box[0]), 0.5);
    gl.useProgram(ground.p);
    gl.uniformMatrix4fv(ground.u.seen, false, seen); gl.uniform1i(ground.u.skinned, 0);
    gl.uniform1i(ground.u.live, live); gl.uniformMatrix4fv(ground.u.sunSeen, false, sunMap.seen); gl.uniformMatrix4fv(ground.u.skySeen, false, skyMap.seen);
    gl.uniform3f(ground.u.middle, mid[0], box[0][1], mid[2]); gl.uniform1f(ground.u.reach, r); gl.uniform1f(ground.u.skyShade, skyShade); gl.uniform1f(ground.u.sunShare, air.share);
    gl.bindVertexArray(floor);
    [[r, 0, 0, 0], [0, 1, 0, 0], [0, 0, r, 0], [mid[0], box[0][1] - whole * 0.0005, mid[2], 1]].forEach((c, k) => gl.vertexAttrib4f(6 + k, ...c));
    gl.disable(gl.CULL_FACE); gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA); gl.depthMask(false);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    gl.depthMask(true); gl.disable(gl.BLEND);
    gl.useProgram(main.p);
  }
  const far = p => { const m = nodes[p.users[0]].world, c = point(m, add(p.low, sub(p.high, p.low), 0.5)); return size(sub(c, eye)); };
  const sheer = parts.filter(p => p.sheer).map(p => [far(p), p]).sort((a, b) => b[0] - a[0]);
  gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA); gl.depthMask(false);
  for (const [, p] of sheer) {
    wear(main, p);
    // The far side first, then the near one.
    gl.enable(gl.CULL_FACE);
    if (p.m.doubleSided || p.m.extensions?.KHR_materials_transmission) { gl.cullFace(gl.FRONT); draw(main, p); gl.cullFace(gl.BACK); }
    draw(main, p);
  }
  gl.depthMask(true); gl.disable(gl.BLEND); gl.bindVertexArray(null);
  return seen;
};
let target = null;
const small = (w, h, run) => {  // draws into a small picture and reads it
  const f = gl.createFramebuffer(), c = gl.createRenderbuffer(), d = gl.createRenderbuffer();
  gl.bindFramebuffer(gl.FRAMEBUFFER, f);
  gl.bindRenderbuffer(gl.RENDERBUFFER, c); gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA8, w, h); gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, c);
  gl.bindRenderbuffer(gl.RENDERBUFFER, d); gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT24, w, h); gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, d);
  target = f;
  run();
  gl.bindFramebuffer(gl.FRAMEBUFFER, f);
  const out = new Uint8Array(w * h * 4);
  gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, out);
  gl.deleteFramebuffer(f); gl.deleteRenderbuffer(c); gl.deleteRenderbuffer(d);
  target = null;
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  return out;
};
const meter = () => {
  if (settings.exposure) { exposure = settings.exposure; return; }
  metering = true;
  const seen = Array.from(small(64, 64, () => paint(64, 64))).filter((v, i) => i % 4 === 0 && v > 0).map(v => v / 255 * 40 - 20).sort((a, b) => a - b);
  metering = false;
  if (seen.length < 40) return;  // nothing to judge by
  const mid = seen.slice(seen.length * 0.1 | 0, seen.length * 0.9 | 0), mean = mid.reduce((s, v) => s + v, 0) / mid.length;
  exposure = Math.min(0.2 / 2 ** mean, 1.4 / 2 ** seen[seen.length * 0.93 | 0]);  // bright walls stay below white
};
const touched = (x, y) => {  // the node under a finger
  const w = canvas.width, h = canvas.height, out = small(w, h, () => {
    const e = eyeNow();
    gl.viewport(0, 0, w, h); gl.disable(gl.BLEND); gl.enable(gl.DEPTH_TEST); gl.depthMask(true);
    gl.enable(gl.SCISSOR_TEST); gl.scissor(x, h - y - 1, 1, 1);
    gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.useProgram(pick.p); gl.uniformMatrix4fv(pick.u.seen, false, mul(e.lens, inverse(e.place)));
    for (const p of parts) { gl.disable(gl.CULL_FACE); draw(pick, p); }
    gl.disable(gl.SCISSOR_TEST);
  });
  const k = ((h - y - 1) * w + x) * 4, id = out[k] + out[k + 1] * 256 + out[k + 2] * 65536 - 1;
  return nodes[id];
};

// ---- moving on -------------------------------------------------------------------------------
const show = () => {
  const cur = clips[clip];
  if (posed !== time) { pose(cur, time); posed = time; update(); }
};
let before = 0, spin = !!settings.spin && !matchMedia("(prefers-reduced-motion: reduce)").matches;
const step = now => {
  requestAnimationFrame(step);
  const dt = Math.min(0.1, (now - before) / 1000);
  before = now;
  const ratio = Math.min(devicePixelRatio || 1, 2), w = Math.max(1, Math.round(canvas.clientWidth * ratio)), h = Math.max(1, Math.round(canvas.clientHeight * ratio));
  if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; dirty = true; }
  if (playing) {
    time += dt;
    if (time > clips[clip].end) time = clips[clip].end ? time % clips[clip].end : 0;
    $("time").value = time / (clips[clip].end || 1) * 1000;
    dirty = true;
  }
  if (spin && view.camera < 0) { goal.yaw += dt * 0.35; dirty = true; }
  if (view.camera < 0) {
    const k = 1 - Math.exp(-dt * 14);
    let moved = 0;
    for (const f of ["yaw", "pitch", "far"]) { const d = goal[f] - view[f]; moved += Math.abs(d) / (f === "far" ? view.far : 1); view[f] += d * k; }
    const d = sub(goal.at, view.at);
    moved += size(d) / view.far;
    view.at = add(view.at, d, k);
    if (moved > 1e-5) dirty = true;
  }
  if (!dirty || settings.studio) return;
  dirty = false;
  show();
  paint(w, h);
};

// ---- fingers, mouse, keys --------------------------------------------------------------------
const held = new Map();
let pinch = 0, went = 0, down = 0, tapped = 0;
const loose = () => {  // from a camera of the scene to one's own
  spin = false;
  if (view.camera >= 0) { fromCamera(view.camera); $("cam").value = "-1"; }
};
canvas.addEventListener("pointerdown", e => { canvas.setPointerCapture(e.pointerId); held.set(e.pointerId, [e.clientX, e.clientY]); if (held.size === 1) { went = 0; down = e.timeStamp; } pinch = 0; });
const across = (dx, dy) => {
  const k = 2 * Math.tan(view.fov / 2) * goal.far / canvas.clientHeight, m = eyeNow().place;
  goal.at = [0, 1, 2].map(i => goal.at[i] - m[i] * dx * k + m[4 + i] * dy * k);
};
const closer = f => { goal.far = Math.min(Math.max(goal.far * f, whole * 0.004), whole * 12); };
canvas.addEventListener("pointermove", e => {
  const last = held.get(e.pointerId);
  if (!last) return;
  const dx = e.clientX - last[0], dy = e.clientY - last[1];
  went += Math.hypot(dx, dy);
  if (went < 5) return;
  held.set(e.pointerId, [e.clientX, e.clientY]);
  loose();
  if (held.size === 1) {
    if (e.buttons & 6 || e.shiftKey) across(dx, dy);
    else { goal.yaw -= dx * 0.008; goal.pitch = Math.min(1.55, Math.max(-1.55, goal.pitch + dy * 0.008)); }
  } else {
    const [a, b] = [...held.values()], d = Math.hypot(a[0] - b[0], a[1] - b[1]);
    if (pinch) closer(pinch / Math.max(d, 1));
    pinch = d;
    across(dx / 2, dy / 2);
  }
  dirty = true;
});
const up = e => {
  held.delete(e.pointerId); pinch = 0;
  if (e.type !== "pointerup" || held.size || went >= 5 || e.timeStamp - down > 500) return;
  const r = canvas.getBoundingClientRect(), k = canvas.width / r.width, n = touched(Math.floor((e.clientX - r.left) * k), Math.floor((e.clientY - r.top) * k));
  const twice = e.timeStamp - tapped < 350;
  tapped = e.timeStamp;
  $("name").textContent = n ? n.name : "";
  $("name").classList.toggle("on", !!n?.name);
  if (twice && n) {  // go to it
    loose();
    const some = parts.filter(p => p.users.includes(n.index)), w = n.world;
    if (some[0].skin === undefined) {
      const low = [0, 1, 2].map(i => Math.min(...some.map(p => p.low[i]))), high = [0, 1, 2].map(i => Math.max(...some.map(p => p.high[i])));
      goal.at = point(w, add(low, sub(high, low), 0.5));
      goal.far = Math.max(size(sub(point(w, high), point(w, low))) / 2 / Math.sin(Math.atan(Math.tan(view.fov / 2) * Math.min(1, aspect()))) * 1.1, whole * 0.01);
    }
  }
  dirty = true;
};
canvas.addEventListener("pointerup", up);
canvas.addEventListener("pointercancel", up);
canvas.addEventListener("contextmenu", e => e.preventDefault());
canvas.addEventListener("wheel", e => { e.preventDefault(); loose(); closer(Math.exp(Math.max(-60, Math.min(60, e.deltaY * (e.deltaMode ? 20 : 1))) * 0.003)); dirty = true; }, { passive: false });
const play = on => { playing = on && clip >= 0; $("play").textContent = playing ? "\u275A\u275A" : "\u25B6\uFE0E"; $("play").setAttribute("aria-label", playing ? "Pause" : "Play"); };
canvas.addEventListener("keydown", e => {
  const t = { ArrowLeft: [-0.1, 0], ArrowRight: [0.1, 0], ArrowUp: [0, 0.1], ArrowDown: [0, -0.1] }[e.key];
  if (t) { loose(); goal.yaw += t[0]; goal.pitch = Math.min(1.55, Math.max(-1.55, goal.pitch + t[1])); }
  else if (e.key === "+" || e.key === "=") { loose(); closer(0.85); }
  else if (e.key === "-") { loose(); closer(1.18); }
  else if (e.key === " ") play(!playing);
  else return;
  e.preventDefault(); dirty = true;
});
const first = () => {
  spin = !!settings.spin && !matchMedia("(prefers-reduced-motion: reduce)").matches;
  const i = settings.camera ? cameras.findIndex(c => c.name === settings.camera) : spin ? -1 : cameras.length ? 0 : -1;
  view.camera = i;
  if (i < 0) { view.fov = 40 * Math.PI / 180; frameAll(); Object.assign(view, goal); }
  $("cam").value = String(i);
  $("name").classList.remove("on");
  dirty = true;
};
$("home").onclick = first;
$("play").onclick = () => play(!playing);
$("time").oninput = e => { play(false); time = e.target.value / 1000 * clips[clip].end; dirty = true; };
$("clip").onchange = e => { clip = +e.target.value; time = 0; posed = -1; dirty = true; };
$("cam").onchange = e => { const i = +e.target.value; if (i < 0) loose(); view.camera = i; spin = false; meter(); dirty = true; };
const option = (to, value, text) => { const o = document.createElement("option"); o.value = value; o.textContent = text; to.append(o); };

pose(clips[clip], 0);
update();
Promise.all(loading).then(() => {
  const [all, some] = boxOf();
  box = all;
  whole = Math.max(size(sub(box[1], box[0])) / 2, 1e-3);
  middle = add(some[0], sub(some[1], some[0]), 0.5);
  half = sub(some[1], middle);
  near = Math.max(size(half), 1e-3);
  canvas.width = canvas.clientWidth || 300; canvas.height = canvas.clientHeight || 150;
  clips.forEach((c, i) => option($("clip"), i, c.name || "movement " + (i + 1)));
  option($("cam"), -1, "Free view");
  cameras.forEach((c, i) => option($("cam"), i, c.name));
  $("clip").hidden = clips.length < 2; $("cam").hidden = !cameras.length; $("play").hidden = $("time").hidden = !clips.length;
  first();
  meter();
  play(settings.play);
  $("wait").hidden = true; $("bar").hidden = false;
  window.viewer = { view, goal, settings, nodes, set: (t, w) => { play(false); time = t; dirty = true; if (w) Object.assign(goal, w), Object.assign(view, w); }, draw: () => { show(); paint(canvas.width, canvas.height); } };
  /*more*/
  requestAnimationFrame(step);
}).catch(e => fail("The scene could not be shown: " + e.message + "."));
})().catch(e => {
  document.getElementById("wait").hidden = false;
  document.getElementById("wait").textContent = "The scene could not be shown: " + e.message + ".";
});
