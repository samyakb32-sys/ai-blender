// Stage 3 forward shader.
//
// Metallic-roughness PBR: Lambert diffuse plus GGX specular with height-correlated Smith
// visibility and Schlick Fresnel, for up to 16 directional, point, spot or area lights (the
// first may cast a sun shadow, filtered with 3x3 PCF or PCSS; every point or spot light may
// cast shadows through its own cube map). Image-based light comes from an analytic studio
// environment: a sky/ground gradient with two soft boxes whose lobes widen with
// roughness, combined with the analytic split-sum approximation (Karis 2014).
// Lighting is physical (lux, cd/m2) and pre-multiplied by exposure on the CPU; the
// result is ACES tone mapped and written to an sRGB target.

const PI: f32 = 3.14159265;

struct Frame {
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    // w = 0: xyz is the direction the light travels (unit); w = 1: point light at xyz;
    // w = 2: spot light at xyz (cone in light_axis, light_inner; there y: 1 for a fire, 2 for the moon);
    // w = 3: area light with its centre at xyz (sides in light_axis, light_inner; w there: 1 for one not mirrored)
    light_dir: array<vec4<f32>, 128>,
    // rgb: colour * lux (point: candela, area: cd/m2) * exposure; w: point light range (0:
    // unlimited), or an area light's layer in gi_panels + 1 (0: none)
    light_color: array<vec4<f32>, 128>,
    // x: environment luminance scale (cd/m2 * exposure), y: preset (0 none, 1 flat, 2 studio),
    // z: tone mapper (0 ACES, 1 Khronos PBR Neutral, 2 AgX)
    env: vec4<f32>,
    // x: size of a sun shadow map's texel in UV
    // y: tangent of the angular radius of suns
    // w: filter (0 3x3 PCF, 1 contact-hardening: blocker search + 16-tap Poisson disk)
    shadow: vec4<f32>,
    // x: number of lights, y: steps of brightness of a cartoon (0: smooth)
    counts: vec4<u32>,
    // Suns: w which shadow map + 1 (0: no shadow), x first of the finer ones, y how many.
    // Point and spot light shadows: x near, y far, z bulb radius in metres (0: hard edges),
    // w cube in the shadow array + 1 (0: no shadow).
    light_shadow: array<vec4<f32>, 128>,
    // Spot lights: cone axis (xyz) and cosine of the outer half-angle (w).
    // Area lights: from the centre to the middle of the right edge.
    light_axis: array<vec4<f32>, 128>,
    // x: spot lights: cosine of the inner half-angle.
    // Area lights: from the centre to the middle of the top edge.
    light_inner: array<vec4<f32>, 128>,
    // x: rendered pixels per texel of the traced bounced light (0: none); y: 1 with an image
    // of traced reflections and glass (`shine`), whose corner is at pixel zw
    gi: vec4<f32>,
    // rgb: colour behind everything, shown as it is
    background: vec4<f32>,
    // Per shadow map of a sun: world to map; x: size of a texel, y: depth range (metres),
    // z: least share of that between a caster and what it shades, w: layer
    sun_view_proj: array<mat4x4<f32>, 7>,
    sun_size: array<vec4<f32>, 7>,
    // From the corners of the picture to directions from the camera.
    rays: mat4x4<f32>,
    // The disc of the sun in the sky: direction to it, radiance times exposure.
    disc_dir: vec4<f32>,
    disc_color: vec4<f32>,
    // x: how much of the stars is seen; y: `pixel_reach` without perspective
    night: vec4<f32>,
    // Direction to the moon; w: share of it that is lit, negative from the left (0: no moon).
    moon_dir: vec4<f32>,
    // Its colour as shown; w: size beside the real one.
    moon_color: vec4<f32>,
    // Smoke and fire: nearest and farthest depth in `veil`; one over the size of the picture
    // in pixels (0: none).
    volume: vec4<f32>,
    // Shadows of clouds (Shade in clouds.rs). xy: smallest x and z of the map, z: one over its
    // size, w: the light they take from + 1 (0: none).
    cloud_map: vec4<f32>,
    // xy: metres that light goes aside for each metre down, z: beyond the map, w: places a side
    cloud_lean: vec4<f32>,
    // Hazy air (haze.rs): share of light a metre takes away at y = 0 (0: none); one over the
    // height that thins it to a third (0: as thick everywhere).
    haze: vec4<f32>,
    // Its colour (w 1), or that of the horizon.
    haze_tint: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
// Traced reflections and glass (shine.rs), one texel per rendered pixel: the light arriving
// from the mirrored direction, or everything seen in and through glass; a: object ID.
@group(0) @binding(3) var shine: texture_2d<f32>;
// Per texel of gi_surface: colour of the lamps' light after the glass it passes on its way.
@group(0) @binding(4) var gi_through: texture_2d<f32>;
// Per texel of gi_surface and area light with shadows: share of its light that arrives.
@group(0) @binding(5) var gi_panels: texture_2d_array<f32>;
// How rough surfaces mirror area lights (area.rs).
@group(0) @binding(6) var area_table: texture_2d<f32>;
// The sky (sky.rs): as it is, and four blurred copies below.
@group(0) @binding(7) var sky_map: texture_2d<f32>;
// Point and spot light shadows, one cube per light: depth of the nearest caster along each
// direction from the light.
@group(0) @binding(8) var point_shadow_map: texture_depth_cube_array;
@group(0) @binding(9) var depth_sampler: sampler;
// Traced bounced light (gi.rs), one texel per 2x2 output pixels. rgb: radiance arriving from
// other surfaces, averaged over the hemisphere; a: share of the environment's light that
// arrives. gi_surface: the world position and packed normal each texel belongs to.
@group(0) @binding(10) var gi_light: texture_2d<f32>;
@group(0) @binding(11) var gi_surface: texture_2d<f32>;
// Smoke and fire (volume.rs) for places in the picture and depths: the light they send to the
// camera up to there; a: share of the light from there that they let through. One more layer
// at the end: the share of the lamps' light that smoke lets through to what is seen.
@group(0) @binding(12) var veil: texture_3d<f32>;
@group(0) @binding(13) var smooth_sampler: sampler;
// Share of the sun's light that clouds let down, by row.
@group(0) @binding(14) var<storage, read> cloud_shares: array<f32>;
// How much light lamps send which way (engine3d_scene::lamp): 181 angles from ahead, 24 ways round.
@group(0) @binding(15) var<storage, read> lamp_shares: array<f32>;

// What lamp pattern `which` sends the way `d` (unit, from the lamp). `q`: from the world to its frame.
fn lamp_share(which: u32, q: vec4<f32>, d: vec3<f32>) -> f32 {
    let v = d + 2.0 * cross(q.xyz, cross(q.xyz, d) + q.w * d);
    let a = degrees(acos(clamp(-v.y, -1.0, 1.0)));
    let r = fract(atan2(v.z, v.x) / (2.0 * PI) + 1.0) * 24.0;
    let a0 = min(u32(a), 179u);
    let r0 = u32(r) % 24u;
    let r1 = (r0 + 1u) % 24u;
    let s = a - f32(a0);
    let near = which * 4344u + r0 * 181u + a0;
    let far = which * 4344u + r1 * 181u + a0;
    return mix(mix(lamp_shares[near], lamp_shares[near + 1u], s), mix(lamp_shares[far], lamp_shares[far + 1u], s), fract(r));
}

@group(1) @binding(0) var t_base: texture_2d<f32>;
@group(1) @binding(1) var t_normal: texture_2d<f32>;
@group(1) @binding(2) var t_rough: texture_2d<f32>;
@group(1) @binding(3) var t_mr: texture_2d<f32>;
@group(1) @binding(4) var t_occ: texture_2d<f32>;
@group(1) @binding(5) var t_emit: texture_2d<f32>;
@group(1) @binding(6) var s_mat: sampler;
// Where the pictures lie on the surface: `Place::matrix` in the import crate.
struct Place {
    turn: vec4<f32>,
    shift: vec4<f32>,
};
@group(1) @binding(7) var<uniform> place: Place;

fn placed(uv: vec2<f32>) -> vec2<f32> {
    return uv.x * place.turn.xy + uv.y * place.turn.zw + place.shift.xy;
}

struct VertexIn {
    @location(0) position: vec3<f32>,
    // w: sRGB colour, 8 bits a channel (red lowest), as a whole number; below 0 on leaves
    @location(1) normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
};

struct InstanceIn {
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
    @location(7) n0: vec4<f32>,
    @location(8) n1: vec4<f32>,
    @location(9) n2: vec4<f32>,
    @location(10) base_color: vec4<f32>,
    // x: metallic, y: roughness, z: sign of the model matrix determinant, w: alpha cutoff
    // (-1: none, -2: blends)
    @location(11) params: vec4<f32>,
    @location(12) emissive: vec4<f32>,
    // Object ID with flags, film, groups of lights, and light below: see `Instance` in gpu.rs.
    @location(13) ids: vec4<u32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) base_color: vec4<f32>,
    @location(4) params: vec4<f32>,
    @location(5) emissive: vec3<f32>,
    @location(6) @interpolate(flat) object_id: u32,
    @location(7) view_depth: f32,
    // 1 for the ground floor (fades into the background at its edge), else 0.
    @location(8) @interpolate(flat) ground: f32,
    // The fourth numbers of the normal matrix: see `Instance` in gpu.rs.
    // w: 1 for leaves, which let light through.
    @location(9) @interpolate(flat) finish: vec4<f32>,
    // The film, its refractive index, and which groups of lights shine here.
    @location(10) @interpolate(flat) film: vec3<u32>,
};

// Joint palette of one skinned draw, in mesh-local space:
// inverse(mesh_world) * joint_world * inverse_bind (CPU side), selected by dynamic offset.
struct Palette {
    m: array<mat4x4<f32>, 256>,
};

@group(2) @binding(0) var<uniform> palette: Palette;

struct SkinIn {
    @location(14) joints: vec4<u32>,
    @location(15) weights: vec4<f32>,
};

fn skin_matrix(s: SkinIn) -> mat4x4<f32> {
    return palette.m[s.joints.x] * s.weights.x + palette.m[s.joints.y] * s.weights.y
         + palette.m[s.joints.z] * s.weights.z + palette.m[s.joints.w] * s.weights.w;
}

fn instance_model(inst: InstanceIn) -> mat4x4<f32> {
    return mat4x4<f32>(inst.m0, inst.m1, inst.m2, inst.m3);
}

@vertex
fn vs_main(v: VertexIn, inst: InstanceIn) -> VertexOut {
    return shade_vertex(v.position, v.normal, v.uv, inst);
}

// Linear blend skinning in mesh-local space, then the ordinary path. Normals use the
// blended matrix's upper 3x3 (exact for joints without non-uniform scale).
@vertex
fn vs_skin(v: VertexIn, inst: InstanceIn, s: SkinIn) -> VertexOut {
    let sk = skin_matrix(s);
    let p = (sk * vec4<f32>(v.position, 1.0)).xyz;
    let n = (sk * vec4<f32>(v.normal.xyz, 0.0)).xyz;
    return shade_vertex(p, vec4<f32>(n, v.normal.w), v.uv, inst);
}

fn vertex_color(packed: f32) -> vec3<f32> {
    let c = unpack4x8unorm(u32(abs(packed))).rgb;
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn shade_vertex(position: vec3<f32>, normal: vec4<f32>, uv: vec2<f32>, inst: InstanceIn) -> VertexOut {
    let model = instance_model(inst);
    let normal_m = mat3x3<f32>(inst.n0.xyz, inst.n1.xyz, inst.n2.xyz);
    let world = model * vec4<f32>(position, 1.0);
    var out: VertexOut;
    out.clip = frame.view_proj * world;
    out.world_pos = world.xyz;
    out.normal = normalize(normal_m * normal.xyz);
    out.uv = placed(uv);
    out.base_color = inst.base_color * vec4<f32>(vertex_color(normal.w), 1.0);
    out.params = inst.params;
    // 0.25 there: it shines in the colours of its corners.
    let tint = inst.emissive.w > 0.2 && inst.emissive.w < 0.3;
    out.emissive = inst.emissive.xyz * select(vec3<f32>(1.0), vertex_color(normal.w), tint);
    out.object_id = inst.ids.x;
    out.film = vec3<u32>(inst.ids.y, inst.ids.w >> 24u, inst.ids.z);
    out.view_depth = -(frame.view * world).z;
    out.ground = inst.emissive.w;
    out.finish = vec4<f32>(inst.n0.w, inst.n1.w, inst.n2.w, select(0.0, 1.0, normal.w < 0.0));
    return out;
}

// The way from a place to the eye; without perspective it is the same everywhere.
fn to_viewer(pos: vec3<f32>) -> vec3<f32> {
    return normalize(frame.camera_pos.xyz - pos * frame.camera_pos.w);
}

// How far apart places are that two neighbouring texels of the traced light see, or so.
fn pixel_reach(pos: vec3<f32>) -> f32 {
    if (frame.camera_pos.w == 0.0) {
        return frame.night.y;
    }
    return distance(pos, frame.camera_pos.xyz) * 0.01;
}

// ---- shadow pass (depth only) ----------------------------------------------------------

fn seen_by_light(p: vec3<f32>, inst: InstanceIn) -> vec4<f32> {
    return frame.light_view_proj * instance_model(inst) * vec4<f32>(p, 1.0);
}

@vertex
fn vs_shadow(v: VertexIn, inst: InstanceIn) -> @builtin(position) vec4<f32> {
    return seen_by_light(v.position, inst);
}

// Skinned casters deform in the shadow map exactly as in the colour pass.
@vertex
fn vs_shadow_skin(v: VertexIn, inst: InstanceIn, s: SkinIn) -> @builtin(position) vec4<f32> {
    return seen_by_light((skin_matrix(s) * vec4<f32>(v.position, 1.0)).xyz, inst);
}

// The same for casters with holes that a picture cuts into them.
struct CutOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // Alpha of the material and the least that is kept.
    @location(1) alpha: vec2<f32>,
};

@vertex
fn vs_shadow_cut(v: VertexIn, inst: InstanceIn) -> CutOut {
    return CutOut(seen_by_light(v.position, inst), placed(v.uv), vec2<f32>(inst.base_color.a, inst.params.w));
}

@vertex
fn vs_shadow_cut_skin(v: VertexIn, inst: InstanceIn, s: SkinIn) -> CutOut {
    let p = (skin_matrix(s) * vec4<f32>(v.position, 1.0)).xyz;
    return CutOut(seen_by_light(p, inst), placed(v.uv), vec2<f32>(inst.base_color.a, inst.params.w));
}

@fragment
fn fs_shadow_cut(in: CutOut) {
    if (in.alpha.x * textureSample(t_base, s_mat, in.uv).a < in.alpha.y) {
        discard;
    }
}

// ---- helpers ---------------------------------------------------------------------------

fn aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Khronos PBR Neutral: keeps base colours as authored up to ~0.8 and compresses only
// highlights, desaturating them towards white.
fn pbr_neutral(color: vec3<f32>) -> vec3<f32> {
    let start = 0.76;
    let desat = 0.15;
    var c = color;
    let x = min(c.r, min(c.g, c.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    c = c - offset;
    let peak = max(c.r, max(c.g, c.b));
    if (peak < start) {
        return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let d = 1.0 - start;
    let new_peak = 1.0 - d * d / (peak + d - start);
    c = c * (new_peak / peak);
    let g = 1.0 - 1.0 / (desat * (peak - new_peak) + 1.0);
    return clamp(mix(c, vec3<f32>(new_peak), g), vec3<f32>(0.0), vec3<f32>(1.0));
}

// AgX (Troy Sobotka's view transform, Blender's default since 4.0): mix the channels, a curve
// in log brightness, mix back. The numbers are our own fit to what Blender 4.0.2 shows for
// 16,000 colours: greys within 1 of 255 levels, other colours 0.7 on average.
fn agx(color: vec3<f32>) -> vec3<f32> {
    let inset = mat3x3<f32>(
        vec3<f32>(0.550072, 0.130886, 0.097774),
        vec3<f32>(0.350751, 0.742883, 0.194801),
        vec3<f32>(0.099177, 0.126231, 0.707425));
    let outset = mat3x3<f32>(
        vec3<f32>(1.934331, -0.268404, -0.198292),
        vec3<f32>(-0.781215, 1.336024, -0.286134),
        vec3<f32>(-0.153116, -0.067620, 1.484426));
    // `agx_curve` in glow.rs.
    let x = log2(inset * max(color, vec3<f32>(1e-10))) + 2.834804;
    let u = 0.036154 * abs(x);
    let low = 0.90087 - u / pow(1.0 + pow(u / 0.90087, vec3<f32>(1.694996)), vec3<f32>(1.0 / 1.694996));
    let high = 0.90087 + u / pow(1.0 + pow(u / 0.125124, vec3<f32>(1.397062)), vec3<f32>(1.0 / 1.397062));
    let y = pow(max(select(high, low, x < vec3<f32>(0.0)), vec3<f32>(0.0)), vec3<f32>(19.092594));
    return clamp(outset * y, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Soft box: radiance `power` within roughly `radius2` (1 - cos of the angular radius),
// blurred into a wider, dimmer lobe as roughness grows (energy roughly kept).
fn softbox(d: vec3<f32>, c: vec3<f32>, radius2: f32, power: f32, rough: f32) -> f32 {
    let w = radius2 + rough * rough * 0.9;
    return power * (radius2 / w) * exp((dot(d, c) - 1.0) / w);
}

// Relative environment radiance in direction d, prefiltered for `rough` (1 = diffuse).
// The sky in direction `d`: `SkyMap::level` in sky.rs.
fn sky_level(d: vec3<f32>, level: i32) -> vec4<f32> {
    let below = i32(textureDimensions(sky_map).y) - 32;
    var size = vec2<i32>(i32(textureDimensions(sky_map).x), below);
    var corner = vec2<i32>(0);
    if (level > 0) {
        size = vec2<i32>(64, 32);
        corner = vec2<i32>((level - 1) * 64, below);
    }
    let high = atan2(d.y, length(d.xz)) / (PI * 0.5);
    let row = 0.5 - 0.5 * sqrt(abs(high)) * sign(high);
    let x = (atan2(d.z, d.x) / (2.0 * PI) + 0.5) * f32(size.x) - 0.5;
    let y = clamp(row * f32(size.y) - 0.5, 0.0, f32(size.y - 1));
    let i = (vec2<i32>(i32(floor(x)), i32(floor(x)) + 1) + size.x) % size.x;
    let j = min(vec2<i32>(i32(y), i32(y) + 1), vec2<i32>(size.y - 1));
    let a = textureLoad(sky_map, corner + vec2<i32>(i.x, j.x), 0);
    let b = textureLoad(sky_map, corner + vec2<i32>(i.y, j.x), 0);
    let c = textureLoad(sky_map, corner + vec2<i32>(i.x, j.y), 0);
    let e = textureLoad(sky_map, corner + vec2<i32>(i.y, j.y), 0);
    return mix(mix(a, b, fract(x)), mix(c, e, fract(x)), fract(y));
}

fn environment(d: vec3<f32>, rough: f32) -> vec3<f32> {
    let preset = frame.env.y;
    if (preset > 2.5) {
        let l = clamp(rough, 0.0, 1.0) * 4.0;
        let i = min(i32(l), 3);
        return mix(sky_level(d, i), sky_level(d, i + 1), l - f32(i)).rgb;
    }
    if (preset < 0.5) {
        return vec3<f32>(0.0);
    }
    if (preset < 1.5) {
        return vec3<f32>(0.5);
    }
    let y = d.y;
    let edge = 0.05 + rough * 0.6;
    let sky = mix(vec3<f32>(0.55, 0.57, 0.6), vec3<f32>(0.8, 0.82, 0.85), clamp(y, 0.0, 1.0));
    // A light studio floor, so metals facing down and sideways still pick up light.
    let ground = vec3<f32>(0.32, 0.31, 0.3);
    var c = mix(ground, sky, smoothstep(-edge, edge, y));
    // Key box overhead, strips left and right, a dim fill from the front.
    c = c + vec3<f32>(softbox(d, normalize(vec3<f32>(0.3, 1.0, 0.4)), 0.06, 7.0, rough));
    c = c + vec3<f32>(softbox(d, normalize(vec3<f32>(-1.0, 0.3, 0.2)), 0.03, 4.0, rough));
    c = c + vec3<f32>(softbox(d, normalize(vec3<f32>(1.0, 0.25, -0.3)), 0.03, 3.0, rough));
    c = c + vec3<f32>(softbox(d, normalize(vec3<f32>(0.0, 0.2, 1.0)), 0.08, 1.5, rough));
    return c;
}

// Analytic fit of the split-sum DFG term (Karis, "Physically Based Shading on Mobile").
// `edge`: what is left of white light mirrored at a flat angle.
fn env_brdf(f0: vec3<f32>, edge: f32, rough: f32, n_dot_v: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = rough * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + edge * ab.y;
}

// `WAVES` in film.rs.
const WAVES = array<vec4<f32>, 16>(
    vec4<f32>(400.0, 0.0009, -0.0013, 0.0134),
    vec4<f32>(420.0, 0.0191, -0.0196, 0.1449),
    vec4<f32>(440.0, 0.0417, -0.0472, 0.3837),
    vec4<f32>(460.0, -0.0013, -0.0193, 0.3674),
    vec4<f32>(480.0, -0.0452, 0.0389, 0.1728),
    vec4<f32>(500.0, -0.0982, 0.1230, 0.0455),
    vec4<f32>(520.0, -0.1404, 0.2487, -0.0105),
    vec4<f32>(540.0, -0.0872, 0.2989, -0.0327),
    vec4<f32>(560.0, 0.0666, 0.2512, -0.0342),
    vec4<f32>(580.0, 0.2553, 0.1466, -0.0262),
    vec4<f32>(600.0, 0.3804, 0.0328, -0.0146),
    vec4<f32>(620.0, 0.3407, -0.0248, -0.0060),
    vec4<f32>(640.0, 0.1870, -0.0219, -0.0022),
    vec4<f32>(660.0, 0.0648, -0.0064, -0.0009),
    vec4<f32>(680.0, 0.0141, -0.0001, -0.0004),
    vec4<f32>(700.0, 0.0018, 0.0005, -0.0001),
);

// `Film::seen` in film.rs: what a film as thin as light is long mirrors.
fn film_light(film: vec3<u32>, n: vec3<f32>, f0: vec3<f32>, cos_v: f32) -> vec3<f32> {
    let swirl = sin(n.x * 4.0 + 2.0 * sin(n.y * 5.0 + n.z * 3.0));
    let other = sin(n.z * 6.0 + 2.0 * sin(n.x * 4.0 - n.y * 3.0));
    let t = clamp(0.5 - 0.42 * n.y + 0.08 * swirl + 0.06 * other, 0.0, 1.0);
    let nm = 4.0 * mix(f32((film.x >> 8u) & 255u), f32((film.x >> 16u) & 255u), t);
    let ior = 1.0 + f32(film.y) / 100.0;
    let c = clamp(cos_v, 1e-3, 1.0);
    let s2 = 1.0 - c * c;
    let ct = sqrt(max(1.0 - s2 / (ior * ior), 0.0));
    let a = vec2<f32>((c - ior * ct) / (c + ior * ct), (ior * c - ct) / (ior * c + ct));
    let root = sqrt(clamp(f0, vec3<f32>(0.0), vec3<f32>(0.98)));
    let below = (1.0 + root) / (1.0 - root);
    let cb = sqrt(max(1.0 - s2 / (below * below), vec3<f32>(0.0)));
    let b0 = (ior * ct - below * cb) / (ior * ct + below * cb);
    let b1 = (below * ct - ior * cb) / (below * ct + ior * cb);
    var waves = WAVES;
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < 16; i = i + 1) {
        let w = waves[i];
        let turn = cos(4.0 * PI * ior * nm * ct / w.x);
        let x0 = b0 * (2.0 * a.x * turn);
        let x1 = b1 * (2.0 * a.y * turn);
        let r0 = (a.x * a.x + b0 * b0 + x0) / (1.0 + b0 * b0 * (a.x * a.x) + x0);
        let r1 = (a.y * a.y + b1 * b1 + x1) / (1.0 + b1 * b1 * (a.y * a.y) + x1);
        sum = sum + (r0 + r1) * 0.5 * w.yzw;
    }
    // `facing` in film.rs: brighter edges are added to all that is mirrored.
    let edge = pow(clamp(1.0 - c, 0.0, 0.97), 5.0);
    return clamp((sum - edge) / (1.0 - edge), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Shade::at in clouds.rs.
fn cloud_share(p: vec3<f32>) -> f32 {
    let side = frame.cloud_lean.w;
    let uv = (p.xz - frame.cloud_lean.xy * p.y - frame.cloud_map.xy) * frame.cloud_map.z;
    let edge = min(min(uv.x, uv.y), min(1.0 - uv.x, 1.0 - uv.y));
    if (!(edge > 0.0)) {
        return frame.cloud_lean.z;
    }
    let at = uv * side - 0.5;
    let low = floor(at);
    let t = at - low;
    let a = vec2<u32>(clamp(low, vec2<f32>(0.0), vec2<f32>(side - 1.0)));
    let b = vec2<u32>(clamp(low + 1.0, vec2<f32>(0.0), vec2<f32>(side - 1.0)));
    let row = u32(side);
    let near = mix(cloud_shares[a.y * row + a.x], cloud_shares[a.y * row + b.x], t.x);
    let far = mix(cloud_shares[b.y * row + a.x], cloud_shares[b.y * row + b.x], t.x);
    return mix(frame.cloud_lean.z, mix(near, far, t.y), min(edge * 20.0, 1.0));
}

// Share of a sun's light that arrives: from the finest map there is of this place, softly
// into the next one at its edge.
fn shadow_factor(maps: vec4<f32>, world_pos: vec3<f32>, n: vec3<f32>, pos: vec4<f32>) -> f32 {
    var sum = 0.0;
    var left = 1.0;
    let first = i32(maps.x);
    for (var i = first; i < first + i32(maps.y); i = i + 1) {
        let at = frame.sun_view_proj[i] * vec4<f32>(world_pos, 1.0);
        let within = min((1.0 - max(abs(at.x), abs(at.y))) * 12.0 - 0.6, 1.0);
        if (within > 0.0) {
            sum = sum + left * within * map_shadow(i, world_pos, n, pos);
            left = left * (1.0 - within);
            if (left < 0.01) {
                return sum;
            }
        }
    }
    return sum + left * map_shadow(i32(maps.w) - 1, world_pos, n, pos);
}

fn map_shadow(which: i32, world_pos: vec3<f32>, n: vec3<f32>, pos: vec4<f32>) -> f32 {
    let layer = i32(frame.sun_size[which].w);
    // Normal offset against acne on surfaces at grazing angles to the light.
    let p = frame.sun_view_proj[which] * vec4<f32>(world_pos + n * frame.sun_size[which].x * 1.5, 1.0);
    let ndc = p.xyz / p.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || ndc.z > 1.0) {
        return 1.0;
    }
    var sum = 0.0;
    let t = frame.shadow.x;
    if (frame.shadow.w > 0.5) {
        // Contact-hardening (PCSS) for a sun of some width: find the mean
        // depth of the blockers around this point, then widen the filter with the
        // blocker-to-receiver distance, so a shadow is crisp where an object touches the
        // surface and softens away from it.
        var disk = array<vec2<f32>, 16>(
            vec2<f32>(-0.942, -0.399), vec2<f32>(0.946, -0.769), vec2<f32>(-0.094, -0.929),
            vec2<f32>(0.345, 0.294), vec2<f32>(-0.916, 0.458), vec2<f32>(-0.815, -0.879),
            vec2<f32>(-0.383, 0.277), vec2<f32>(0.975, 0.756), vec2<f32>(0.443, -0.975),
            vec2<f32>(0.537, -0.474), vec2<f32>(-0.265, -0.419), vec2<f32>(0.792, 0.191),
            vec2<f32>(-0.242, 0.997), vec2<f32>(-0.814, 0.914), vec2<f32>(0.200, 0.786),
            vec2<f32>(0.144, -0.141));
        let texel_m = frame.sun_size[which].x;
        let range_m = frame.sun_size[which].y;
        // As wide in a fine map as in others.
        let widest = select(24.0, 72.0, which >= 1 && texel_m < 0.5 * frame.sun_size[0].x);
        let tan_a = frame.shadow.y;
        let size = vec2<f32>(textureDimensions(shadow_map));
        // Per-pixel rotation of the disk turns banding into fine noise the AA smooths.
        let ang = 6.2831853 * fract(52.9829189 * fract(dot(floor(pos.xy), vec2<f32>(0.06711056, 0.00583715))));
        let rot = mat2x2<f32>(cos(ang), sin(ang), -sin(ang), cos(ang));
        let search = clamp(range_m * 0.25 * tan_a / texel_m, 2.0, widest);
        var blockers = 0.0;
        var depth_sum = 0.0;
        for (var i = 0; i < 16; i = i + 1) {
            // Close by first and then ever farther out: something small right in the way is
            // never missed, however wide the search.
            let part = (f32(i) + 1.0) / 16.0;
            let aside = normalize(disk[i]) * part * part * search;
            let suv = uv + rot * aside * t;
            let texel = clamp(vec2<i32>(suv * size), vec2<i32>(0), vec2<i32>(size) - 1);
            let d = textureLoad(shadow_map, texel, layer, 0);
            // Too far to the side for its distance: it hides nothing of the sun from here.
            let reach = (ndc.z - d) * range_m * tan_a / texel_m + 2.0;
            if (d < ndc.z - frame.sun_size[which].z && length(aside) < reach) {
                blockers = blockers + 1.0;
                depth_sum = depth_sum + d;
            }
        }
        if (blockers < 0.5) {
            return 1.0;
        }
        let gap_m = max(ndc.z - depth_sum / blockers, 0.0) * range_m;
        let radius = clamp(gap_m * tan_a / texel_m, 1.0, widest);
        // As many as its width asks for, evenly over the whole disc.
        let taps = clamp(i32(radius * 3.0), 12, 40);
        for (var i = 0; i < taps; i = i + 1) {
            let a = ang + f32(i) * 2.3999632;
            let aside = vec2<f32>(cos(a), sin(a)) * sqrt((f32(i) + 0.5) / f32(taps));
            sum = sum + textureSampleCompareLevel(
                shadow_map, shadow_sampler, uv + aside * t * radius * 1.1, layer, ndc.z);
        }
        return sum / f32(taps);
    }
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            sum = sum + textureSampleCompareLevel(
                shadow_map, shadow_sampler, uv + vec2<f32>(f32(x), f32(y)) * t, layer, ndc.z);
        }
    }
    return sum / 9.0;
}

// Contact-hardening shadow of a spherical bulb (radius `ps.z`) at the receiver
// `v` (relative to the light, normal `n`). A blocker at distance b hides part of the bulb
// from points within the angle radius * (1 / b - 1 / |v|) of it, seen from the light: first
// find the mean distance of such blockers, then filter over that angle. Taps are compared
// with the receiver's own plane, so a wide filter does not make a surface shadow itself.
// Looks for blockers in twice `taps` places and filters over three times as many.
fn soft_point_shadow(ps: vec4<f32>, v: vec3<f32>, n: vec3<f32>, t1: vec3<f32>, t2: vec3<f32>, texel: f32, pos: vec4<f32>, taps: i32) -> f32 {
    let near = ps.x;
    let far = ps.y;
    let radius = ps.z;
    let dist = length(v);
    let axis = v / dist;
    let plane = dot(v, n);
    let spin = 6.2831853 * fract(52.9829189 * fract(dot(floor(pos.xy), vec2<f32>(0.06711056, 0.00583715))));
    // Widest penumbra looked for: 0.35 radians, or that of a blocker at a tenth of the way.
    let search = clamp(radius * 9.0 / dist, texel * 2.0, 0.35);
    var blockers = 0.0;
    var inverse = 0.0;
    for (var i = 0; i < taps * 2; i = i + 1) {
        // Golden-angle spiral. Blockers close to the surface count only within a texel or two
        // of the middle, so three taps stay there however wide the search is.
        let r = select((f32(i) - 2.5) / (f32(taps) * 2.0 - 3.0) * search, f32(i) * texel * 0.9, i < 3);
        let a = spin + f32(i) * 2.3999632;
        let d = axis + (t1 * cos(a) + t2 * sin(a)) * r;
        let m = abs(d);
        let major = max(m.x, max(m.y, m.z));
        let stored = textureSampleLevel(point_shadow_map, depth_sampler, d, i32(ps.w) - 1, 0);
        // Distances below are measured along `axis`.
        let b = near / max(1.0 - stored * (far - near) / far, near / far) / major;
        let own = clamp(plane / min(dot(d, n), -1e-4), 0.5 * dist, 1.5 * dist);
        if (b < own * 0.985 && r <= max(radius * (1.0 / b - 1.0 / dist), texel * 2.0)) {
            blockers = blockers + 1.0;
            inverse = inverse + 1.0 / b;
        }
    }
    if (blockers < 0.5) {
        return 1.0;
    }
    if (blockers > f32(taps) * 2.0 - 0.5) {
        return 0.0;
    }
    let width = clamp(radius * (inverse / blockers - 1.0 / dist), texel * 1.5, 0.35);
    var sum = 0.0;
    for (var i = 0; i < taps * 3; i = i + 1) {
        let r = sqrt((f32(i) + 0.5) / (f32(taps) * 3.0)) * width;
        let a = spin + f32(i) * 2.3999632;
        let d = axis + (t1 * cos(a) + t2 * sin(a)) * r;
        let own = clamp(plane / min(dot(d, n), -1e-4), 0.5 * dist, 1.5 * dist);
        let p = d * own * 0.995;
        let m = abs(p);
        let major = max(m.x, max(m.y, m.z));
        let ref_depth = min(far / (far - near) * (1.0 - near / max(major, near)), 1.0);
        sum = sum + textureSampleCompareLevel(point_shadow_map, shadow_sampler, d, i32(ps.w) - 1, ref_depth);
    }
    return sum / (f32(taps) * 3.0);
}

// Cube shadow for the point light at `light_pos`: 8 taps on a small disc perpendicular to
// the light ray, each compared at the depth its cube face stores.
fn point_shadow_factor(ps: vec4<f32>, world_pos: vec3<f32>, n: vec3<f32>, light_pos: vec3<f32>, pos: vec4<f32>, taps: i32) -> f32 {
    let near = ps.x;
    let far = ps.y;
    // World size of one texel at this distance (a face spans 90 degrees).
    let texel = 2.0 * distance(world_pos, light_pos) / f32(textureDimensions(point_shadow_map).x);
    let v = world_pos + n * texel * 1.5 - light_pos;
    let axis = normalize(v);
    var helper = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(axis.y) > 0.9) {
        helper = vec3<f32>(1.0, 0.0, 0.0);
    }
    let t1 = normalize(cross(axis, helper));
    let t2 = cross(axis, t1);
    if (ps.z > 0.0) {
        return soft_point_shadow(ps, v, n, t1, t2, texel / length(v), pos, taps);
    }
    var disk = array<vec2<f32>, 8>(
        vec2<f32>(-0.942, -0.399), vec2<f32>(0.946, -0.769), vec2<f32>(-0.094, -0.929),
        vec2<f32>(0.345, 0.294), vec2<f32>(-0.916, 0.458), vec2<f32>(-0.383, 0.277),
        vec2<f32>(0.975, 0.756), vec2<f32>(0.200, 0.786));
    var sum = 0.0;
    for (var i = 0; i < 8; i = i + 1) {
        // On the surface's own plane, or one that the light grazes would shade itself.
        let w = v + (t1 * disk[i].x + t2 * disk[i].y) * texel * 1.5;
        let d = w * clamp(dot(v, n) / min(dot(w, n), -1e-6), 0.7, 1.3);
        let a = abs(d);
        let major = max(a.x, max(a.y, a.z));
        // Depth a perspective face with these planes stores at that view distance.
        let ref_depth = min(far / (far - near) * (1.0 - near / max(major, near)), 1.0);
        sum = sum + textureSampleCompareLevel(point_shadow_map, shadow_sampler, d, i32(ps.w) - 1, ref_depth);
    }
    return sum / 8.0;
}

struct Surface {
    base: vec4<f32>,
    n: vec3<f32>,
    metallic: f32,
    rough: f32,
    occlusion: f32,
    emissive: vec3<f32>,
};

// Whether nothing of a surface that blends shows here. `alpha`: as solid as it looks from afar.
fn blank(in: VertexOut, alpha: f32) -> bool {
    if (frame.gi.y < 0.5 || (in.object_id >> 16u) == 0u) {
        return alpha < 0.01;
    }
    // Rays met it in this pixel, or met something else there, but would have met it here.
    let size = vec2<i32>(textureDimensions(shine));
    let p = vec2<i32>(floor(in.clip.xy)) - vec2<i32>(frame.gi.zw);
    if (all(p >= vec2<i32>(0)) && all(p < size)
        && u32(textureLoad(shine, p, 0).a + 0.5) == (in.object_id & 0xffffu)) {
        return false;
    }
    return in.base_color.a * textureSampleLevel(t_base, s_mat, in.uv, 0.0).a < 0.01;
}

// Material inputs after textures. Discards masked fragments.
fn surface(in: VertexOut, front: bool) -> Surface {
    var s: Surface;
    s.base = in.base_color * textureSample(t_base, s_mat, in.uv);
    if ((in.params.w >= 0.0 && s.base.a < in.params.w) || (in.params.w < -1.5 && blank(in, s.base.a))) {
        discard;
    }
    var n = normalize(in.normal);
    // A mirroring transform flips the winding, so facing is judged against its sign.
    let dp1 = dpdx(in.world_pos);
    let dp2 = dpdy(in.world_pos);
    // A normal that lies nearly in its surface has no other side: blades of grass are lit as the
    // ground below them.
    let face = cross(dp1, dp2);
    let edgewise = abs(dot(n, face)) < 0.5 * length(face);
    if (front != (in.params.z >= 0.0) && !edgewise) {
        n = -n;
    }
    // Normal map in a cotangent frame from screen derivatives (no tangent attribute).
    let tn = textureSample(t_normal, s_mat, in.uv).xyz * 2.0 - 1.0;
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    // Screen y runs down, which turns this frame round: that is right for b, as green in a
    // glTF normal map points up the image (against v), but t must follow u.
    let t = -(dp2perp * duv1.x + dp1perp * duv2.x);
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    // As glTF has it: t goes where u grows on the surface, b stands square to it, and both are
    // as long as n, also where the picture lies askew.
    var along = cross(b, n);
    along = along * select(-1.0, 1.0, dot(along, t) >= 0.0);
    var across = cross(n, along);
    across = across * select(-1.0, 1.0, dot(across, b) >= 0.0);
    let inv = inverseSqrt(max(dot(along, along), 1e-20));
    let perturbed = normalize((along * tn.x + across * tn.y) * inv + n * tn.z);
    // Without UV variation there is no frame; keep the geometric normal.
    s.n = select(n, perturbed, max(dot(t, t), dot(b, b)) > 1e-20);
    let mr = textureSample(t_mr, s_mat, in.uv);
    s.rough = clamp(in.params.y * mr.g * textureSample(t_rough, s_mat, in.uv).r, 0.03, 1.0);
    s.metallic = clamp(in.params.x * mr.b, 0.0, 1.0);
    s.occlusion = textureSample(t_occ, s_mat, in.uv).r;
    s.emissive = in.emissive * textureSample(t_emit, s_mat, in.uv).rgb;
    return s;
}

struct ColorOut {
    @location(0) color: vec4<f32>,
};

// Traced light for this object at a pixel. On an outline the pixel's own ray may have met
// something else: then its neighbours'. a: 1 if any was found.
fn traced(clip: vec4<f32>, id: u32) -> vec4<f32> {
    if (frame.gi.y < 0.5) {
        return vec4<f32>(0.0);
    }
    let size = vec2<i32>(textureDimensions(shine));
    let at = vec2<i32>(floor(clip.xy)) - vec2<i32>(frame.gi.zw);
    for (var ring = 0; ring < 3; ring = ring + 1) {
        var acc = vec4<f32>(0.0);
        for (var y = -ring; y <= ring; y = y + 1) {
            for (var x = -ring; x <= ring; x = x + 1) {
                let p = at + vec2<i32>(x, y);
                if (any(p < vec2<i32>(0)) || any(p >= size)) {
                    continue;
                }
                let s = textureLoad(shine, p, 0);
                if (u32(s.a + 0.5) == id) {
                    acc = acc + vec4<f32>(s.rgb, 1.0);
                }
            }
        }
        if (acc.a > 0.0) {
            return vec4<f32>(acc.rgb / acc.a, 1.0);
        }
    }
    return vec4<f32>(0.0);
}

// Undo pack_normal in gi.rs (octahedral, 11 bits a side, plus 1).
fn unpack_normal(p: f32) -> vec3<f32> {
    let k = u32(p) - 1u;
    let e = vec2<f32>(f32(k / 2048u), f32(k % 2048u)) / 2047.0 * 2.0 - 1.0;
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    if (n.z < 0.0) {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), e >= vec2<f32>(0.0));
        n = vec3<f32>((1.0 - abs(e.yx)) * s, n.z);
    }
    return normalize(n);
}

// Bounced light at a surface point: the nearest texels that lie on the same surface,
// or, for details smaller than a texel, the best match nearby.
struct Around {
    light: vec4<f32>,
    // Share of the lamps' light that glass lets through.
    through: vec3<f32>,
};

// How much texel `p` says about a point at texel coordinates `at`.
fn texel_weight(p: vec2<i32>, at: vec2<f32>, ring: i32, reach: f32, pos: vec3<f32>, n: vec3<f32>) -> f32 {
    let s = textureLoad(gi_surface, p, 0);
    if (s.w < 0.5) {
        return 0.0;
    }
    let d = abs(at - vec2<f32>(p));
    let near = max(1.0 - d / f32(ring + 1), vec2<f32>(0.0)) + 0.01;
    let m = unpack_normal(s.w);
    let off = abs(dot(pos - s.xyz, m)) / reach;
    let facing = max(dot(n, m), 0.0);
    // The tiny floor keeps a value where nothing matches.
    return near.x * near.y * (exp(-off * off) * pow(facing, 16.0) + 1e-6);
}

// Share of an area light's light that arrives, found like the bounced light.
fn panel_shadow(layer: i32, clip: vec4<f32>, pos: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let at = clip.xy / frame.gi.x - 0.5;
    let size = vec2<i32>(textureDimensions(gi_surface));
    let base = vec2<i32>(floor(at));
    let reach = pixel_reach(pos) + 1e-5;
    var acc = vec3<f32>(0.0);
    var sum = 0.0;
    for (var ring = 0; ring < 2; ring = ring + 1) {
        for (var y = -ring; y <= ring + 1; y = y + 1) {
            for (var x = -ring; x <= ring + 1; x = x + 1) {
                let p = clamp(base + vec2<i32>(x, y), vec2<i32>(0), size - 1);
                let w = texel_weight(p, at, ring, reach, pos, n);
                acc = acc + textureLoad(gi_panels, p, layer, 0).rgb * w;
                sum = sum + w;
            }
        }
        if (sum > 0.02) {
            break;
        }
    }
    return select(vec3<f32>(1.0), acc / max(sum, 1e-12), sum > 0.0);
}

// Share of a clamped cosine lobe about z that an area light fills, after `m` turns the
// directions to it into the lobe's frame: `Panel::share` in area.rs.
fn panel_share(i: u32, pos: vec3<f32>, m: mat3x3<f32>) -> f32 {
    let c = frame.light_dir[i].xyz - pos;
    let sx = frame.light_axis[i].xyz;
    let sy = frame.light_inner[i].xyz;
    if (dot(c, cross(sy, sx)) >= 0.0) {
        return 0.0;
    }
    var corners = array<vec3<f32>, 4>(m * (c - sx - sy), m * (c - sx + sy), m * (c + sx + sy), m * (c + sx - sy));
    // The part above the horizon.
    var above: array<vec3<f32>, 5>;
    var n = 0;
    for (var k = 0; k < 4; k = k + 1) {
        let a = corners[k];
        let b = corners[(k + 1) % 4];
        if (a.z > 0.0) {
            above[n] = normalize(a);
            n = n + 1;
        }
        if ((a.z > 0.0) != (b.z > 0.0)) {
            above[n] = normalize(a + (b - a) * (a.z / (a.z - b.z)));
            n = n + 1;
        }
    }
    if (n < 3) {
        return 0.0;
    }
    var sum = 0.0;
    for (var k = 0; k < n; k = k + 1) {
        let a = above[k];
        let b = above[(k + 1) % n];
        let across = cross(a, b);
        let s = length(across);
        sum = sum + across.z * select(1.0, atan2(s, dot(a, b)) / max(s, 1e-6), s > 1e-6);
    }
    return abs(sum) / (2.0 * PI);
}

fn area_cell(p: vec2<i32>, below: i32) -> vec4<f32> {
    return textureLoad(area_table, p + vec2<i32>(0, below), 0);
}

fn area_look_up(at: vec2<f32>, below: i32) -> vec4<f32> {
    let p = min(vec2<i32>(at), vec2<i32>(30));
    let f = at - vec2<f32>(p);
    return mix(mix(area_cell(p, below), area_cell(p + vec2<i32>(1, 0), below), f.x),
               mix(area_cell(p + vec2<i32>(0, 1), below), area_cell(p + vec2<i32>(1, 1), below), f.x), f.y);
}

fn bounced_light(clip: vec4<f32>, pos: vec3<f32>, n: vec3<f32>) -> Around {
    let at = clip.xy / frame.gi.x - 0.5;
    let size = vec2<i32>(textureDimensions(gi_light));
    let base = vec2<i32>(floor(at));
    let reach = pixel_reach(pos) + 1e-5;
    var acc = vec4<f32>(0.0);
    var through = vec3<f32>(0.0);
    var sum = 0.0;
    let glass = all(vec2<i32>(textureDimensions(gi_through)) == size);
    // 2x2 around the point first, then 4x4.
    for (var ring = 0; ring < 2; ring = ring + 1) {
        for (var y = -ring; y <= ring + 1; y = y + 1) {
            for (var x = -ring; x <= ring + 1; x = x + 1) {
                let p = clamp(base + vec2<i32>(x, y), vec2<i32>(0), size - 1);
                let w = texel_weight(p, at, ring, reach, pos, n);
                acc = acc + textureLoad(gi_light, p, 0) * w;
                if (glass) {
                    through = through + textureLoad(gi_through, p, 0).rgb * w;
                }
                sum = sum + w;
            }
        }
        if (sum > 0.02) {
            break;
        }
    }
    var o: Around;
    o.light = acc / max(sum, 1e-12);
    o.through = vec3<f32>(1.0);
    if (glass && sum > 0.0) {
        o.through = through / sum;
    }
    return o;
}

// GGX highlight with height-correlated Smith visibility, without the Fresnel term.
fn highlight(a2: f32, n_dot_h: f32, n_dot_l: f32, n_dot_v: f32) -> f32 {
    let dd = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * dd * dd);
    let vis = 0.5 / (n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - a2) + a2)
                   + n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - a2) + a2));
    return d * vis;
}

// Sheen of cloth: the distribution of Estevez and Kulla with the visibility of Neubelt.
fn sheen_light(rough: f32, n_dot_h: f32, n_dot_l: f32, n_dot_v: f32) -> f32 {
    let inv = 1.0 / max(rough * rough, 0.0064);
    let d = (2.0 + inv) * pow(max(1.0 - n_dot_h * n_dot_h, 0.0), inv * 0.5) / (2.0 * PI);
    return d / (4.0 * (n_dot_l + n_dot_v - n_dot_l * n_dot_v));
}

// Share of even light that a white sheen sends to the camera: a fit of the integral.
fn sheen_share(rough: f32, x: f32) -> f32 {
    let r = vec4<f32>(1.0, rough, rough * rough, rough * rough * rough);
    let k = dot(r, vec4<f32>(2.025, -8.677, 11.173, -5.074))
        + x * (dot(r, vec4<f32>(-23.083, 96.64, -148.991, 74.239))
        + x * (dot(r, vec4<f32>(32.86, -170.503, 289.603, -152.37))
        + x * dot(r, vec4<f32>(-24.268, 116.304, -190.822, 99.049))));
    return clamp(exp(k), 0.0, 1.0);
}

struct Shaded {
    hdr: vec3<f32>,
    // Floor coverage after its edge fade (1 elsewhere).
    alpha: f32,
    // 1: `hdr` is the colour of a cartoon, shown as it is.
    plain: f32,
};

fn brightness(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// How bright a white thing looks in this light, 0..1.
fn looks(light: f32) -> f32 {
    return pow(clamp(tone_mapped(vec3<f32>(max(light, 0.0))).g, 0.0, 1.0), 1.0 / 2.2);
}

// Colour of a cartoon: that of the body, in a few steps of the light on it (`white`: what a
// white surface would send back), and a hard highlight where it is glossy.
fn cartoon(body: vec3<f32>, white: vec3<f32>, gloss: f32, glint: f32, glow: vec3<f32>) -> vec3<f32> {
    let n = f32(frame.counts.y);
    let light = brightness(white);
    let x = looks(light) * n;
    let edge = clamp(fwidth(x), 1e-3, 0.5);
    let step_up = smoothstep(1.0 - edge, 1.0, fract(x));
    var level = 1.0;
    if (n > 1.5) {
        level = 0.3 + 0.7 * min(floor(x) + step_up, n - 1.0) / (n - 1.0);
    }
    let tint = mix(vec3<f32>(1.0), white / max(light, 1e-6), 0.6);
    let shine = smoothstep(glint - 0.03, glint + 0.03, looks(gloss));
    let c = mix(body * tint * pow(level, 2.2), vec3<f32>(1.0), shine * 0.8);
    return min(c + tone_mapped(glow), vec3<f32>(1.0));
}

fn shade(in: VertexOut, front: bool) -> Shaded {
    let s = surface(in, front);
    let n = s.n;
    let v = to_viewer(in.world_pos);
    let n_dot_v = max(dot(n, v), 1e-4);
    let a = s.rough * s.rough;
    let a2 = a * a;
    let clear = f32(in.object_id >> 24u) / 255.0;
    let dielectric = select(0.04, f32((in.object_id >> 17u) & 127u) / 255.0, clear > 0.0);
    var f0 = mix(vec3<f32>(dielectric), s.base.rgb, s.metallic);
    let filmed = f32(in.film.x & 255u) / 255.0;
    if (filmed > 0.0) {
        let seen = film_light(in.film, normalize(in.normal), f0, n_dot_v);
        f0 = mix(f0, seen, filmed);
    }
    // Strips of hair stand for round hairs, which are never seen edge-on: `Instance::edge`.
    let edge = select(1.0, 0.15, in.ground > 0.05 && in.ground < 0.15);
    let diffuse_color = s.base.rgb * (1.0 - s.metallic) * (1.0 - clear);

    // Traced reflections and glass, which hold the area lights if the surface is smooth.
    var p = vec4<f32>(0.0);
    if ((in.object_id >> 16u) > 0u) {
        p = traced(in.clip, in.object_id & 0xffffu);
    }
    if (in.params.w < -1.5 && p.a > 0.0) {
        // Traced whole, with what is behind it.
        var o: Shaded;
        o.hdr = p.rgb;
        o.alpha = 1.0;
        o.plain = 0.0;
        return o;
    }
    // Lacquer on top, the sheen of cloth, and light under the surface.
    let coats = unpack4x8unorm(u32(in.finish.x));
    let coat = coats.x;
    let coat_rough = max(coats.y, 0.03);
    let sheen = vertex_color(in.finish.y);
    let sheened = in.finish.y > 0.0;
    let under = in.finish.z > 0.0 && clear == 0.0 && p.a > 0.0;
    // The traced picture is the one in the coat, if there is one.
    // `SHARP` in shine.rs: in rougher ones lamps are worked out, not traced.
    let mirrors_panels = p.a > 0.0 && s.rough < 0.04 && coat == 0.0 && !under;
    let coat_mirrors = p.a > 0.0 && coat_rough < 0.04 && !under;
    let flat_n = normalize(in.normal);
    let side_n = flat_n * select(-1.0, 1.0, dot(flat_n, n) > 0.0);
    let bumpy = dot(side_n, n) < 0.99999;

    // On the land of a photo: the light it had when the photo was taken.
    // On a floor that only shows its shadows: all the light it would have with nothing on it.
    let bare = in.ground > 0.5 && frame.background.w > 1.5;
    let on_photo = bare || (in.ground > 0.5 && frame.disc_dir.w > 0.5);
    let coat_v = max(dot(side_n, v), 1e-4);
    let coat_f = coat * (0.04 + 0.96 * pow(1.0 - min(coat_v, 1.0), 5.0));
    let coat_a2 = coat_rough * coat_rough * coat_rough * coat_rough;
    var sheen_e = 0.0;
    if (sheened) {
        sheen_e = sheen_share(coats.z, min(n_dot_v, 1.0));
    }
    // What the layers above leave for the surface itself.
    let below = (1.0 - coat_f) * (1.0 - max(max(sheen.r, sheen.g), sheen.b) * sheen_e);
    let solid_color = diffuse_color * select(1.0, 0.0, under);
    var open = vec3<f32>(0.0);
    // The light on it as a white surface would send it back, for cartoons.
    var white = vec3<f32>(0.0);
    var direct = vec3<f32>(0.0);
    // Area lights with traced shadows, which have the colour of glass in them.
    var panels = vec3<f32>(0.0);
    for (var i = 0u; i < frame.counts.x; i = i + 1u) {
        let ld = frame.light_dir[i];
        let about = u32(frame.light_inner[i].w);
        let group = about >> 1u;
        if (group > 0u && ((in.film.z >> (group - 1u)) & 1u) == 0u) {
            continue;
        }
        if (ld.w > 2.5) {
            // Grooves of a normal map do not see a panel that is behind the surface itself.
            var risen = 1.0;
            if (bumpy) {
                let c = ld.xyz - in.world_pos;
                let top = dot(c, side_n) + abs(dot(frame.light_axis[i].xyz, side_n)) + abs(dot(frame.light_inner[i].xyz, side_n));
                risen = clamp(top / length(c) * 20.0, 0.0, 1.0);
                if (risen <= 0.0) {
                    continue;
                }
            }
            let t0 = v - n * dot(n, v);
            let t1 = select(normalize(cross(n, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9))),
                            normalize(t0), dot(t0, t0) > 1e-10);
            let turn = transpose(mat3x3<f32>(t1, cross(n, t1), n));
            let at = vec2<f32>(s.rough, sqrt(1.0 - min(n_dot_v, 1.0))) * 31.0;
            let c = area_look_up(at, 0);
            let total = area_look_up(at, 32);
            let f = f0 + (1.0 - f0) * total.y / max(total.x, 1e-4);
            var share = panel_share(i, in.world_pos, turn) * risen;
            var got = (1.0 - f) * solid_color * share;
            let mirrored = (about & 1u) == 0u;
            if (!mirrors_panels && mirrored) {
                let m = mat3x3<f32>(vec3<f32>(c.x, 0.0, c.z), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(c.y, 0.0, c.w));
                got = got + f * total.x * risen * panel_share(i, in.world_pos, m * turn);
            }
            got = got * below + sheen * (sheen_e * share * (1.0 - coat_f));
            if (coat > 0.0 && !coat_mirrors && mirrored) {
                let at = vec2<f32>(coat_rough, sqrt(1.0 - min(coat_v, 1.0))) * 31.0;
                let c = area_look_up(at, 0);
                let total = area_look_up(at, 32);
                let m = mat3x3<f32>(vec3<f32>(c.x, 0.0, c.z), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(c.y, 0.0, c.w));
                got = got + coat * (0.04 * total.x + 0.96 * total.y) * panel_share(i, in.world_pos, m * turn);
            }
            if (all(got <= vec3<f32>(0.0))) {
                continue;
            }
            got = got * frame.light_color[i].rgb;
            open = open + got;
            let layer = i32(frame.light_color[i].w) - 1;
            if (layer >= 0 && clear <= 0.5) {
                let seen = panel_shadow(layer, in.clip, in.world_pos, side_n);
                panels = panels + got * seen;
                white = white + share * seen * frame.light_color[i].rgb;
                continue;
            }
            if (frame.light_shadow[i].w > 0.5) {
                let seen = point_shadow_factor(frame.light_shadow[i], in.world_pos, flat_n, ld.xyz, in.clip, 24);
                got = got * seen;
                share = share * seen;
            }
            direct = direct + got;
            white = white + share * frame.light_color[i].rgb;
            continue;
        }
        var l = -ld.xyz;
        var atten = 1.0;
        if (i32(frame.cloud_map.w) == i32(i) + 1) {
            atten = cloud_share(in.world_pos);
        }
        if (ld.w > 0.5) {
            // Point light: inverse square, with glTF's smooth window to zero at `range`.
            let to_light = ld.xyz - in.world_pos;
            let d2 = max(dot(to_light, to_light), 1e-6);
            l = to_light * inverseSqrt(d2);
            atten = 1.0 / d2;
            let range = frame.light_color[i].w;
            if (range > 0.0) {
                let q = d2 / (range * range);
                let win = clamp(1.0 - q * q, 0.0, 1.0);
                atten = atten * win * win;
            }
            if (ld.w > 1.5) {
                // Spot cone, as glTF: squared linear ramp from the outer to the inner cone.
                let axis = frame.light_axis[i];
                let c = dot(-l, axis.xyz);
                let t = clamp((c - axis.w) / max(frame.light_inner[i].x - axis.w, 1e-4), 0.0, 1.0);
                atten = atten * t * t;
            } else if (frame.light_inner[i].x > 0.5) {
                atten = atten * lamp_share(u32(frame.light_inner[i].x) - 1u, frame.light_axis[i], -l);
            }
            if (atten <= 0.0) {
                continue;
            }
        }
        let n_dot_l = dot(n, l);
        if (n_dot_l < 0.0 && in.finish.w > 0.5 && atten > 0.0) {
            // From behind through a leaf: what comes out is a brighter, yellower green.
            let lit = flat_n * select(-1.0, 1.0, dot(flat_n, l) > 0.0);
            var shade = atten;
            if (ld.w < 0.5) {
                if (frame.light_shadow[i].w > 0.5) {
                    shade = shade * shadow_factor(frame.light_shadow[i], in.world_pos, lit, in.clip);
                }
            } else if (frame.light_shadow[i].w > 0.5) {
                shade = shade * point_shadow_factor(frame.light_shadow[i], in.world_pos, lit, ld.xyz, in.clip, 14);
            }
            let sent = -n_dot_l / PI * shade * frame.light_color[i].rgb;
            direct = direct + solid_color * vec3<f32>(1.1, 0.95, 0.4) * sent;
            white = white + 0.8 * sent;
            continue;
        }
        // Facing away, or outside the lamp's cone or range.
        if (n_dot_l <= 0.0 || atten <= 0.0) {
            continue;
        }
        if (bumpy) {
            atten = atten * clamp(dot(side_n, l) * 20.0, 0.0, 1.0);
            if (atten <= 0.0) {
                continue;
            }
        }
        let h = normalize(l + v);
        let n_dot_h = max(dot(n, h), 0.0);
        let v_dot_h = max(dot(v, h), 0.0);
        let grazing = pow(1.0 - v_dot_h, 5.0);
        let f = f0 + (max(vec3<f32>(edge), f0) - f0) * grazing;
        // In a mirror the flames themselves are seen, not the lamp in them.
        let mark = select(0.0, frame.light_inner[i].y, ld.w < 1.5 && (in.object_id >> 16u) > 0u);
        let flames = mark == 1.0 || (mark == 2.0 && max(f0.r, max(f0.g, f0.b)) > 0.5);
        let spec = highlight(select(a2, max(a2, 0.1), edge < 1.0), n_dot_h, n_dot_l, n_dot_v) * f * select(1.0, 0.0, flames && s.rough < 0.08);
        let diff = (1.0 - f) * solid_color / PI;
        var shade = atten;
        if (ld.w < 0.5) {
            if (frame.light_shadow[i].w > 0.5) {
                shade = shade * shadow_factor(frame.light_shadow[i], in.world_pos, side_n, in.clip);
            }
        } else if (frame.light_shadow[i].w > 0.5) {
            shade = shade * point_shadow_factor(frame.light_shadow[i], in.world_pos, side_n, ld.xyz, in.clip, 14);
        }
        var sent = (diff + spec) * below;
        if (sheened) {
            sent = sent + sheen * (sheen_light(coats.z, n_dot_h, n_dot_l, n_dot_v) * (1.0 - coat_f));
        }
        if (coat > 0.0) {
            var c = highlight(coat_a2, max(dot(side_n, h), 0.0), max(dot(side_n, l), 1e-4), coat_v);
            c = select(c, 0.0, flames && coat_rough < 0.08);
            sent = sent + coat * (0.04 + 0.96 * grazing) * c;
        }
        let got = sent * n_dot_l * frame.light_color[i].rgb;
        direct = direct + got * shade;
        white = white + n_dot_l / PI * shade * frame.light_color[i].rgb;
        if (bare || (on_photo && ld.w < 0.5 && dot(l, frame.disc_dir.xyz) > 0.99999)) {
            open = open + got * atten;
        }
    }

    let r = reflect(-v, n);
    // Light from the surroundings: the environment, as far as it is visible, and what other
    // surfaces send back. Without tracing, all of the environment and nothing else.
    var around: Around;
    around.light = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    around.through = vec3<f32>(1.0);
    // The image is made without the glass, so it holds nothing for glass itself.
    if (frame.gi.x > 0.0 && clear <= 0.5) {
        around = bounced_light(in.clip, in.world_pos, side_n);
        direct = direct * around.through;
    }
    if (frame.volume.z > 0.0) {
        let last = 1.0 - 0.5 / f32(textureDimensions(veil).z);
        let v = textureSampleLevel(veil, smooth_sampler, vec3<f32>(in.clip.xy * frame.volume.zw, last), 0.0).r;
        direct = direct * v;
        panels = panels * v;
    }
    let irradiance = environment(n, 1.0) * frame.env.x * around.light.a + around.light.rgb;
    var prefiltered = environment(r, s.rough) * frame.env.x * around.light.a + around.light.rgb;
    var glass = vec3<f32>(0.0);
    if ((in.object_id >> 16u) > 0u) {
        if (clear > 0.0) {
            // The rays saw everything but the lamps' highlights and the solid part.
            if (p.a > 0.0) {
                glass = p.rgb;
                prefiltered = vec3<f32>(0.0);
            } else {
                glass = environment(-v, s.rough) * frame.env.x * s.base.rgb * clear;
            }
        } else if (p.a > 0.0 && coat == 0.0 && !under) {
            prefiltered = p.rgb;
        }
    }
    let spec_occ = clamp(pow(n_dot_v + s.occlusion, exp2(-16.0 * s.rough - 1.0)) - 1.0 + s.occlusion, 0.0, 1.0);
    var ambient = solid_color * irradiance * s.occlusion
                + prefiltered * env_brdf(f0, edge, s.rough, n_dot_v) * spec_occ;
    if (under) {
        ambient = ambient + diffuse_color * p.rgb * ((1.0 - f0) * s.occlusion);
    }
    if (sheened || coat > 0.0) {
        ambient = ambient * below + sheen * irradiance * (sheen_e * s.occlusion * (1.0 - coat_f));
    }
    if (coat > 0.0) {
        let r = reflect(-v, side_n);
        var seen = environment(r, coat_rough) * frame.env.x * around.light.a + around.light.rgb;
        if (p.a > 0.0 && !under && clear == 0.0) {
            seen = p.rgb;
        }
        ambient = ambient + coat * seen * env_brdf(vec3<f32>(0.04), 1.0, coat_rough, coat_v) * spec_occ;
    }

    var o: Shaded;
    o.hdr = direct + panels + ambient + glass + s.emissive;
    if (in.params.w < -1.5) {
        // Not traced, for want of room: over what is around instead of what is behind.
        o.hdr = mix(environment(-v, 0.0) * frame.env.x, o.hdr, clamp(s.base.a, 0.0, 1.0));
    }
    o.alpha = 1.0;
    o.plain = 0.0;
    if (frame.counts.y > 0u && !bare) {
        white = white * around.through + irradiance * s.occlusion;
        if (under) {
            white = p.rgb;
        }
        var body = diffuse_color;
        let rest = o.hdr - s.emissive;
        var gloss = brightness(rest - diffuse_color * white);
        // Nothing dull has highlights.
        var glint = select(0.5, 2.0, min(s.rough, select(1.0, coat_rough, coat > 0.0)) > 0.45);
        if (s.metallic > 0.5) {
            body = f0;
            white = rest / max(f0, vec3<f32>(0.02));
            gloss = brightness(white);
            glint = 0.93;
        }
        let c = cartoon(body, white, gloss, glint, s.emissive);
        if (clear < 0.5) {
            o.hdr = c;
            o.plain = 1.0;
        }
    }
    if (on_photo) {
        open = open + (diffuse_color * environment(n, 1.0)
            + environment(r, s.rough) * env_brdf(f0, edge, s.rough, n_dot_v)) * frame.env.x;
        if (bare && frame.env.z < 3.5) {
            // What is behind went through a camera's curve, which leaves shadows lighter beside
            // the lit floor than the light itself is: the same curve here.
            o.hdr = tone_mapped(o.hdr) / max(tone_mapped(open), vec3<f32>(1e-6));
        } else {
            o.hdr = o.hdr / max(open, vec3<f32>(1e-6));
        }
    }
    if (in.ground > 0.5) {
        o.alpha = 1.0 - smoothstep(0.2, 0.95, length(in.uv - vec2<f32>(0.5)) * 2.0);
    }
    return o;
}

fn tone_mapped(hdr: vec3<f32>) -> vec3<f32> {
    if (frame.env.z > 3.5) {
        // For measuring: `wide` in the runtime.
        return clamp(log2(max(hdr, vec3<f32>(exp2(-12.0)))) / 24.0 + 0.5, vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (frame.env.z > 2.5) {
        return clamp(hdr, vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (frame.env.z > 1.5) {
        return agx(hdr);
    } else if (frame.env.z > 0.5) {
        return pbr_neutral(hdr);
    }
    return aces(hdr);
}

// Smoke and fire in front of what is at this depth: light, and share let through.
fn veiled(clip: vec4<f32>, depth: f32) -> vec4<f32> {
    if (frame.volume.z <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let n = f32(textureDimensions(veil).z);
    let k = clamp((depth - frame.volume.x) / (frame.volume.y - frame.volume.x), 0.0, 1.0);
    let at = vec3<f32>(clip.xy * frame.volume.zw, (k * (n - 2.0) + 0.5) / n);
    return textureSampleLevel(veil, smooth_sampler, at, 0.0);
}

fn haze_at(y: f32) -> f32 {
    return exp(min(-frame.haze.y * y, 3.0));
}

// Share of light that gets to `eye` from `far` metres along `d` (`Air::through`; below 0: from
// beyond everything).
fn through_air(eye: vec3<f32>, d: vec3<f32>, reach: f32) -> f32 {
    if (frame.haze.x <= 0.0) {
        return 1.0;
    }
    var far = reach;
    if (far < 0.0 && d.y < 0.0) {
        // The land that goes on below the horizon.
        far = select(1e9, eye.y / -d.y, eye.y > 0.0);
    }
    if (far < 0.0 && frame.haze.y == 0.0) {
        return 1.0;
    }
    if (frame.haze.y == 0.0) {
        return exp(-frame.haze.x * far);
    }
    let rise = frame.haze.y * d.y;
    var length = 0.0;
    if (far < 0.0) {
        length = haze_at(eye.y) / max(rise, 1e-6);
    } else if (abs(rise * far) < 1e-2) {
        length = far * haze_at(eye.y + d.y * far * 0.5);
    } else {
        length = (haze_at(eye.y) - haze_at(eye.y + d.y * far)) / rise;
    }
    return exp(-frame.haze.x * length);
}

// Light of the haze in direction `d` (`Air::light`).
fn air_light(d: vec3<f32>) -> vec3<f32> {
    let c = environment(normalize(normalize(vec3<f32>(d.x, 0.0, d.z + 1e-9)) + vec3<f32>(0.0, 0.004, 0.0)), 0.0) * frame.env.x;
    if (frame.haze_tint.w > 0.0) {
        return frame.haze_tint.rgb * dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    }
    return c;
}

// The light `c` of what is `far` metres away in direction `d`, as it gets here.
fn hazed(c: vec3<f32>, eye: vec3<f32>, d: vec3<f32>, far: f32) -> vec3<f32> {
    if (frame.haze.x <= 0.0) {
        return c;
    }
    return mix(air_light(d), c, through_air(eye, d, far));
}

// Height of the eye over which haze lies before the sky.
fn eye_for_sky() -> vec3<f32> {
    return frame.camera_pos.xyz * frame.camera_pos.w;
}

// What shows in direction `d` where there is nothing.
fn backdrop(d: vec3<f32>, clip: vec4<f32>) -> vec3<f32> {
    let veil = veiled(clip, 1e30);
    if (frame.background.w > 0.5) {
        if (frame.volume.z <= 0.0) {
            return frame.background.rgb;
        }
        // Shown as it is, so the smoke is mapped alone.
        return min(frame.background.rgb * veil.a + tone_mapped(veil.rgb), vec3<f32>(1.0));
    }
    let c = hazed(environment(d, 0.0) * frame.env.x, eye_for_sky(), d, -1.0);
    return tone_mapped(c * veil.a + veil.rgb);
}

fn hash3(p: vec3<f32>) -> vec3<f32> {
    var q = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    q = q + dot(q, q.yxz + 33.33);
    return fract((q.xxy + q.yxx) * q.zyx);
}

fn soft_noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    var sum = 0.0;
    for (var k = 0u; k < 8u; k = k + 1u) {
        let c = vec3<f32>(f32(k & 1u), f32((k >> 1u) & 1u), f32(k >> 2u));
        let w = mix(1.0 - u, u, c);
        sum = sum + w.x * w.y * w.z * hash3(i + c + 71.0).x;
    }
    return sum;
}

// Stars about `d`, a pixel `px` wide: one at most in each cell of a net on a cube.
fn stars(d: vec3<f32>, px: f32, cells: f32, share: f32) -> vec3<f32> {
    let a = abs(d);
    var uv = d.yz / a.x;
    var face = select(1.0, 2.0, d.x > 0.0);
    if (a.y >= a.x && a.y >= a.z) {
        uv = d.xz / a.y;
        face = select(3.0, 4.0, d.y > 0.0);
    } else if (a.z >= a.x) {
        uv = d.xy / a.z;
        face = select(5.0, 6.0, d.z > 0.0);
    }
    let stretch = max(a.x, max(a.y, a.z));
    let at = uv * cells;
    let cell = floor(at);
    let h = hash3(vec3<f32>(cell + 200.0, face * 17.0 + cells));
    if (h.z > share) {
        return vec3<f32>(0.0);
    }
    let r = hash3(vec3<f32>(cell + 500.0, face * 31.0 + cells));
    let off = (at - cell - 0.2 - 0.6 * h.xy) / cells * stretch;
    let size = max(px * 0.8, 0.0007);
    let near = exp(-dot(off, off) / (size * size));
    // Many faint ones, few bright ones, some of them bluish, some orange.
    let bright = 0.1 + 0.9 * r.x * r.x * r.x * r.x;
    return mix(vec3<f32>(1.0, 0.8, 0.6), vec3<f32>(0.75, 0.86, 1.0), r.y) * bright * near;
}

// What the night adds to the sky, as shown: stars, the Milky Way, and never quite black.
fn night_sky(d: vec3<f32>, px: f32) -> vec3<f32> {
    // Low down the air swallows them.
    let clear = smoothstep(0.0, 0.25, d.y);
    let across = dot(d, normalize(vec3<f32>(0.55, 0.45, -0.7)));
    let band = exp(-across * across * 22.0);
    let cloud = soft_noise(d * 5.0) * 0.6 + soft_noise(d * 13.0) * 0.4;
    let milky = band * smoothstep(0.3, 0.8, cloud);
    var c = stars(d, px, 15.0, 0.45) * 2.2 + stars(d, px, 45.0, 0.25 + 0.6 * milky) * 0.8;
    c = c + vec3<f32>(0.034, 0.036, 0.048) * milky;
    return c * clear + vec3<f32>(0.0022, 0.0038, 0.0085) * (1.4 - 0.7 * d.y);
}

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec2<f32>,
};

// One triangle over the whole picture, behind everything.
@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    let at = vec2<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0);
    var out: SkyOut;
    out.clip = vec4<f32>(at, 1e-30, 1.0);
    out.at = at;
    return out;
}

@fragment
fn fs_sky(in: SkyOut) -> ColorOut {
    if (frame.background.w > 0.5) {
        var plain: ColorOut;
        plain.color = vec4<f32>(backdrop(vec3<f32>(0.0, 1.0, 0.0), in.clip), 1.0);
        return plain;
    }
    let far = frame.rays * vec4<f32>(in.at, 0.5, 1.0);
    let d = normalize(far.xyz / far.w);
    let to_sun = frame.disc_dir.xyz;
    // Distance from the middle of the sun in units of its radius.
    let off = length(d - to_sun) / 0.00465;
    let width = max(fwidth(off), 1e-4);
    var sun = 1.0 - smoothstep(1.0 - width, 1.0 + width, off);
    // The ground hides it.
    sun = sun * step(0.0, d.y) * step(0.0, dot(d, to_sun));
    let through = through_air(eye_for_sky(), d, -1.0);
    if (frame.env.y > 2.5) {
        // Closed clouds hide it.
        sun = sun * sky_level(d, 0).a;
    }
    let veil = veiled(in.clip, 1e30);
    let disc = frame.disc_color.rgb * through * veil.a + veil.rgb;
    let px = length(fwidth(d)) * 0.7;
    var out: ColorOut;
    let night = frame.night.x > 0.0 && d.y > 0.0;
    if (!night && (frame.moon_dir.w == 0.0 || d.y <= 0.0)) {
        out.color = vec4<f32>(mix(backdrop(d, in.clip), tone_mapped(disc), sun), 1.0);
        return out;
    }
    var hdr = environment(d, 0.0) * frame.env.x;
    var more = vec3<f32>(0.0);
    if (night) {
        // Clouds hide the stars.
        more = night_sky(d, px) * frame.night.x * sky_level(d, 0).a;
    }
    if (frame.moon_dir.w != 0.0 && sky_level(d, 0).a > 0.02) {
        let m = frame.moon_dir.xyz;
        let side = normalize(cross(vec3<f32>(0.0, 1.0, 0.0001), m));
        let radius = 0.00465 * frame.moon_color.w;
        // On its disc: right, up and towards us, as seen from the ground.
        let p = vec2<f32>(-dot(d, side), dot(d, cross(m, side))) / radius;
        let away = select(1e6, length(p), dot(d, m) > 0.0);
        let cover = 1.0 - smoothstep(-px, px, (away - 1.0) * radius);
        let n = vec3<f32>(p, sqrt(max(1.0 - away * away, 0.0)));
        let lit = abs(frame.moon_dir.w);
        let turn = acos(clamp(2.0 * lit - 1.0, -1.0, 1.0)) * sign(frame.moon_dir.w);
        // Rock looks as bright at the edge as in the middle.
        let light = dot(n, vec3<f32>(sin(turn), 0.0, cos(turn)));
        let day = smoothstep(-0.02, 0.18 + 0.25 * (1.0 - lit), light);
        let spots = soft_noise(n * 1.7 + 3.0) * 0.6 + soft_noise(n * 4.0) * 0.28 + soft_noise(n * 11.0) * 0.12;
        let rock = mix(1.0, 0.45, smoothstep(0.42, 0.62, spots));
        // The dark part: light from the earth, and the air in front.
        let dark = 0.012 + 0.043 * lit;
        more = mix(more, frame.moon_color.rgb * max(rock * day, dark), cover);
        // A glow in the air about it.
        let glow = 0.06 * lit / (1.0 + away * away * 0.4);
        more = more + frame.moon_color.rgb * glow * (1.0 - cover);
    }
    hdr = hazed(mix(hdr + more, frame.disc_color.rgb, sun), eye_for_sky(), d, -1.0);
    out.color = vec4<f32>(tone_mapped(hdr * veil.a + veil.rgb), 1.0);
    return out;
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) front: bool) -> ColorOut {
    let sh = shade(in, front);
    let veil = veiled(in.clip, in.view_depth);
    var out: ColorOut;
    if (in.ground > 0.5 && frame.background.w > 1.5) {
        // Nothing but the shadow on what is behind.
        let left = mix(vec3<f32>(1.0), min(sh.hdr, vec3<f32>(1.0)), sh.alpha);
        out.color = vec4<f32>(min(frame.background.rgb * left * veil.a + tone_mapped(veil.rgb), vec3<f32>(1.0)), 1.0);
        return out;
    }
    if (in.ground > 0.5 && frame.disc_dir.w > 0.5) {
        // The land in the photo, darker where objects keep its light off.
        let d = -to_viewer(in.world_pos);
        let land = environment(d, 0.0) * frame.env.x * mix(vec3<f32>(1.0), sh.hdr, sh.alpha);
        out.color = vec4<f32>(tone_mapped(land * veil.a + veil.rgb), 1.0);
        return out;
    }
    let ahead = -to_viewer(in.world_pos);
    let far = in.view_depth / max(dot(ahead, -vec3<f32>(frame.view[0].z, frame.view[1].z, frame.view[2].z)), 1e-3);
    let hdr = hazed(sh.hdr, in.world_pos - ahead * far, ahead, far) * veil.a + veil.rgb;
    var ldr = tone_mapped(hdr);
    if (sh.plain > 0.5) {
        ldr = min(sh.hdr * veil.a + tone_mapped(veil.rgb), vec3<f32>(1.0));
    }
    // Fade the floor into the background towards its edge.
    if (sh.alpha < 1.0) {
        ldr = mix(backdrop(-to_viewer(in.world_pos), in.clip), ldr, sh.alpha);
    }
    out.color = vec4<f32>(ldr, 1.0);
    return out;
}

struct IdOut {
    @location(0) object_id: u32,
    @location(1) depth: f32,
};

// Object-ID and depth pass: single-sampled so values are exact, never blended.
@fragment
fn fs_ids(in: VertexOut, @builtin(front_facing) front: bool) -> IdOut {
    // Sampled unconditionally: implicit-derivative sampling must stay in uniform control flow.
    let alpha = in.base_color.a * textureSample(t_base, s_mat, in.uv).a;
    if ((in.params.w >= 0.0 && alpha < in.params.w) || (in.params.w < -1.5 && alpha < 0.01)) {
        discard;
    }
    var out: IdOut;
    // The high bits carry material flags.
    out.object_id = in.object_id & 0xffffu;
    // The floor keeps id 0 (background) and marks its depth negative: ambient occlusion
    // reads it, and it is cleared before the depth image is written.
    out.depth = select(in.view_depth, -in.view_depth, in.ground > 0.5);
    return out;
}

struct LayersOut {
    // In all of them, a: 1 where there is something.
    @location(0) base: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) finish: vec4<f32>,
};

// What the surface itself is like, whatever the light.
@fragment
fn fs_layers(in: VertexOut, @builtin(front_facing) front: bool) -> LayersOut {
    let s = surface(in, front);
    // Such a floor is no thing of its own: only shadows show on it.
    if (in.ground > 0.5 && (frame.background.w > 1.5 || frame.disc_dir.w > 0.5)) {
        discard;
    }
    var out: LayersOut;
    out.base = vec4<f32>(min(s.base.rgb, vec3<f32>(1.0)), 1.0);
    out.normal = vec4<f32>(s.n * 0.5 + 0.5, 1.0);
    out.finish = vec4<f32>(s.occlusion, s.rough, s.metallic, 1.0);
    return out;
}
