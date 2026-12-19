// Stage 2 forward shader: up to four directional lights, hemisphere ambient, Blinn-Phong
// specular weighted by roughness/metallic, ACES tone mapping. Physically based shading,
// shadows and environment lighting replace this in stage 3.

struct Frame {
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    camera_pos: vec4<f32>,
    // xyz: direction the light travels (unit); w unused
    light_dir: array<vec4<f32>, 4>,
    // rgb: colour * lux * exposure
    light_color: array<vec4<f32>, 4>,
    sky: vec4<f32>,
    ground: vec4<f32>,
    // x: number of lights
    counts: vec4<u32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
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
    // x: metallic, y: roughness, z: sign of the model matrix determinant
    @location(11) params: vec4<f32>,
    @location(12) emissive: vec4<f32>,
    @location(13) object_id: u32,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) base_color: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) emissive: vec3<f32>,
    @location(5) @interpolate(flat) object_id: u32,
    @location(6) view_depth: f32,
};

@vertex
fn vs_main(v: VertexIn, inst: InstanceIn) -> VertexOut {
    let model = mat4x4<f32>(inst.m0, inst.m1, inst.m2, inst.m3);
    let normal_m = mat3x3<f32>(inst.n0.xyz, inst.n1.xyz, inst.n2.xyz);
    let world = model * vec4<f32>(v.position, 1.0);
    var out: VertexOut;
    out.clip = frame.view_proj * world;
    out.world_pos = world.xyz;
    out.normal = normalize(normal_m * v.normal);
    out.base_color = inst.base_color;
    out.params = inst.params;
    out.emissive = inst.emissive.xyz;
    out.object_id = inst.object_id;
    out.view_depth = -(frame.view * world).z;
    return out;
}

struct FragOut {
    @location(0) color: vec4<f32>,
    @location(1) object_id: u32,
    @location(2) depth: f32,
};

fn aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) front: bool) -> FragOut {
    var n = normalize(in.normal);
    // A mirroring transform flips the winding, so facing is judged against its sign.
    let outward = front == (in.params.z >= 0.0);
    if (!outward) {
        n = -n;
    }
    let v = normalize(frame.camera_pos.xyz - in.world_pos);
    let metallic = in.params.x;
    let roughness = max(in.params.y, 0.04);
    let base = in.base_color.rgb;
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    let r2 = roughness * roughness;
    let shininess = max(2.0 / (r2 * r2) - 2.0, 1.0);

    var direct = vec3<f32>(0.0);
    for (var i = 0u; i < frame.counts.x; i = i + 1u) {
        let l = -frame.light_dir[i].xyz;
        let h = normalize(l + v);
        let n_dot_l = max(dot(n, l), 0.0);
        let diffuse = base * (1.0 - metallic);
        let spec = f0 * pow(max(dot(n, h), 0.0), shininess) * (shininess + 8.0) / 25.13;
        direct = direct + (diffuse + spec) * n_dot_l * frame.light_color[i].rgb;
    }

    // Ambient: a sky/ground gradient lights the diffuse part and is reflected by the
    // specular part (Schlick Fresnel, blurred toward the average as roughness grows).
    let hemi = mix(frame.ground.rgb, frame.sky.rgb, n.y * 0.5 + 0.5);
    let r = reflect(-v, n);
    let sharp = mix(frame.ground.rgb, frame.sky.rgb, smoothstep(-0.2, 0.2, r.y));
    let env = mix(sharp, (frame.sky.rgb + frame.ground.rgb) * 0.5, roughness);
    let n_dot_v = max(dot(n, v), 0.0);
    let fresnel = f0 + (max(vec3<f32>(1.0 - roughness), f0) - f0) * pow(1.0 - n_dot_v, 5.0);
    let ambient = hemi * 0.45 * base * (1.0 - metallic) + env * fresnel;

    let hdr = direct + ambient + in.emissive;
    var out: FragOut;
    out.color = vec4<f32>(aces(hdr), 1.0);
    out.object_id = in.object_id;
    out.depth = in.view_depth;
    return out;
}
