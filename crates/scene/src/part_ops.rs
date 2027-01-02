//! `part.create`: a solid part from steps, on a bench of its own.

use super::super::{apply_op, finite3, new_id, require, set_trs, AssetLoader, Changes, Ctx};
use super::physics_ops::invalid;
use super::{count, positive, prefix_path};
use crate::model::{Kind, MeshAsset, Scene};
use engine3d_geometry::extrude::{area2, crossing, extrude, regions, tidy};
use engine3d_geometry::flat::Area;
use engine3d_geometry::sweep::lathe;
use engine3d_geometry::thread::{hexagon, rod, Screw};
use engine3d_geometry::Mesh;
use engine3d_import::dxf;
use engine3d_protocol::{
    self as p, Axis, BooleanOp, EdgeSelector, ErrorCode, ErrorInfo, Op, Operand, PartHead,
};
use glam::{DMat4, DQuat, DVec2, DVec3};
use serde_json::json;

const MOST: usize = 500;
/// Of one outline of a drawing.
const MOST_HOLES: usize = 2000;
/// How far what is cut for a screw reaches beyond both ends, so that no skin stays there.
const OVER: f64 = 1e-6;
const SHAPES: &str =
    "box, cylinder, hex, sphere, torus, tube, extrude, lathe, text, drawing, hole, thread, or the ID of a mesh";

/// One step being done.
struct Step<'a> {
    cx: &'a Ctx,
    id: &'a str,
    s: &'a p::PartStep,
    cut: bool,
    assets: &'a dyn AssetLoader,
}

/// From where, which way and how long.
struct Along {
    from: DVec3,
    way: DVec3,
    length: f64,
}

impl Along {
    fn place(&self) -> Operand {
        let turn = DQuat::from_rotation_arc(DVec3::Y, self.way);
        at(self.from, turn)
    }
}

fn at(place: DVec3, turn: DQuat) -> Operand {
    Operand {
        mesh: String::new(),
        translation: Some(place.to_array()),
        rotation: Some(turn.normalize().to_array()),
        rotation_euler_deg: None,
        rotation_axis_angle_deg: None,
        scale: None,
        pattern: None,
        tag: None,
    }
}

impl Step<'_> {
    fn wrong(&self, field: &str, text: impl Into<String>) -> ErrorInfo {
        invalid(self.cx, field, self.id, text)
    }

    fn need<T: Clone>(&self, field: &str, v: &Option<T>, what: &str) -> Result<T, ErrorInfo> {
        v.clone()
            .ok_or_else(|| self.wrong(field, format!("a {what} needs `{field}`")))
    }

    fn size(&self, field: &str, v: Option<f64>, what: &str) -> Result<f64, ErrorInfo> {
        positive(self.cx, field, self.need(field, &v, what)?, self.id)
    }

    fn screw(&self) -> Result<Option<Screw>, ErrorInfo> {
        let Some(name) = &self.s.screw else {
            return Ok(None);
        };
        let found = Screw::named(name);
        let text = || format!("there is no screw `{name}`; there are {}", Screw::names());
        found.map(Some).ok_or_else(|| self.wrong("screw", text()))
    }

    fn segments(&self) -> Result<u32, ErrorInfo> {
        count(
            self.cx,
            "segments",
            self.s.segments.unwrap_or(48),
            3,
            self.id,
        )
    }

    fn middle(&self) -> Result<DVec3, ErrorInfo> {
        let v = finite3(self.cx, "at", self.s.at.unwrap_or_default())?;
        Ok(DVec3::from_array(v))
    }

    /// Where a long thing goes; `usual` is its length if nothing says so.
    fn along(&self, what: &str, usual: Option<f64>) -> Result<Along, ErrorInfo> {
        let s = self.s;
        if let Some(to) = s.to {
            if s.at.is_some() || s.height.is_some() || s.axis.is_some() {
                let text = "say `from` and `to`, or `at`, `height` and `axis`, not both";
                return Err(self.wrong("to", text));
            }
            let from = DVec3::from_array(finite3(self.cx, "from", s.from.unwrap_or_default())?);
            let way = DVec3::from_array(finite3(self.cx, "to", to)?) - from;
            let length = way.length();
            if length < 1e-9 {
                return Err(self.wrong("to", format!("`from` and `to` of a {what} are the same")));
            }
            return Ok(Along {
                from,
                way: way / length,
                length,
            });
        }
        let Some(height) = s.height.or(usual) else {
            let text = format!("a {what} needs `to` (and `from`), or `height` and `at`");
            return Err(self.wrong("to", text));
        };
        let length = positive(self.cx, "height", height, self.id)?;
        let way = match s.axis.unwrap_or(Axis::Y) {
            Axis::X => DVec3::X,
            Axis::Y => DVec3::Y,
            Axis::Z => DVec3::Z,
        };
        let from = match s.from {
            Some(f) => DVec3::from_array(finite3(self.cx, "from", f)?),
            None => self.middle()? - way * (length / 2.0),
        };
        Ok(Along { from, way, length })
    }

    fn hole(&self) -> Result<(Mesh, Operand), ErrorInfo> {
        if !self.cut {
            return Err(self.wrong("add", "a hole can only be cut"));
        }
        let along = self.along("hole", None)?;
        let screw = self.screw()?;
        let head = self.s.head.unwrap_or(PartHead::Plain);
        let need = || self.wrong("screw", "this `head` needs a `screw`, such as \"M5\"");
        let mut r = match (self.s.radius, screw, head) {
            (Some(r), ..) => positive(self.cx, "radius", r, self.id)?,
            (None, Some(s), PartHead::Tap) => s.tap / 2.0,
            (None, Some(s), _) => s.clear / 2.0,
            (None, None, _) => return Err(self.wrong("radius", "a hole needs `screw` or `radius`")),
        };
        let (a, b) = (-OVER, along.length + OVER);
        let mut line = vec![[0.0, a]];
        match head {
            PartHead::Plain | PartHead::Tap => {}
            PartHead::Insert => {
                let s = screw.ok_or_else(need)?;
                let text = "inserts are known for M2 to M6; give `radius` for others";
                r = s.insert.ok_or_else(|| self.wrong("screw", text))? / 2.0;
            }
            PartHead::Counterbore => {
                let [wide, deep] = screw.ok_or_else(need)?.bore;
                self.deep_enough(deep, along.length)?;
                line.extend([[wide / 2.0, a], [wide / 2.0, deep]]);
            }
            PartHead::Countersink => {
                let wide = screw.ok_or_else(need)?.sink / 2.0;
                self.deep_enough(wide - r, along.length)?;
                line.extend([[wide, a], [wide, 0.0], [r, wide - r]]);
            }
            PartHead::Nut => return Err(self.wrong("head", "`nut` is for `hex`")),
        }
        if line.len() == 1 || head == PartHead::Counterbore {
            line.push([r, line[line.len() - 1][1]]);
        }
        line.extend([[r, b], [0.0, b]]);
        let mesh = lathe(&line, None, false, 1, self.segments()?);
        let mut mesh = mesh.map_err(|e| self.wrong("radius", format!("{e:?}")))?;
        for f in &mut mesh.faces {
            f.tag = Some("hole".into());
        }
        Ok((mesh, along.place()))
    }

    fn deep_enough(&self, head: f64, length: f64) -> Result<(), ErrorInfo> {
        if head < length {
            return Ok(());
        }
        let text = format!("the head alone is {head:.4} m deep, the hole {length:.4} m");
        Err(self.wrong("to", text))
    }

    fn thread(&self) -> Result<(Mesh, Operand), ErrorInfo> {
        let s = self.s;
        let along = self.along("thread", None)?;
        let screw = self.screw()?;
        let size = match (s.radius, screw) {
            (Some(r), _) => positive(self.cx, "radius", r, self.id)? * 2.0,
            (None, Some(s)) => s.size,
            _ => return Err(self.wrong("screw", "a thread needs `screw`, or `radius` and `pitch`")),
        };
        let pitch = self.size("pitch", s.pitch.or(screw.map(|s| s.pitch)), "thread")?;
        let play = s.play.unwrap_or(if self.cut { 1e-4 } else { 0.0 });
        if !(0.0..size * 0.2).contains(&play) {
            return Err(self.wrong(
                "play",
                "must be 0 or a little more, less than a tenth of the width",
            ));
        }
        if pitch > size * 0.4 || pitch < size * 0.005 || along.length > pitch * 500.0 {
            let text = "from a 200th of the width to 0.4 of it, with at most 500 turns";
            return Err(self.wrong("pitch", text));
        }
        let play = if self.cut { -play } else { play };
        let mesh = rod(size, pitch, along.length, play, self.cut).map_err(|e| {
            self.cx
                .err(ErrorCode::UnsupportedGeometry, "", e.to_string())
                .with_id(self.id)
        })?;
        Ok((mesh, along.place()))
    }

    fn hex(&self) -> Result<(Mesh, Operand), ErrorInfo> {
        let screw = self.screw()?;
        let thick = match self.s.head {
            None => 1,
            Some(PartHead::Nut) => 2,
            Some(_) => return Err(self.wrong("head", "a hex has none, or `nut`")),
        };
        let along = self.along("hex", screw.map(|s| s.hex[thick]))?;
        let width = self.s.width.or(screw.map(|s| s.hex[0]));
        let play = self.s.play.unwrap_or(if self.cut { 1e-4 } else { 0.0 });
        let width = self.size("width", width, "hex")? + play * 2.0;
        let width = positive(self.cx, "play", width, self.id)?;
        Ok((hexagon(width, along.length), along.place()))
    }

    /// What the lines of a DXF enclose.
    fn drawing(&self, ch: &mut Changes) -> Result<Mesh, ErrorInfo> {
        let s = self.s;
        let path = self.need("file", &s.file, "drawing")?;
        let high = self.size("height", s.height, "drawing")?;
        let unit = match &s.unit {
            None => None,
            Some(u) => Some(dxf::unit(u).ok_or_else(|| {
                let text = format!("unknown unit `{u}`; there are mm, cm, dm, m, in and ft");
                self.wrong("unit", text)
            })?),
        };
        let bytes = (self.assets.load(&path)).map_err(|e| {
            let path = Some(format!("/ops/{}/file", self.cx.index));
            let op_index = Some(self.cx.index);
            ErrorInfo {
                path,
                op_index,
                ..e
            }
            .with_id(self.id)
        })?;
        let want = dxf::Want {
            layers: s.layers.as_deref(),
            unit,
            segments: self.segments()?,
        };
        let text = |e: String| format!("cannot use the drawing '{path}': {e}");
        let found = dxf::read(&bytes, want).map_err(|e| {
            let field = if e.starts_with(dxf::NO_LAYER) {
                "layers"
            } else {
                "file"
            };
            self.wrong(field, text(e))
        })?;
        let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
        for p in found.lines.iter().flatten() {
            (lo, hi) = (lo.min(*p), hi.max(*p));
        }
        let size = hi - lo;
        let fine = size.max_element() * 1e-6;
        let mut lines: Vec<Vec<DVec2>> = (found.lines.into_iter().map(tidy))
            .filter(|l| l.len() > 2 && area2(l).abs() > fine * fine)
            .collect();
        let refs: Vec<&[DVec2]> = lines.iter().map(|l| &l[..]).collect();
        let crossed = crossing(&refs).map(|(l, i)| lines[l][i]);
        let parts = match crossed {
            None => regions(std::mem::take(&mut lines)),
            Some(p) => {
                ch.warnings.push(format!(
                    "{}: outlines in '{path}' touch or cross near [{:.5}, {:.5}]; where two lie over each other is taken as open",
                    self.id, p.x, p.y
                ));
                Area::new(lines, true).regions(fine * 10.0, |p| p).0
            }
        };
        if parts.is_empty() {
            return Err(self.wrong("file", text("its outlines enclose nothing".into())));
        }
        let most = parts.iter().map(|r| r.holes.len()).max().unwrap_or(0);
        if most > MOST_HOLES {
            let e = format!("one part has {most} holes, at most {MOST_HOLES} can be made");
            return Err(self.wrong("file", text(e)));
        }
        let holes: usize = parts.iter().map(|r| r.holes.len()).sum();
        ch.notes.push(format!(
            "{}: '{path}' from [{:.5}, {:.5}] to [{:.5}, {:.5}] m, {} outlines, {holes} holes",
            self.id,
            lo.x,
            lo.y,
            hi.x,
            hi.y,
            parts.len()
        ));
        let told = |w: String| format!("{}: '{path}': {w}", self.id);
        ch.notes.extend(found.notes.into_iter().map(told));
        ch.warnings.extend(found.warnings.into_iter().map(told));
        if s.at.is_none() && ((lo + hi) / 2.0).length() > size.length() * 3.0 {
            let m = -(lo + hi) / 2.0;
            ch.warnings.push(format!(
                "{}: '{path}' lies far from its own zero; move it by [{:.5}, {:.5}] with `at`",
                self.id, m.x, m.y
            ));
        }
        let mut mesh = extrude(&parts, high, None)
            .map_err(|_| self.wrong("file", text("its outlines cannot be made solid".into())))?;
        // Laid down so that it reads right from where the axis points.
        let (turn, ends) = match s.axis.unwrap_or(Axis::Z) {
            Axis::Z => return Ok(mesh),
            Axis::Y => (
                DQuat::from_rotation_x(-90f64.to_radians()),
                ["top", "bottom"],
            ),
            Axis::X => (
                DQuat::from_rotation_y(90f64.to_radians()),
                ["right", "left"],
            ),
        };
        for f in &mut mesh.faces {
            f.tag = match f.tag.take().as_deref() {
                Some("front") => Some(ends[0].into()),
                Some("back") => Some(ends[1].into()),
                t => t.map(Into::into),
            };
        }
        Ok(mesh.transformed(&DMat4::from_quat(turn)))
    }

    /// Made by the op of the mesh itself.
    fn made(&self, op: serde_json::Value) -> Result<Mesh, ErrorInfo> {
        let mut op = op;
        op["id"] = json!("shape");
        let op: Op = serde_json::from_value(op)
            .map_err(|e| ErrorInfo::new(ErrorCode::Internal, e.to_string()))?;
        let (mut bench, mut ch) = (Scene::default(), Changes::default());
        apply_op(&mut bench, &op, self.cx.index, &mut ch).map_err(|e| e.with_id(self.id))?;
        let made = bench.meshes.remove("shape");
        Ok(made.map(|m| Mesh::clone(&m.mesh)).unwrap_or_default())
    }

    /// The shape, and where it goes. None: it is a mesh of the scene.
    fn shape(&self, what: &str, ch: &mut Changes) -> Result<(Option<Mesh>, Operand), ErrorInfo> {
        let s = self.s;
        let middle = at(self.middle()?, DQuat::IDENTITY);
        let (mesh, mut place) = match what {
            "box" => {
                let (size, mid) = match s.to {
                    Some(to) => {
                        let a = DVec3::from_array(finite3(
                            self.cx,
                            "from",
                            s.from.unwrap_or_default(),
                        )?);
                        let b = DVec3::from_array(finite3(self.cx, "to", to)?);
                        ((b - a).abs(), at((a + b) / 2.0, DQuat::IDENTITY))
                    }
                    None => {
                        let text = "a box needs `to` (and `from`), its corners, or `size` and `at`";
                        let size = s.size.ok_or_else(|| self.wrong("to", text))?;
                        (DVec3::from_array(finite3(self.cx, "size", size)?), middle)
                    }
                };
                if size.min_element() <= 0.0 {
                    let text = format!("the box is {size} m large; every side must be above 0");
                    let field = if s.to.is_some() { "to" } else { "size" };
                    return Err(self.wrong(field, text));
                }
                (Mesh::cuboid(size.to_array()), mid)
            }
            "cylinder" | "cone" => {
                let along = self.along(what, None)?;
                let r = self.size("radius", s.radius, what)?;
                let top = s.top_radius.or((what == "cone").then_some(0.0));
                let made = self.made(
                    json!({"op": "mesh.cylinder", "radius": r, "top_radius": top,
                    "height": along.length, "segments": self.segments()?}),
                )?;
                let up = DMat4::from_translation(DVec3::Y * (along.length / 2.0));
                (made.transformed(&up), along.place())
            }
            "hex" => self.hex()?,
            "hole" => self.hole()?,
            "thread" => self.thread()?,
            "sphere" => {
                let n = self.segments()?;
                let r = self.size("radius", s.radius, what)?;
                let rings = (n / 2).max(2);
                let op = json!({"op": "mesh.sphere", "radius": r, "segments": n, "rings": rings});
                (self.made(op)?, middle)
            }
            "torus" => {
                let r = self.size("radius", s.radius, what)?;
                let tube = self.size("tube", s.tube, what)?;
                let op = json!({"op": "mesh.torus", "radius": r, "tube": tube, "axis": s.axis,
                    "segments": self.segments()?, "sides": 24});
                (self.made(op)?, middle)
            }
            "tube" => {
                let path = self.need("path", &s.path, what)?;
                let r = self.size("radius", s.radius, what)?;
                let op = json!({"op": "mesh.tube", "path": path, "radius": r, "sides": 24,
                    "smooth": s.smooth});
                (self.made(op)?, middle)
            }
            "extrude" => {
                let outline = self.need("outline", &s.outline, what)?;
                let h = self.size("height", s.height, what)?;
                let op = json!({"op": "mesh.extrude", "outline": outline, "depth": h,
                    "axis": s.axis, "smooth": s.smooth});
                (self.made(op)?, middle)
            }
            "lathe" => {
                let profile = self.need("profile", &s.profile, what)?;
                let op = json!({"op": "mesh.lathe", "profile": profile, "axis": s.axis,
                    "smooth": s.smooth.unwrap_or(false), "segments": self.segments()?});
                (self.made(op)?, middle)
            }
            "drawing" => (self.drawing(ch)?, middle),
            "text" => {
                let text = self.need("text", &s.text, what)?;
                let size = self.size("width", s.width, what)?;
                let h = self.size("height", s.height, what)?;
                let op = json!({"op": "mesh.text", "text": text, "size": size, "depth": h});
                (self.made(op)?, middle)
            }
            _ => return Ok((None, middle)),
        };
        place.pattern.clone_from(&s.pattern);
        Ok((Some(mesh), place))
    }
}

/// The part as it grows, among copies of the meshes it uses.
struct Bench {
    scene: Scene,
    ch: Changes,
    /// What is there so far.
    part: Option<Operand>,
    /// What waits to be added, cut or kept at once.
    wait: Vec<Operand>,
    doing: BooleanOp,
    made: usize,
}

impl Bench {
    fn name(&mut self) -> String {
        self.made += 1;
        format!("part {}", self.made)
    }

    fn put(&mut self, mesh: Mesh) -> String {
        let name = self.name();
        self.scene.meshes.insert(name.clone(), MeshAsset::new(mesh));
        name
    }

    fn run(&mut self, cx: &Ctx, op: &Op, step: usize, id: &str) -> Result<(), ErrorInfo> {
        let field = format!("steps/{step}");
        apply_op(&mut self.scene, op, cx.index, &mut self.ch).map_err(|mut e| {
            // What the bench calls its fields means nothing outside.
            let inner = format!("/ops/{}/", cx.index);
            let known = ["edges", "width"].map(|f| format!("{inner}{f}"));
            if !e.path.as_ref().is_some_and(|p| known.contains(p)) {
                e.path = Some(inner);
            }
            let mut e = prefix_path(e, cx, &field).with_id(id);
            e.path = e.path.map(|p| p.trim_end_matches('/').to_owned());
            e.message = e.message.replace("'part ", "'step ");
            e
        })
    }

    /// Does what waits, and lays the part where it belongs.
    fn settle(&mut self, cx: &Ctx, step: usize, id: &str) -> Result<(), ErrorInfo> {
        let Some(part) = self.part.clone() else {
            return Ok(());
        };
        let tools = std::mem::take(&mut self.wait);
        if !tools.is_empty() || part.pattern.is_some() {
            let mut base = part;
            // A row of the first shape is joined before anything is taken from it.
            if base.pattern.is_some() && self.doing != BooleanOp::Union && !tools.is_empty() {
                base = self.boolean(cx, BooleanOp::Union, base, Vec::new(), (step, id))?;
            }
            let doing = if tools.is_empty() {
                BooleanOp::Union
            } else {
                self.doing
            };
            self.part = Some(self.boolean(cx, doing, base, tools, (step, id))?);
        } else if part.translation.is_some() || part.rotation.is_some() {
            let m = super::operand_matrix(cx, "", &part)?;
            let mut mesh = self.scene.meshes[&part.mesh].mesh.transformed(&m);
            if let Some(tag) = &part.tag {
                mesh.faces
                    .iter_mut()
                    .for_each(|f| f.tag = Some(tag.clone()));
            }
            self.part = Some(plain(self.put(mesh)));
        }
        Ok(())
    }

    fn boolean(
        &mut self,
        cx: &Ctx,
        operation: BooleanOp,
        base: Operand,
        tools: Vec<Operand>,
        (step, id): (usize, &str),
    ) -> Result<Operand, ErrorInfo> {
        let name = self.name();
        let op = Op::MeshBoolean(p::MeshBoolean {
            id: name.clone(),
            operation,
            base,
            tools,
        });
        self.run(cx, &op, step, id)?;
        Ok(plain(name))
    }

    fn bevel(
        &mut self,
        cx: &Ctx,
        source: String,
        s: &p::PartStep,
        (step, id): (usize, &str),
    ) -> Result<String, ErrorInfo> {
        let (width, segments) = match (s.round, s.chamfer) {
            (Some(r), _) => (r, 4),
            (None, Some(c)) => (c, 1),
            _ => return Ok(source),
        };
        let name = self.name();
        let op = Op::MeshBevel(p::MeshBevel {
            id: name.clone(),
            source,
            edges: (s.edges.clone()).unwrap_or_else(|| EdgeSelector::Tag("all".into())),
            width,
            segments: Some(segments),
        });
        self.run(cx, &op, step, id)?;
        Ok(name)
    }
}

fn plain(mesh: String) -> Operand {
    Operand {
        mesh,
        translation: None,
        rotation: None,
        ..at(DVec3::ZERO, DQuat::IDENTITY)
    }
}

pub fn part_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::PartCreate,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    let anew = o.replace == Some(true) && scene.nodes.contains_key(&o.id);
    let (mesh_id, mat) = (format!("{}_mesh", o.id), format!("{}_mat", o.id));
    if !anew {
        new_id(scene, cx, &o.id).map_err(|e| match e.code {
            ErrorCode::DuplicateId => e.with_hint("To change that part pass \"replace\": true."),
            _ => e,
        })?;
        new_id(scene, cx, &mesh_id)?;
    }
    if o.steps.is_empty() || o.steps.len() > MOST {
        let text = format!("give 1 to {MOST} steps, got {}", o.steps.len());
        return Err(invalid(cx, "steps", &o.id, text));
    }
    if let Some(m) = &o.material {
        require(scene, cx, "material", m, Kind::Material)?;
        if o.color.is_some() || o.roughness.is_some() || o.metallic.is_some() || o.coat.is_some() {
            let text = "say `material`, or `color`, `roughness`, `metallic` and `coat`, not both";
            return Err(invalid(cx, "material", &o.id, text));
        }
    }
    let mut b = Bench {
        scene: Scene::default(),
        ch: Changes::default(),
        part: None,
        wait: Vec::new(),
        doing: BooleanOp::Union,
        made: 0,
    };
    for (k, s) in o.steps.iter().enumerate() {
        let field = format!("steps/{k}");
        do_step((scene, assets), &mut b, cx, (k, &o.id), s).map_err(|e| {
            let done = format!("/ops/{}/{field}", cx.index);
            match &e.path {
                Some(p) if p.starts_with(&done) => e,
                Some(p) if p.matches('/').count() < 3 => ErrorInfo {
                    path: Some(done),
                    ..e
                },
                _ => prefix_path(e, cx, &field),
            }
        })?;
    }
    b.settle(cx, o.steps.len() - 1, &o.id)?;
    ch.warnings.append(&mut b.ch.warnings);
    ch.notes.append(&mut b.ch.notes);
    let Some(part) = b.part.and_then(|p| b.scene.meshes.remove(&p.mesh)) else {
        return Err(invalid(cx, "steps", &o.id, "nothing was added"));
    };

    let mut look = json!({"op": "material.create", "id": mat});
    let mut looks = o.color.is_some();
    if let Some([r, g, b]) = o.color {
        look["base_color"] = json!([r, g, b, 1]);
    }
    for (name, v) in [
        ("roughness", o.roughness),
        ("metallic", o.metallic),
        ("coat", o.coat),
    ] {
        if let Some(v) = v {
            look[name] = json!(v);
            looks = true;
        }
    }
    let mut ops = Vec::new();
    if looks {
        if anew && scene.materials.contains_key(&mat) {
            look["op"] = json!("material.update");
        }
        ops.push(look);
    }
    let material = o.material.clone().or(looks.then_some(mat));
    if anew {
        let id = match &scene.nodes[&o.id].mesh {
            Some(m) if *m == mesh_id => mesh_id,
            _ => {
                let text = format!("'{}' is not a part of part.create", o.id);
                return Err(invalid(cx, "replace", &o.id, text));
            }
        };
        scene.meshes.insert(id.clone(), part);
        ch.update(&id);
        ch.update(&o.id);
        let mut trs = scene.nodes[&o.id].local;
        set_trs(cx, &mut trs, o.at, None, o.rotation_euler_deg, None, None)?;
        if let Some(n) = scene.nodes.get_mut(&o.id) {
            std::sync::Arc::make_mut(n).local = trs;
        }
    } else {
        scene.meshes.insert(mesh_id.clone(), part);
        ch.create_quietly(&mesh_id);
        ops.push(json!({"op": "node.create", "id": o.id, "mesh": mesh_id,
            "translation": o.at, "rotation_euler_deg": o.rotation_euler_deg}));
    }
    for op in ops {
        let op: Op = serde_json::from_value(op)
            .map_err(|e| ErrorInfo::new(ErrorCode::Internal, e.to_string()))?;
        apply_op(scene, &op, cx.index, ch)?;
    }
    if let (Some(m), Some(n)) = (material, scene.nodes.get_mut(&o.id)) {
        std::sync::Arc::make_mut(n).material = Some(m);
    }
    Ok(())
}

fn do_step(
    (scene, assets): (&Scene, &dyn AssetLoader),
    b: &mut Bench,
    cx: &Ctx,
    (k, id): (usize, &str),
    s: &p::PartStep,
) -> Result<(), ErrorInfo> {
    let said = [
        (&s.add, BooleanOp::Union, "add"),
        (&s.cut, BooleanOp::Difference, "cut"),
        (&s.keep, BooleanOp::Intersection, "keep"),
    ];
    let mut said = said
        .into_iter()
        .filter_map(|(w, op, f)| Some((w.as_ref()?, op, f)));
    let first = said.next();
    if said.next().is_some() || s.round.is_some() && s.chamfer.is_some() {
        let text = "one step does one thing: add, cut, keep, round or chamfer";
        return Err(invalid(cx, "", id, text));
    }
    let Some((what, op, field)) = first else {
        if s.round.is_none() && s.chamfer.is_none() {
            let text = "a step needs one of `add`, `cut`, `keep`, `round` or `chamfer`";
            return Err(invalid(cx, "", id, text));
        }
        b.settle(cx, k.max(1) - 1, id)?;
        let Some(part) = b.part.take() else {
            return Err(invalid(cx, "", id, "the first step must `add` something"));
        };
        b.part = Some(plain(b.bevel(cx, part.mesh, s, (k, id))?));
        return Ok(());
    };
    if b.part.is_none() && op != BooleanOp::Union {
        return Err(invalid(
            cx,
            field,
            id,
            "the first step must `add` something",
        ));
    }
    let step = Step {
        cx,
        id,
        s,
        cut: op == BooleanOp::Difference,
        assets,
    };
    let (mesh, mut place) = step.shape(what, &mut b.ch)?;
    place.mesh = match mesh {
        Some(m) => b.put(m),
        None => {
            let Some(asset) = scene.meshes.get(what) else {
                let text = format!("there is no shape or mesh `{what}`");
                let hint = format!("There are: {SHAPES}.");
                return Err(invalid(cx, field, id, text).with_hint(hint));
            };
            let name = b.name();
            b.scene.meshes.insert(name.clone(), asset.clone());
            place.pattern.clone_from(&s.pattern);
            name
        }
    };
    place.mesh = b.bevel(cx, place.mesh, s, (k, id))?;
    place.tag.clone_from(&s.tag);
    if let Some([x, y, z]) = s.rotation_euler_deg {
        finite3(cx, "rotation_euler_deg", [x, y, z])?;
        let old = DQuat::from_array(place.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]));
        let turn = crate::quat_from_euler_deg([x, y, z]);
        place.rotation = Some((turn * old).normalize().to_array());
    }
    if b.part.is_none() {
        b.part = Some(place);
        return Ok(());
    }
    if op != b.doing || op == BooleanOp::Intersection {
        b.settle(cx, k.max(1) - 1, id)?;
        b.doing = op;
    }
    b.wait.push(place);
    Ok(())
}
