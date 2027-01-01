//! The container of `.blend` files: blocks of structures, and at the end a description of
//! those structures. A program that reads the file goes by that description, so it need name
//! only what is written; whatever else the reader knows starts out as zero.
//!
//! Written from what such files say about themselves.

use std::collections::HashMap;
use std::sync::LazyLock;

/// The structures written, as `name: type field, field; ...`. Room between fields is made by
/// itself. None is a `Library`, but Blender asks about it before anything else.
const WRITTEN: &str = "
DrawDataList: void *first, *last
ListBase: void *first, *last
ID: void *next, *prev; ID *newid; Library *lib; AssetMetaData *asset_data; char name[66]; short flag; int us
Library: ID id; char name[1024]
FileGlobal: char subvstr[4]; short subversion, minversion, minsubversion; Scene *curscene; ViewLayer *cur_view_layer; int fileflags; char filename[1024]
AnimData: bAction *action; int flag; short act_blendmode, act_extendmode; float act_influence
bAction: ID id; ListBase curves; int flag, idroot
FCurve: FCurve *next, *prev; BezTriple *bezt; int totvert; short flag, extend; char *rna_path; int array_index
BezTriple: float vec[3][3]; char ipo; uchar h1, h2; char easing
Object: ID id; AnimData *adt; short type, partype; char parsubstr[64]; Object *parent; bPose *pose; void *data; ListBase modifiers; Material **mat; char *matbits; int totcol, actcol; float loc[3], size[3], dscale[3], quat[4], dquat[4], rotAxis[3], drotAxis[3], obmat[4][4], parentinv[4][4]; short flag, rotmode; char dt, empty_drawtype; float empty_drawsize; float col[4]; short restrictflag, shapenr
Mesh: ID id; AnimData *adt; Key *key; Material **mat; int totvert, totedge, totpoly, totloop; int *poly_offset_indices; CustomData vdata, edata, pdata, ldata; ListBase vertex_group_names; float loc[3], size[3]; char texflag, editflag; ushort flag; float smoothresh; char *active_color_attribute, *default_color_attribute; short totcol
CustomData: CustomDataLayer *layers; int totlayer, maxlayer, totsize
CustomDataLayer: int type, offset, flag, active, active_rnd, active_clone, active_mask, uid; char name[68]; void *data
MDeformVert: MDeformWeight *dw; int totweight, flag
MDeformWeight: int def_nr; float weight
bDeformGroup: bDeformGroup *next, *prev; char name[64]; char flag
Key: ID id; AnimData *adt; KeyBlock *refkey; char elemstr[32]; int elemsize; ListBase block; ID *from; int totkey; short flag; char type; float ctime; int uidgen
KeyBlock: KeyBlock *next, *prev; float pos, curval; short type, relative, flag; int totelem, uid; void *data; char name[64]; float slidermin, slidermax
ModifierData: ModifierData *next, *prev; int type, mode; short flag, ui_expand_flag; char name[64]
ArmatureModifierData: ModifierData modifier; short deformflag, multi; Object *object
bArmature: ID id; AnimData *adt; ListBase bonebase; int flag, drawtype; short deformflag, pathflag; int layer_used, layer
Bone: Bone *next, *prev, *parent; ListBase childbase; char name[64]; float roll, head[3], tail[3], bone_mat[3][3]; int flag; char inherit_scale_mode; float arm_head[3], arm_tail[3], arm_mat[4][4], arm_roll, dist, weight, xwidth, length, zwidth, rad_head, rad_tail, ease1, ease2, scale_in[3], scale_out[3], size[3]; int layer; short segments
bPose: ListBase chanbase; short flag
bPoseChannel: bPoseChannel *next, *prev; char name[64]; short flag; Bone *bone; bPoseChannel *parent; float custom_scale, custom_scale_xyz[3], loc[3], size[3], quat[4], rotAxis[3]; short rotmode
Material: ID id; AnimData *adt; short flag; float r, g, b, a, specr, specg, specb, spec, roughness, metallic; char use_nodes, pr_type; bNodeTree *nodetree; float alpha_threshold; char blend_method, blend_shadow, blend_flag
bNodeTree: ID id; AnimData *adt; ID *owner_id; char idname[64]; ListBase nodes, links; int type, flag
bNode: bNode *next, *prev; ListBase inputs, outputs; char name[64]; int identifier, flag; char idname[64]; short type, custom1, custom2; float custom3, custom4; ID *id; void *storage; float locx, locy, width, height; char label[64]; float color[3]
bNodeSocket: bNodeSocket *next, *prev; char identifier[64], name[64]; short type, flag, limit, in_out; char idname[64]; void *default_value
bNodeSocketValueFloat: int subtype; float value, min, max
bNodeSocketValueVector: int subtype; float value[3], min, max
bNodeSocketValueRGBA: float value[4]
bNodeLink: bNodeLink *next, *prev; bNode *fromnode, *tonode; bNodeSocket *fromsock, *tosock; int flag
ImageUser: int frames, sfra; char cycl; short flag
TexMapping: float loc[3], rot[3], size[3]; int flag; char projx, projy, projz, mapping; int type; float mat[4][4], min[3], max[3]
ColorMapping: float bright, contrast, saturation; int flag; float blend_color[3], blend_factor; int blend_type
NodeTexBase: TexMapping tex_mapping; ColorMapping color_mapping
NodeTexImage: NodeTexBase base; ImageUser iuser; int color_space, projection; float projection_blend; int interpolation, extension
NodeShaderNormalMap: int space; char uv_map[64]
NodeShaderVertexColor: char layer_name[64]
NodeShaderMix: int8_t data_type, factor_mode, clamp_factor, clamp_result, blend_type; char _pad[3]
NodeCombSepColor: int8_t mode
Image: ID id; char name[1024]; short source, type; int flag; ListBase packedfiles, tiles; short seam_margin; int gen_x, gen_y; float aspx, aspy; ColorManagedColorspaceSettings colorspace_settings; char alpha_mode
ColorManagedColorspaceSettings: char name[64]
ImageTile: ImageTile *next, *prev; int tile_number, gen_x, gen_y; char gen_type, gen_flag; short gen_depth; float gen_color[4]; char label[64]
ImagePackedFile: ImagePackedFile *next, *prev; PackedFile *packedfile; int view, tile_number; char filepath[1024]
PackedFile: int size, seek; void *data
Lamp: ID id; AnimData *adt; short type, flag; int mode; float r, g, b, energy_new, radius, spotsize, spotblend; short area_shape; float area_size, area_sizey, area_sizez, area_spread, sun_angle, bias, clipsta, clipend, cascade_max_dist, cascade_exponent, cascade_fade; int cascade_count; float contact_dist, contact_bias, contact_thickness, diff_fac, volume_fac, spec_fac, att_dist, shadow_softness_factor, shadow_trace_distance
Camera: ID id; AnimData *adt; char type; short flag; float passepartalpha, clipsta, clipend, lens, ortho_scale, drawsize, sensor_x, sensor_y, shiftx, shifty; char sensor_fit, panorama_type; CameraDOFSettings dof
CameraDOFSettings: float focus_distance, aperture_fstop, aperture_ratio
World: ID id; float horr, horg, horb, miststa, mistdist, aodist, aoenergy; int probe_resolution; short use_nodes; bNodeTree *nodetree
ColorManagedViewSettings: int flag; char look[64], view_transform[64]; float exposure, gamma
ColorManagedDisplaySettings: char display_device[64]
ImageFormatData: char imtype, depth, planes, quality, compress; ColorManagedViewSettings view_settings; ColorManagedDisplaySettings display_settings; ColorManagedColorspaceSettings linear_colorspace_settings
rctf: float xmin, xmax, ymin, ymax
CurveMapPoint: float x, y; short flag, shorty
CurveMap: short totpoint, flag; float range, mintable, maxtable, ext_in[2], ext_out[2]; CurveMapPoint *curve; short default_handle_type
CurveMapping: int flag, cur, preset; rctf curr, clipr; CurveMap cm[4]; float black[3], white[3], bwmul[3]
View3DShading: char type, prev_type; short flag; char light, background_type; float shadow_intensity, single_color[3], xray_alpha, cavity_valley_factor, cavity_ridge_factor, background_color[3]; int render_pass
SceneDisplay: float light_direction[3], shadow_shift, matcap_ssao_distance, matcap_ssao_attenuation; int matcap_ssao_samples; char viewport_aa, render_aa; View3DShading shading
RenderData: ImageFormatData im_format; int cfra, sfra, efra, images, framapto; short flag; float framelen, blurfac; int frame_step; short size; int xsch, ysch, tilex, tiley; int scemode, mode; short frs_sec; float xasp, yasp, frs_sec_base; int color_mgt_flag; float dither_intensity; char pic[1024]; float unit_line_thickness; char engine[32]; CurveMapping mblur_shutter_curve; rctf border; short simplify_subsurf, simplify_subsurf_render; float simplify_particles, simplify_particles_render, simplify_volumes
UnitSettings: float scale_length; char system; char system_rotation; short flag; char length_unit, mass_unit, time_unit, temperature_unit
ToolSettings: float doublimit; char selectmode; float uvcalc_margin; float proportional_size, select_thresh; char transform_pivot_point; float normal_vector[3]
PhysicsSettings: float gravity[3]; int flag, quick_cache_step
SceneEEVEE: int flag, gi_diffuse_bounces, gi_cubemap_resolution, gi_visibility_resolution; float gi_irradiance_smoothing, gi_glossy_clamp, gi_filter_quality, gi_cubemap_draw_size, gi_irradiance_draw_size; int taa_samples, taa_render_samples; int sss_samples; float sss_jitter_threshold, ssr_quality, ssr_max_roughness, ssr_thickness, ssr_border_fade, ssr_firefly_fac; float volumetric_start, volumetric_end; int volumetric_tile_size, volumetric_samples; float volumetric_sample_distribution, volumetric_light_clamp; int volumetric_shadow_samples; float gtao_distance, gtao_factor, gtao_quality, bokeh_overblur, bokeh_max_size, bokeh_threshold, bokeh_neighbor_max, bokeh_denoise_fac, bloom_color[3], bloom_threshold, bloom_knee, bloom_intensity, bloom_radius, bloom_clamp; int motion_blur_samples, motion_blur_max, motion_blur_steps, motion_blur_position; float motion_blur_shutter, motion_blur_depth_scale; int shadow_method, shadow_cube_size, shadow_pool_size, shadow_cascade_size; float light_threshold, overscan
Scene: ID id; AnimData *adt; Object *camera; World *world; ToolSettings *toolsettings; RenderData r; UnitSettings unit; PhysicsSettings physics_settings; ColorManagedViewSettings view_settings; ColorManagedDisplaySettings display_settings; ColorManagedColorspaceSettings sequencer_colorspace_settings; ListBase view_layers; Collection *master_collection; SceneDisplay display; SceneEEVEE eevee; float engine3d_light
Collection: ID id; ListBase gobject, children; uchar flag; int8_t color_tag
CollectionObject: CollectionObject *next, *prev; Object *ob
ViewLayer: ViewLayer *next, *prev; char name[64]; short flag; ListBase object_bases, layer_collections; LayerCollection *active_collection; int layflag, passflag; float pass_alpha_threshold; short cryptomatte_flag, cryptomatte_levels
LayerCollection: LayerCollection *next, *prev; Collection *collection; short flag; ListBase layer_collections
";

#[derive(Clone, Copy, PartialEq)]
enum Prim {
    One,
    Short,
    Int,
    Float,
    Ptr,
}

struct Struct {
    kind: usize,
    size: usize,
    /// Type and name of each field.
    fields: Vec<(usize, usize)>,
    /// Every number in it by its path: where, what and how many.
    flat: HashMap<String, (usize, Prim, usize)>,
}

struct Layout {
    names: Vec<String>,
    types: Vec<String>,
    lengths: Vec<usize>,
    structs: Vec<Struct>,
    by: HashMap<String, usize>,
}

fn place<T: PartialEq + Into<String>>(all: &mut Vec<String>, word: T) -> usize {
    let word = word.into();
    all.iter().position(|w| *w == word).unwrap_or_else(|| {
        all.push(word);
        all.len() - 1
    })
}

impl Layout {
    fn read(text: &str) -> Layout {
        let plain = [
            ("char", 1, Prim::One),
            ("uchar", 1, Prim::One),
            ("int8_t", 1, Prim::One),
            ("short", 2, Prim::Short),
            ("ushort", 2, Prim::Short),
            ("int", 4, Prim::Int),
            ("float", 4, Prim::Float),
            ("void", 0, Prim::Ptr),
        ];
        let mut all = Layout {
            names: Vec::new(),
            types: plain.iter().map(|p| p.0.to_owned()).collect(),
            lengths: plain.iter().map(|p| p.1).collect(),
            structs: Vec::new(),
            by: HashMap::new(),
        };
        // What holds another comes after it.
        let mut left: Vec<(&str, &str)> = text.lines().filter_map(|l| l.split_once(": ")).collect();
        while !left.is_empty() {
            let known = |kind: &str| all.by.contains_key(kind) || plain.iter().any(|p| p.0 == kind);
            let ready = left.iter().position(|(_, body)| {
                body.split("; ").all(|part| {
                    let (kind, names) = part.split_once(' ').unwrap_or((part, ""));
                    known(kind) || names.split(", ").all(|n| n.starts_with('*'))
                })
            });
            let Some(k) = ready else { break };
            let (name, body) = left.remove(k);
            all.add(name, body, &plain);
        }
        all
    }

    fn add(&mut self, name: &str, body: &str, plain: &[(&str, usize, Prim)]) {
        let mut made = Struct {
            kind: place(&mut self.types, name),
            size: 0,
            fields: Vec::new(),
            flat: HashMap::new(),
        };
        let mut pads = 0;
        let mut pad = |s: &mut Struct, to: usize, names: &mut Vec<String>| {
            let room = s.size.next_multiple_of(to) - s.size;
            if room > 0 {
                let name = place(names, format!("_pad_{pads}[{room}]"));
                s.fields.push((0, name));
                s.size += room;
                pads += 1;
            }
        };
        let mut widest = 4;
        for part in body.split("; ") {
            let (kind, names) = part.split_once(' ').unwrap_or((part, ""));
            for n in names.split(", ") {
                let counts = n.split('[').skip(1);
                let count: usize = counts
                    .filter_map(|c| c.trim_end_matches(']').parse::<usize>().ok())
                    .product();
                let word = n.split('[').next().unwrap_or(n).trim_start_matches('*');
                let inner = self.by.get(kind).copied();
                let (size, align, prim) = if n.starts_with('*') {
                    (8, 8, Some(Prim::Ptr))
                } else if let Some(p) = plain.iter().find(|p| p.0 == kind) {
                    (p.1, p.1.max(1), Some(p.2))
                } else {
                    let size = inner.map_or(0, |i| self.structs[i].size);
                    (size, 8, None)
                };
                widest = widest.max(align);
                pad(&mut made, align, &mut self.names);
                match (prim, inner) {
                    (Some(p), _) => {
                        made.flat.insert(word.to_owned(), (made.size, p, count));
                    }
                    (None, Some(i)) => {
                        for (path, (at, p, c)) in &self.structs[i].flat {
                            let to = (made.size + at, *p, *c);
                            made.flat.insert(format!("{word}.{path}"), to);
                        }
                    }
                    _ => {}
                }
                let kind = place(&mut self.types, kind);
                made.fields.push((kind, place(&mut self.names, n)));
                made.size += size * count;
            }
        }
        pad(&mut made, widest, &mut self.names);
        self.lengths.resize(self.types.len(), 0);
        self.lengths[made.kind] = made.size;
        self.by.insert(name.to_owned(), self.structs.len());
        self.structs.push(made);
    }

    /// The description as the file has it.
    fn bytes(&self) -> Vec<u8> {
        let mut out = b"SDNA".to_vec();
        let even = |out: &mut Vec<u8>| out.resize(out.len().next_multiple_of(4), 0);
        for (tag, words) in [(b"NAME", &self.names), (b"TYPE", &self.types)] {
            out.extend(tag);
            out.extend((words.len() as u32).to_le_bytes());
            for w in words {
                out.extend(w.as_bytes());
                out.push(0);
            }
            even(&mut out);
        }
        out.extend(b"TLEN");
        for k in 0..self.types.len() {
            let n = self.lengths.get(k).copied().unwrap_or(0);
            out.extend((n as u16).to_le_bytes());
        }
        even(&mut out);
        out.extend(b"STRC");
        out.extend((self.structs.len() as u32).to_le_bytes());
        for s in &self.structs {
            out.extend((s.kind as u16).to_le_bytes());
            out.extend((s.fields.len() as u16).to_le_bytes());
            for (kind, name) in &s.fields {
                out.extend((*kind as u16).to_le_bytes());
                out.extend((*name as u16).to_le_bytes());
            }
        }
        out
    }
}

static LAYOUT: LazyLock<Layout> = LazyLock::new(|| Layout::read(WRITTEN));

/// One structure being filled in.
#[derive(Clone)]
pub struct Rec {
    kind: usize,
    bytes: Vec<u8>,
}

impl Rec {
    pub fn new(kind: &str) -> Rec {
        let kind = LAYOUT.by.get(kind).copied().unwrap_or(0);
        Rec {
            kind,
            bytes: vec![0; LAYOUT.structs[kind].size],
        }
    }

    fn at(&self, path: &str) -> Option<(usize, Prim, usize)> {
        let found = LAYOUT.structs[self.kind].flat.get(path).copied();
        debug_assert!(found.is_some(), "no field {path}");
        found
    }

    /// Numbers that are no fractions.
    pub fn i(mut self, path: &str, v: &[i64]) -> Rec {
        if let Some((at, p, count)) = self.at(path) {
            debug_assert!(v.len() <= count && p != Prim::Float, "{path}");
            for (k, v) in v.iter().enumerate() {
                let size = match p {
                    Prim::One => 1,
                    Prim::Short => 2,
                    Prim::Int | Prim::Float => 4,
                    Prim::Ptr => 8,
                };
                let from = at + k * size;
                self.bytes[from..from + size].copy_from_slice(&v.to_le_bytes()[..size]);
            }
        }
        self
    }

    pub fn f(mut self, path: &str, v: &[f64]) -> Rec {
        if let Some((at, p, count)) = self.at(path) {
            debug_assert!(v.len() <= count && p == Prim::Float, "{path}");
            for (k, v) in v.iter().enumerate() {
                let from = at + k * 4;
                self.bytes[from..from + 4].copy_from_slice(&(*v as f32).to_le_bytes());
            }
        }
        self
    }

    /// Words, cut to what fits.
    pub fn s(mut self, path: &str, v: &str) -> Rec {
        if let Some((at, _, count)) = self.at(path) {
            let v = fit(v, count.saturating_sub(1));
            self.bytes[at..at + v.len()].copy_from_slice(v.as_bytes());
        }
        self
    }

    pub fn p(self, path: &str, to: u64) -> Rec {
        self.i(path, &[to as i64])
    }

    /// A list: its first and last.
    pub fn l(self, path: &str, all: &[u64]) -> Rec {
        let ends = [all.first(), all.last()].map(|v| v.copied().unwrap_or(0));
        self.p(&format!("{path}.first"), ends[0])
            .p(&format!("{path}.last"), ends[1])
    }
}

/// The start of a text of at most so many bytes.
pub fn fit(text: &str, most: usize) -> &str {
    let mut end = text.len().min(most);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The file as it grows.
pub struct Out {
    bytes: Vec<u8>,
    /// What belongs to the thing with a name that comes next; it stands behind that.
    held: Vec<u8>,
    next: u64,
    /// Something was larger than one block can be.
    pub too_large: bool,
}

impl Out {
    pub fn new() -> Out {
        Out {
            bytes: b"BLENDER-v400".to_vec(),
            held: Vec::new(),
            next: 0x1000,
            too_large: false,
        }
    }

    /// A place of its own for something; other things point to it by this.
    pub fn place(&mut self) -> u64 {
        self.next += 0x10;
        self.next
    }

    fn block(&mut self, code: &[u8], at: u64, kind: usize, count: usize, parts: &[&[u8]]) {
        let long: usize = parts.iter().map(|p| p.len()).sum();
        if long == 0 && code == b"DATA" {
            return;
        }
        self.too_large |= long > i32::MAX as usize;
        let mut tag = [0u8; 4];
        tag[..code.len()].copy_from_slice(code);
        let to = if code == b"DATA" {
            &mut self.held
        } else {
            &mut self.bytes
        };
        to.extend(tag);
        to.extend((long as u32).to_le_bytes());
        to.extend(at.to_le_bytes());
        to.extend((kind as u32).to_le_bytes());
        to.extend((count as u32).to_le_bytes());
        parts.iter().for_each(|p| to.extend(*p));
    }

    /// Something with a name of its own, before all `data` written since the last.
    pub fn id(&mut self, code: &[u8], at: u64, rec: &Rec) {
        self.block(code, at, rec.kind, 1, &[&rec.bytes]);
        self.bytes.append(&mut self.held);
    }

    pub fn data(&mut self, at: u64, rec: &Rec) {
        self.block(b"DATA", at, rec.kind, 1, &[&rec.bytes]);
    }

    /// Several side by side.
    pub fn many(&mut self, at: u64, all: &[Rec]) {
        if let Some(first) = all.first() {
            let parts: Vec<&[u8]> = all.iter().map(|r| &r.bytes[..]).collect();
            self.block(b"DATA", at, first.kind, all.len(), &parts);
        }
    }

    /// Plain numbers; returns where they are, or nothing when there are none.
    pub fn raw(&mut self, bytes: &[u8]) -> u64 {
        if bytes.is_empty() {
            return 0;
        }
        let at = self.place();
        let even = [0u8; 4];
        let more = bytes.len().next_multiple_of(4) - bytes.len();
        self.block(b"DATA", at, 0, 1, &[bytes, &even[..more]]);
        at
    }

    /// A list whose members point to one another; returns where each is.
    pub fn list(&mut self, all: Vec<Rec>) -> Vec<u64> {
        let at: Vec<u64> = all.iter().map(|_| self.place()).collect();
        self.list_at(&at, all);
        at
    }

    pub fn list_at(&mut self, at: &[u64], all: Vec<Rec>) {
        for (k, rec) in all.into_iter().enumerate() {
            let next = at.get(k + 1).copied().unwrap_or(0);
            let prev = if k > 0 { at[k - 1] } else { 0 };
            self.data(at[k], &rec.p("next", next).p("prev", prev));
        }
    }

    pub fn end(mut self) -> Vec<u8> {
        let at = self.place();
        self.block(b"DNA1", at, 0, 1, &[&LAYOUT.bytes()]);
        self.block(b"ENDB", 0, 0, 0, &[]);
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_structure_is_laid_out() {
        let lines = WRITTEN.lines().filter(|l| l.contains(": ")).count();
        assert_eq!(LAYOUT.structs.len(), lines);
        assert_eq!(LAYOUT.structs[0].size, 16);
        for s in &LAYOUT.structs {
            let name = &LAYOUT.types[s.kind];
            assert!(s.size % 4 == 0 && s.size > 0, "{name}");
            for (path, (at, p, _)) in &s.flat {
                let step = match p {
                    Prim::One => 1,
                    Prim::Short => 2,
                    Prim::Int | Prim::Float => 4,
                    Prim::Ptr => 8,
                };
                assert_eq!(at % step, 0, "{name}.{path}");
            }
        }
        let long = Rec::new("Object").s("id.name", &"OB\u{e9}".repeat(40));
        assert!(std::str::from_utf8(&long.bytes[16..82]).is_ok());
    }
}
