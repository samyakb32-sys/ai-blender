//! Versioned JSON contracts shared by the CLI, Python and MCP front ends.
//!
//! A [`Request`] carries a batch of [`Op`]s, applied atomically, and a list of
//! [`OutputRequest`]s that run against the committed revision. Every type here
//! derives `JsonSchema`; `schemas/request.v1.json` and `schemas/response.v1.json`
//! are generated from them and checked for drift by a test.
//!
//! Conventions (see `docs/design/DESIGN.md` section 3): metres, right-handed Y-up,
//! XYZW quaternions, cameras look down local -Z, 30 fps, colours in linear RGB.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The only protocol version this build accepts.
pub const PROTOCOL_VERSION: u32 = 1;

pub type Vec3 = [f64; 3];
pub type Quat = [f64; 4];
pub type Color4 = [f64; 4];

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// One transaction: ops are applied in order against private staged state and
/// published as a single new revision. Any op error discards the whole batch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Protocol version; must be 1.
    pub version: u32,
    /// Scene (session) name. Sessions are created on first use.
    #[serde(default = "default_scene")]
    pub scene: String,
    /// Optional idempotency key. Repeating an ID with an identical payload returns the
    /// recorded response; reusing it with a different payload is an error. A request that
    /// failed changed nothing and leaves its ID free.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// If set, the request fails with `REVISION_CONFLICT` unless it equals the current revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<u64>,
    #[serde(default)]
    pub ops: Vec<Op>,
    #[serde(default)]
    pub outputs: Vec<OutputRequest>,
}

fn default_scene() -> String {
    "default".to_owned()
}

/// A scene edit. The `op` field selects the variant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op")]
pub enum Op {
    #[serde(rename = "mesh.box")]
    MeshBox(MeshBox),
    #[serde(rename = "mesh.cylinder")]
    MeshCylinder(MeshCylinder),
    #[serde(rename = "mesh.sphere")]
    MeshSphere(MeshSphere),
    #[serde(rename = "mesh.torus")]
    MeshTorus(MeshTorus),
    #[serde(rename = "mesh.plane")]
    MeshPlane(MeshPlane),
    #[serde(rename = "mesh.cushion")]
    MeshCushion(MeshCushion),
    #[serde(rename = "mesh.lathe")]
    MeshLathe(MeshLathe),
    #[serde(rename = "mesh.tube")]
    MeshTube(MeshTube),
    #[serde(rename = "mesh.sweep")]
    MeshSweep(MeshSweep),
    #[serde(rename = "mesh.loft")]
    MeshLoft(MeshLoft),
    #[serde(rename = "node.move")]
    NodeMove(NodeMove),
    #[serde(rename = "motion.formula")]
    MotionFormula(MotionFormula),
    #[serde(rename = "mesh.gear")]
    MeshGear(MeshGear),
    #[serde(rename = "gears.turn")]
    GearsTurn(GearsTurn),
    #[serde(rename = "node.fade")]
    NodeFade(NodeFade),
    #[serde(rename = "value.animate")]
    ValueAnimate(ValueAnimate),
    #[serde(rename = "mesh.subdivide")]
    MeshSubdivide(MeshSubdivide),
    #[serde(rename = "mesh.sculpt")]
    MeshSculpt(MeshSculpt),
    #[serde(rename = "mesh.extrude")]
    MeshExtrude(MeshExtrude),
    #[serde(rename = "mesh.text")]
    MeshText(MeshText),
    #[serde(rename = "mesh.polygons")]
    MeshPolygons(MeshPolygons),
    #[serde(rename = "mesh.displace")]
    MeshDisplace(MeshDisplace),
    #[serde(rename = "mesh.terrain")]
    MeshTerrain(MeshTerrain),
    #[serde(rename = "mesh.unwrap")]
    MeshUnwrap(MeshUnwrap),
    #[serde(rename = "mesh.modify")]
    MeshModify(MeshModify),
    #[serde(rename = "mesh.bevel")]
    MeshBevel(MeshBevel),
    #[serde(rename = "mesh.boolean")]
    MeshBoolean(MeshBoolean),
    #[serde(rename = "mesh.import")]
    MeshImport(MeshImport),
    #[serde(rename = "mesh.delete")]
    MeshDelete(MeshDelete),
    #[serde(rename = "render.settings")]
    RenderSettings(Box<RenderSettings>),
    #[serde(rename = "scene.import")]
    SceneImport(SceneImport),
    #[serde(rename = "texture.create")]
    TextureCreate(TextureCreate),
    #[serde(rename = "material.create")]
    MaterialCreate(MaterialCreate),
    #[serde(rename = "material.nodes")]
    MaterialNodes(MaterialNodes),
    #[serde(rename = "material.update")]
    MaterialUpdate(MaterialUpdate),
    #[serde(rename = "node.create")]
    NodeCreate(NodeCreate),
    #[serde(rename = "node.update")]
    NodeUpdate(NodeUpdate),
    #[serde(rename = "node.delete")]
    NodeDelete(NodeDelete),
    #[serde(rename = "node.make_unique")]
    NodeMakeUnique(NodeMakeUnique),
    #[serde(rename = "node.deform")]
    NodeDeform(NodeDeform),
    #[serde(rename = "node.copy")]
    NodeCopy(NodeCopy),
    #[serde(rename = "node.pattern")]
    NodePattern(NodePattern),
    #[serde(rename = "node.scatter")]
    NodeScatter(NodeScatter),
    #[serde(rename = "physics.simulate")]
    PhysicsSimulate(PhysicsSimulate),
    #[serde(rename = "node.break")]
    NodeBreak(NodeBreak),
    #[serde(rename = "mesh.drape")]
    MeshDrape(MeshDrape),
    #[serde(rename = "mesh.hair")]
    MeshHair(MeshHair),
    #[serde(rename = "mesh.tree")]
    MeshTree(MeshTree),
    #[serde(rename = "mesh.liquid")]
    MeshLiquid(MeshLiquid),
    #[serde(rename = "volume.smoke")]
    VolumeSmoke(VolumeSmoke),
    #[serde(rename = "mesh.rope")]
    MeshRope(MeshRope),
    #[serde(rename = "mesh.formula")]
    MeshFormula(MeshFormula),
    #[serde(rename = "mesh.ocean")]
    MeshOcean(MeshOcean),
    #[serde(rename = "mesh.particles")]
    MeshParticles(MeshParticles),
    #[serde(rename = "volume.create")]
    VolumeCreate(VolumeCreate),
    #[serde(rename = "volume.delete")]
    VolumeDelete(VolumeDelete),
    #[serde(rename = "light.directional")]
    LightDirectional(LightDirectional),
    #[serde(rename = "light.sun")]
    LightSun(LightSun),
    #[serde(rename = "light.moon")]
    LightMoon(LightMoon),
    #[serde(rename = "light.point")]
    LightPoint(LightPoint),
    #[serde(rename = "light.spot")]
    LightSpot(LightSpot),
    #[serde(rename = "light.area")]
    LightArea(LightArea),
    #[serde(rename = "light.delete")]
    LightDelete(LightDelete),
    #[serde(rename = "camera.look_at")]
    CameraLookAt(CameraLookAt),
    #[serde(rename = "camera.delete")]
    CameraDelete(CameraDelete),
    #[serde(rename = "node.decal")]
    NodeDecal(NodeDecal),
    #[serde(rename = "node.bake")]
    NodeBake(NodeBake),
    #[serde(rename = "node.paint")]
    NodePaint(NodePaint),
    #[serde(rename = "model.svg")]
    ModelSvg(ModelSvg),
    #[serde(rename = "drawing.create")]
    DrawingCreate(DrawingCreate),
    #[serde(rename = "grass.create")]
    GrassCreate(GrassCreate),
    #[serde(rename = "part.create")]
    PartCreate(PartCreate),
    #[serde(rename = "lightning.create")]
    LightningCreate(LightningCreate),
    #[serde(rename = "flock.create")]
    FlockCreate(FlockCreate),
    #[serde(rename = "ground.tracks")]
    GroundTracks(GroundTracks),
    #[serde(rename = "model.create")]
    ModelCreate(ModelCreate),
    #[serde(rename = "house.create")]
    HouseCreate(HouseCreate),
    #[serde(rename = "city.create")]
    CityCreate(CityCreate),
    #[serde(rename = "animal.create")]
    AnimalCreate(AnimalCreate),
    #[serde(rename = "creature.create")]
    CreatureCreate(Box<CreatureCreate>),
    #[serde(rename = "character.create")]
    CharacterCreate(CharacterCreate),
    #[serde(rename = "character.move")]
    CharacterMove(CharacterMove),
    #[serde(rename = "character.speak")]
    CharacterSpeak(CharacterSpeak),
    #[serde(rename = "character.play")]
    CharacterPlay(CharacterPlay),
    #[serde(rename = "joints.swing")]
    JointsSwing(JointsSwing),
    #[serde(rename = "character.hold")]
    CharacterHold(CharacterHold),
    #[serde(rename = "character.ride")]
    CharacterRide(CharacterRide),
    #[serde(rename = "camera.move")]
    CameraMove(CameraMove),
    #[serde(rename = "camera.track")]
    CameraTrack(Box<CameraTrack>),
    #[serde(rename = "camera.frame")]
    CameraFrame(CameraFrame),
    #[serde(rename = "mesh.shapes")]
    MeshShapes(MeshShapes),
    #[serde(rename = "shape.set")]
    ShapeSet(ShapeSet),
    #[serde(rename = "skin.create")]
    SkinCreate(SkinCreate),
    #[serde(rename = "skin.delete")]
    SkinDelete(SkinDelete),
    #[serde(rename = "track.set")]
    TrackSet(TrackSet),
    #[serde(rename = "track.delete")]
    TrackDelete(TrackDelete),
    #[serde(rename = "constraint.rest")]
    ConstraintRest(ConstraintRest),
    #[serde(rename = "constraint.align")]
    ConstraintAlign(ConstraintAlign),
    #[serde(rename = "constraint.offset")]
    ConstraintOffset(ConstraintOffset),
    #[serde(rename = "constraint.attach")]
    ConstraintAttach(ConstraintAttach),
    #[serde(rename = "constraint.inside")]
    ConstraintInside(ConstraintInside),
    #[serde(rename = "constraint.mirror")]
    ConstraintMirror(ConstraintMirror),
    #[serde(rename = "constraint.line")]
    ConstraintLine(ConstraintLine),
    #[serde(rename = "constraint.circle")]
    ConstraintCircle(ConstraintCircle),
    #[serde(rename = "constraint.look_at")]
    ConstraintLookAt(ConstraintLookAt),
    #[serde(rename = "constraint.upright")]
    ConstraintUpright(ConstraintUpright),
    #[serde(rename = "constraint.yaw")]
    ConstraintYaw(ConstraintYaw),
    #[serde(rename = "constraint.reach")]
    ConstraintReach(ConstraintReach),
    #[serde(rename = "constraint.frame")]
    ConstraintFrame(ConstraintFrame),
    #[serde(rename = "constraint.delete")]
    ConstraintDelete(ConstraintDelete),
    /// Restore the state before the last committed edit, as a new revision. Must be the only op.
    #[serde(rename = "history.undo")]
    HistoryUndo(HistoryStep),
    /// Re-apply the last undone edit, as a new revision. Must be the only op.
    #[serde(rename = "history.redo")]
    HistoryRedo(HistoryStep),
}

impl Op {
    /// The wire name of the op, e.g. `"mesh.box"`.
    pub fn name(&self) -> &'static str {
        match self {
            Op::MeshBox(_) => "mesh.box",
            Op::MeshCylinder(_) => "mesh.cylinder",
            Op::MeshSphere(_) => "mesh.sphere",
            Op::MeshTorus(_) => "mesh.torus",
            Op::MeshPlane(_) => "mesh.plane",
            Op::MeshCushion(_) => "mesh.cushion",
            Op::MeshLathe(_) => "mesh.lathe",
            Op::MeshTube(_) => "mesh.tube",
            Op::MeshSweep(_) => "mesh.sweep",
            Op::MeshLoft(_) => "mesh.loft",
            Op::NodeMove(_) => "node.move",
            Op::MotionFormula(_) => "motion.formula",
            Op::MeshGear(_) => "mesh.gear",
            Op::GearsTurn(_) => "gears.turn",
            Op::NodeFade(_) => "node.fade",
            Op::ValueAnimate(_) => "value.animate",
            Op::MeshSubdivide(_) => "mesh.subdivide",
            Op::MeshSculpt(_) => "mesh.sculpt",
            Op::MeshExtrude(_) => "mesh.extrude",
            Op::MeshText(_) => "mesh.text",
            Op::MeshPolygons(_) => "mesh.polygons",
            Op::MeshDisplace(_) => "mesh.displace",
            Op::MeshTerrain(_) => "mesh.terrain",
            Op::MeshUnwrap(_) => "mesh.unwrap",
            Op::MeshModify(_) => "mesh.modify",
            Op::MeshBevel(_) => "mesh.bevel",
            Op::MeshBoolean(_) => "mesh.boolean",
            Op::MeshImport(_) => "mesh.import",
            Op::MeshDelete(_) => "mesh.delete",
            Op::RenderSettings(_) => "render.settings",
            Op::SceneImport(_) => "scene.import",
            Op::NodeCopy(_) => "node.copy",
            Op::NodePattern(_) => "node.pattern",
            Op::NodeScatter(_) => "node.scatter",
            Op::PhysicsSimulate(_) => "physics.simulate",
            Op::NodeBreak(_) => "node.break",
            Op::MeshDrape(_) => "mesh.drape",
            Op::MeshHair(_) => "mesh.hair",
            Op::MeshTree(_) => "mesh.tree",
            Op::MeshLiquid(_) => "mesh.liquid",
            Op::VolumeSmoke(_) => "volume.smoke",
            Op::MeshRope(_) => "mesh.rope",
            Op::MeshFormula(_) => "mesh.formula",
            Op::MeshOcean(_) => "mesh.ocean",
            Op::MeshParticles(_) => "mesh.particles",
            Op::VolumeCreate(_) => "volume.create",
            Op::VolumeDelete(_) => "volume.delete",
            Op::MaterialCreate(_) => "material.create",
            Op::MaterialNodes(_) => "material.nodes",
            Op::MaterialUpdate(_) => "material.update",
            Op::TextureCreate(_) => "texture.create",
            Op::NodeCreate(_) => "node.create",
            Op::NodeUpdate(_) => "node.update",
            Op::NodeDelete(_) => "node.delete",
            Op::NodeMakeUnique(_) => "node.make_unique",
            Op::NodeDeform(_) => "node.deform",
            Op::LightDirectional(_) => "light.directional",
            Op::LightSun(_) => "light.sun",
            Op::LightMoon(_) => "light.moon",
            Op::LightPoint(_) => "light.point",
            Op::LightSpot(_) => "light.spot",
            Op::LightArea(_) => "light.area",
            Op::LightDelete(_) => "light.delete",
            Op::CameraLookAt(_) => "camera.look_at",
            Op::CameraDelete(_) => "camera.delete",
            Op::NodeDecal(_) => "node.decal",
            Op::NodeBake(_) => "node.bake",
            Op::NodePaint(_) => "node.paint",
            Op::ModelSvg(_) => "model.svg",
            Op::DrawingCreate(_) => "drawing.create",
            Op::GrassCreate(_) => "grass.create",
            Op::FlockCreate(_) => "flock.create",
            Op::PartCreate(_) => "part.create",
            Op::LightningCreate(_) => "lightning.create",
            Op::GroundTracks(_) => "ground.tracks",
            Op::ModelCreate(_) => "model.create",
            Op::HouseCreate(_) => "house.create",
            Op::CityCreate(_) => "city.create",
            Op::AnimalCreate(_) => "animal.create",
            Op::CreatureCreate(_) => "creature.create",
            Op::CharacterCreate(_) => "character.create",
            Op::CharacterMove(_) => "character.move",
            Op::CharacterSpeak(_) => "character.speak",
            Op::CharacterPlay(_) => "character.play",
            Op::JointsSwing(_) => "joints.swing",
            Op::CharacterHold(_) => "character.hold",
            Op::CharacterRide(_) => "character.ride",
            Op::CameraMove(_) => "camera.move",
            Op::CameraTrack(_) => "camera.track",
            Op::CameraFrame(_) => "camera.frame",
            Op::TrackSet(_) => "track.set",
            Op::TrackDelete(_) => "track.delete",
            Op::MeshShapes(_) => "mesh.shapes",
            Op::ShapeSet(_) => "shape.set",
            Op::SkinCreate(_) => "skin.create",
            Op::SkinDelete(_) => "skin.delete",
            Op::ConstraintRest(_) => "constraint.rest",
            Op::ConstraintAlign(_) => "constraint.align",
            Op::ConstraintOffset(_) => "constraint.offset",
            Op::ConstraintAttach(_) => "constraint.attach",
            Op::ConstraintInside(_) => "constraint.inside",
            Op::ConstraintMirror(_) => "constraint.mirror",
            Op::ConstraintLookAt(_) => "constraint.look_at",
            Op::ConstraintUpright(_) => "constraint.upright",
            Op::ConstraintYaw(_) => "constraint.yaw",
            Op::ConstraintReach(_) => "constraint.reach",
            Op::ConstraintFrame(_) => "constraint.frame",
            Op::ConstraintLine(_) => "constraint.line",
            Op::ConstraintCircle(_) => "constraint.circle",
            Op::ConstraintDelete(_) => "constraint.delete",
            Op::HistoryUndo(_) => "history.undo",
            Op::HistoryRedo(_) => "history.redo",
        }
    }

    pub fn is_history(&self) -> bool {
        matches!(self, Op::HistoryUndo(_) | Op::HistoryRedo(_))
    }
}

/// Axis-aligned box mesh centred on its local origin. Faces are tagged
/// `top`, `bottom`, `left` (-X), `right` (+X), `front` (+Z) and `back` (-Z).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshBox {
    pub id: String,
    /// Full extents in metres along X, Y and Z. Default `[1,1,1]`.
    #[serde(default = "one3")]
    pub size: Vec3,
}

fn one3() -> Vec3 {
    [1.0; 3]
}

/// Coordinate axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    #[default]
    X,
    Y,
    Z,
}

impl Axis {
    /// 0, 1 or 2.
    pub fn index(self) -> usize {
        self as usize
    }
}

/// Cylinder centred at the origin along `axis` (default Y). Faces are tagged `top` (the
/// +axis cap), `bottom` and `side`. The first side vertex is at +X (for the Y axis).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshCylinder {
    pub id: String,
    /// Default 0.5 m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Full height, default 1 m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Sides around the axis, 3..=1024, default 32.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
    /// Bands along the axis, 1..=1024, default 1. Use more for a mesh that bends (skins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rings: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Axis>,
    /// Radius of the `top` cap, default `radius`. 0 makes a cone (pointed top, no `top`
    /// tag); anything else between makes a frustum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_radius: Option<f64>,
}

/// UV sphere centred at the origin, poles on Y. Faces are tagged `surface`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshSphere {
    pub id: String,
    /// Default 0.5 m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Sides around Y, 3..=1024, default 48.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
    /// Bands from pole to pole, 2..=1024, default 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rings: Option<u32>,
}

/// Torus (ring) centred at the origin around `axis` (default Y, lying flat). Faces are
/// tagged `surface`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshTorus {
    pub id: String,
    /// Centre to the middle of the tube, default 0.5 m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Tube radius, default 0.15 m; must be below `radius`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tube: Option<f64>,
    /// Steps around the axis, 3..=1024, default 48.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
    /// Steps around the tube, 3..=1024, default 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Axis>,
}

/// Stuffed cushion, pillow or seat pad lying flat, centred at the origin: thickest in the
/// middle, thin at the seam round it. Faces are tagged `top` and `bottom`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshCushion {
    pub id: String,
    /// Full size, default `[0.45, 0.15, 0.45]` m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec3>,
    /// Outline from above: 0 round or oval, 1 sharp corners, default 0.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub square: Option<f64>,
}

/// Outline spun around `axis` (default Y): vases, cups, bowls, bottles, lamp shades, knobs.
/// `profile` runs from bottom to top; a smooth curve passes through its points. A point
/// given twice in a row is a sharp corner. An end on the axis (radius 0) is closed and
/// round there; other ends get flat caps, or stay open with `wall`. A last point equal to
/// the first makes a ring. Not centred: heights are used as given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshLathe {
    pub id: String,
    /// `[radius, height]` points in metres, 2 to 1000 of them.
    pub profile: Vec<[f64; 2]>,
    /// Hollow it out: the profile is the outside of a wall this thick, open where the
    /// profile ends off the axis (at least one end must). Faces are then tagged `outside`, `inside` and `rim`
    /// (without it `side`, `top` and `bottom`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall: Option<f64>,
    /// Default true. False joins the points with straight lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    /// Steps around the axis, 3..=1024, default 48.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
    /// Curve steps between two points, 1..=64, default 8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Axis>,
}

/// One radius for the whole tube, or one per path point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TubeRadius {
    One(f64),
    PerPoint(Vec<f64>),
}

/// Shape of a tube's two ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TubeEnds {
    Round,
    Flat,
}

/// Round tube along a smooth curve through `path`: cables, pipes, handles, tails, stems,
/// horns. A point given twice in a row is a sharp corner; a last point equal to the first
/// closes the loop. Faces are tagged `side`, `start` and `end`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshTube {
    pub id: String,
    /// 2 to 1000 points in metres.
    pub path: Vec<Vec3>,
    /// Tube radius in metres: a number, or one per path point to taper it. 0 at an end makes a
    /// tip.
    pub radius: TubeRadius,
    /// `round` (default; reaches one radius past the path) or `flat`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<TubeEnds>,
    /// Default true. False joins the points with straight pieces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    /// Steps around the tube, 3..=1024, default 16.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<u32>,
    /// Curve steps between two points, 1..=64, default 8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
}

/// Run an outline along a path: roads, kerbs, lane markings, rails, gutters, mouldings, picture
/// frames, ribbons. Round things: `mesh.tube`. Faces are tagged `side`, `start` and `end`;
/// textures repeat every metre, across and along.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshSweep {
    pub id: String,
    /// Corner points `[right, up]` in metres from the path, looking along it, either way round.
    /// It closes by itself. A road: `[[-3,-0.1],[3,-0.1],[3,0],[-3,0]]`.
    pub outline: Vec<[f64; 2]>,
    /// 2 to 1000 points in metres. A point given twice in a row is a sharp corner; a last point
    /// equal to the first closes the loop.
    pub path: Vec<Vec3>,
    /// Default true. False joins the points with straight pieces, mitred at the corners.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    /// Curve steps between two points, 1..=64, default 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// Default false. True runs a smooth curve through the outline; a point given twice in a
    /// row is a sharp corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth_outline: Option<bool>,
    /// What is up for the outline, default `[0,1,0]`. A path that climbs straight up, like a
    /// picture frame on a wall, needs another: `[0,0,1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Vec3>,
    /// Turns the outline from start to end by so many degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub twist_deg: Option<f64>,
    /// Size of the outline at each path point. Default 1 everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizes: Option<Vec<f64>>,
    /// `[length, gap]` in metres: pieces with gaps between them, as in the middle of a road.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<[f64; 2]>,
}

/// One smooth surface through several cross-sections, in their order: boat hulls, bottles, car
/// bodies, shoes, handles, ducts from square to round. The same outline all along: `mesh.sweep`.
/// Faces are tagged `side`, `start` and `end`; textures repeat every metre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshLoft {
    pub id: String,
    /// 2 to 500 of them.
    pub sections: Vec<LoftSection>,
    /// Default true: curves from section to section that never swing beyond them. False joins
    /// them with straight pieces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    /// Curve steps between two sections, 1..=64, default 12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// Points around, 8..=512, default 48. Outlines that all have as many points as each other
    /// are joined point to point instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<u32>,
    /// Default false. True runs a smooth curve through every `outline`; a point given twice in
    /// a row is a sharp corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth_outline: Option<bool>,
    /// Default false. True joins the last section with the first: a ring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<bool>,
    /// Default false. True takes each `outline` as a line with two ends, for a thin surface: a
    /// sail, an open hull, a slide. `mesh.modify` `shell` gives it a thickness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<bool>,
    /// What all sections face, e.g. `[0,1,0]` for level ones. By default each faces along the
    /// way from section to section. Needed where the way turns back, as from the outside of a
    /// cup down into it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing: Option<Vec3>,
    /// What is up for the outlines. Default `[0,1,0]`; `[0,0,1]` where the first section faces
    /// up or down, so that outlines are `[x, z]` on the way up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Vec3>,
    /// The first end, default `flat`. `round` adds a dome half as deep as the end is wide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<LoftEnd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<LoftEnd>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoftEnd {
    Flat,
    Round,
    Open,
}

/// Width and height alike, or each.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum LoftSize {
    One(f64),
    Two([f64; 2]),
}

/// One cross-section: `size` or `outline`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoftSection {
    /// Where it stands, in metres.
    pub at: Vec3,
    /// Full width and height (on the way up: along X and Z), or one number for both. 0 makes
    /// a tip, at the first or last section only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<LoftSize>,
    /// With `size`: 1 is an ellipse, the default, 0 a rectangle, between them rounded corners.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<f64>,
    /// Points `[right, up]` in metres from `at`, looking along the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<Vec<[f64; 2]>>,
    /// Turns it in its own plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_deg: Option<f64>,
    /// What this one faces, instead of along the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing: Option<Vec3>,
    /// Default false. True lets an edge go round here instead of a curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharp: Option<bool>,
}

/// Round a mesh off (Catmull-Clark subdivision, like Blender's modifier) into a new mesh. A
/// box becomes a pebble, slightly smaller than its source. Keep the edges in `sharp` crisp.
/// Best on simple meshes of quads; boolean results come out lumpy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshSubdivide {
    /// ID of the new mesh.
    pub id: String,
    pub source: String,
    /// Rounds, 1..=6, default 2. Each makes four times as many faces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<u32>,
    /// Edges to keep sharp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharp: Option<EdgeSelector>,
}

/// One radius, or half extents along X, Y and Z.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PartRadius {
    One(f64),
    Axes(Vec3),
}

/// A ball or ellipsoid at `at`, or a limb from `at` to `to`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SculptPart {
    pub at: Vec3,
    /// A number, or `[x, y, z]` half extents for an ellipsoid.
    pub radius: PartRadius,
    /// Other end of a limb.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec3>,
    /// Radius at `to`, default `radius`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_radius: Option<f64>,
    /// Turn of an ellipsoid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_euler_deg: Option<Vec3>,
    /// Width of the soft join with the parts before this one, in metres. Default: the op's
    /// `blend`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f64>,
    /// Remove this part from the parts before it (eye sockets, mouths, dents).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carve: bool,
    /// Linear RGB 0..1 of this part, default the op's `color`. It is multiplied with the
    /// material's `base_color`, so give that material white. With `carve`: colour of the
    /// hollow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Only colour the surface inside this part and leave the shape alone: spots, a white
    /// belly, socks, a nose. Needs `color`; its edge is crisp unless `blend` softens it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paint: bool,
}

/// One smooth closed body from balls, ellipsoids and limbs that melt into each other:
/// animals, people, hands, clay-like and organic shapes. Parts apply in order. A limb that
/// starts where the one before it ends, equally thick, continues it as one bent limb. Faces
/// are tagged `surface`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshSculpt {
    pub id: String,
    /// 1 to 256 parts.
    pub parts: Vec<SculptPart>,
    /// Width of the soft joins in metres; 0 = hard. Default: half of each part's own
    /// smallest radius.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f64>,
    /// Also add every part that is off the plane through the origin across this axis on its other side (`x`: left and
    /// right alike).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<Axis>,
    /// Grid cells along the longest side, 8..=256, default 64. More shows finer parts, and
    /// sharper edges between colours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
    /// Linear RGB 0..1 of parts without a `color`, default white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
}

/// Flat rectangle in the XZ plane facing +Y (a floor, wall or card once rotated). Faces
/// are tagged `top`. One-sided: it is not drawn from below.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshPlane {
    pub id: String,
    /// Extents along X and Z in metres, default `[1,1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f64; 2]>,
    /// Quads per side, 1..=1024, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divisions: Option<u32>,
}

/// Which edges of a mesh to act on, resolved against the mesh's face tags.
///
/// - `"all"`: every edge.
/// - `"top"` (any tag): the edges around the faces with that tag, e.g. the top rim.
/// - `{"between": ["top", "side"]}`: edges shared by a face of each tag.
/// - `{"parallel": "y"}`: edges parallel to an axis (within 0.01°).
/// - `"convex"` or `"concave"`: sharp edges that stick out, or those of inside corners.
/// - an array: the union of its selectors. Inside one, a pair of tags is the edge between
///   them: `[["top", "front"], ["top", "back"]]`.
///
/// A tag that no face has is `UNKNOWN_TAG` (with the mesh's tags as candidates); a
/// selector that matches nothing is `EMPTY_SELECTION`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum EdgeSelector {
    Tag(String),
    Between { between: [String; 2] },
    Parallel { parallel: Axis },
    Any(Vec<EdgeSelector>),
}

/// Bevel (round or chamfer) selected edges of a closed mesh into a new mesh: a box, or what
/// a boolean leaves, hole rims and inside corners included (these are filled). New faces are
/// tagged `bevel`; the source mesh is unchanged. `edges: "all"` with several segments
/// makes a rounded box with spherical corners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshBevel {
    /// ID of the new mesh.
    pub id: String,
    /// Mesh to bevel. It must be closed. On one with holes or hollows, edges where the surface
    /// turns less than 40 degrees stay as they are: they are shaded smooth.
    pub source: String,
    pub edges: EdgeSelector,
    /// Distance from the original edge to where the bevel meets each face, in metres.
    pub width: f64,
    /// 1 = flat chamfer (default); more gives a rounder profile (max 16).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
}

/// Repeats an operand or node: instance `i` is the operand (or node) placed by its own
/// transform, then moved by the pattern's i-th offset or rotation, in the parent frame.
/// Instance 0 of a linear or radial pattern is the original itself. Total instances are
/// limited to 10,000.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Pattern {
    /// `count` copies, each `step` further along.
    Linear { count: u32, step: Vec3 },
    /// `count[0] x count[1] x count[2]` copies on a grid of `spacing`. With `centered`
    /// (default true) the grid is centred on the original position.
    Grid {
        count: [u32; 3],
        spacing: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        centered: Option<bool>,
    },
    /// Copies along a way through points: fence posts, street lamps, sleepers, trees of an
    /// avenue, beads. The path is in the parent's frame. What is copied stands as if it were
    /// built at the origin facing +Z: its own place is kept as a distance from the path
    /// (+X is left of it, looking along). The node itself becomes the first.
    Path {
        /// 2 to 1000 points; a last one equal to the first closes the loop.
        path: Vec<Vec3>,
        /// Default true: a smooth curve. False: straight pieces.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        smooth: Option<bool>,
        /// How many, evenly from end to end. Give this or `spacing`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u32>,
        /// Metres along the path from one to the next.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spacing: Option<f64>,
        /// Default `level`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn: Option<PathTurn>,
    },
    /// Copies wherever formulas put them, turned, sized and, with `to`, moved by them: swarms,
    /// spirals, waves of blocks, fans that open. The node itself becomes the first.
    Formula(FormulaPattern),
    /// `count` copies rotated about `axis` (default Y) through `center` (default origin),
    /// evenly over `total_deg` (default 360; with less than 360 the last copy lands on it).
    #[serde(alias = "circle", alias = "ring")]
    Radial {
        count: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis: Option<Axis>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<Vec3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_deg: Option<f64>,
    },
}

/// Formulas as in `material.nodes`, of `i` (which copy, from 0), `u` (the same from 0 to 1) and
/// `t` (seconds since `from`). `random(i)`, `random(i, 1)`, ... are numbers from 0 to 1 for each.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FormulaPattern {
    /// 1 to 10000.
    pub count: u32,
    /// Metres from where the node stands, as `vec3(x, y, z)`. Default none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Formula>,
    /// Turn about its own origin: `vec3` of degrees about x, y and z, on top of the node's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<Formula>,
    /// Factor to the node's size: a number or a `vec3`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Formula>,
    /// Named steps the others use.
    #[serde(
        default,
        rename = "let",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub lets: std::collections::BTreeMap<String, Formula>,
    /// First frame of the movement, default 0. With `from` or `to` every copy gets tracks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame, default 120 after `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Another number, other noise. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// How something on a path turns with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PathTurn {
    /// Not at all.
    None,
    /// To the side only: it stays upright on a slope.
    Level,
    /// Also up and down.
    Full,
}

/// One input of `mesh.boolean`: a mesh, placed in the result's frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Operand {
    pub mesh: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<Vec3>,
    /// XYZW quaternion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Quat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_euler_deg: Option<Vec3>,
    /// Rotation as `[axis_x, axis_y, axis_z, degrees]`: a turn about an axis (any length,
    /// non-zero), right-handed. Alternative to `rotation` and `rotation_euler_deg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_axis_angle_deg: Option<Quat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Vec3>,
    /// Repeat this operand (e.g. a grid of hole cutters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<Pattern>,
    /// Tag for the result faces that come from this operand (default: keep its tags).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BooleanOp {
    Union,
    Difference,
    Intersection,
}

/// Solid boolean of closed meshes into a new mesh: `union` merges base and tools,
/// `difference` removes every tool from the base, `intersection` keeps what is inside
/// the base and every tool. Result faces keep the tag (and UVs) of the face they came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshBoolean {
    /// ID of the new mesh.
    pub id: String,
    pub operation: BooleanOp,
    /// A mesh ID, or an object placing it.
    #[serde(deserialize_with = "lenient::operand")]
    #[schemars(with = "lenient::OperandArg")]
    pub base: Operand,
    #[serde(deserialize_with = "lenient::operands")]
    #[schemars(with = "Vec<lenient::OperandArg>")]
    pub tools: Vec<Operand>,
}

/// Import one mesh from a file: OBJ, STL, PLY (scans), 3MF, or glTF/GLB, FBX, USD or .blend (all of the
/// file's meshes merged with node transforms applied). Give exactly one of `path` (under the asset root) or `data_base64`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshImport {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<String>,
    /// `obj`, `stl`, `ply`, `3mf`, `step`, `gltf`, `glb`, `fbx`, `usd` or `blend`. Default: from the path's extension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Metres per file unit. Required for STL (it has no units, e.g. 0.001 for mm);
    /// default 1 for the other formats; a 3MF says itself how large it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// The file's up axis: `y` (default; `z` for 3MF) or `z` (converted to Y-up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Axis>,
}

/// Import a glTF/GLB, FBX, USD, Blender (`.blend`, read directly) or OBJ (with its .mtl) scene: meshes, materials, textures, the node
/// hierarchy, skins, shapes and the first animation. STL, PLY and 3MF come in as one node. Units and the up axis are turned to metres and Y
/// up. New IDs are `prefix` + the name in the file (or `mesh3`, `node7`, ...), made unique.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SceneImport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<String>,
    /// `gltf`, `glb`, `fbx`, `usd` (any kind of USD), `blend`, `step` (from CAD programs: parts with their names,
    /// places and colours), `obj`, `stl`, `ply`, `3mf` or `bvh` (a recorded
    /// movement: joints without a mesh). Default: from the path's extension, else `glb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Prefix for every new ID, default empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Existing node to parent the imported roots under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Metres per file unit, only for OBJ (default 1), STL (required), PLY and 3MF: the others say
    /// it themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// `y` or `z`, the up axis of the file; only for the same formats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Axis>,
    /// Bring in the file's cameras and lights too. Default false, so a prop does not
    /// change how the scene is lit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lights_and_cameras: Option<bool>,
    /// Bridge sidecar for this file (as written by `export` with `sidecar: true` or by the
    /// Blender bridge): its node and skin IDs replace the glTF names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar: Option<Sidecar>,
    /// Sidecar file under the asset root, instead of `sidecar`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar_path: Option<String>,
}

/// What a GLB cannot carry for itself, kept next to it when a scene crosses tools:
/// stable engine IDs per glTF index, the original parents, frame rate and range, units,
/// and the data each side dropped. Unknown keys are kept for the other side and ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sidecar {
    /// Format version, 1.
    pub engine3d_sidecar: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<String>,
    /// Frames per second as `[numerator, denominator]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<[u32; 2]>,
    /// Metres per file unit (the GLB is always metres; other values are reported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_range: Option<[i64; 2]>,
    #[serde(default)]
    pub nodes: Vec<SidecarNode>,
    #[serde(default)]
    pub skins: Vec<SidecarSkin>,
    /// Data the writer could not put into the GLB.
    #[serde(default)]
    pub dropped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SidecarNode {
    pub gltf_node: usize,
    pub id: String,
    /// Engine parent ID (`null` for a root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// `node`, `camera`, `light`, or a writer-specific kind such as `armature`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default)]
    pub joint: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SidecarSkin {
    pub gltf_skin: usize,
    pub id: String,
}

/// A flat outline pulled into a solid: signs, logos, brackets, floor plans, walls with
/// windows. The outline and its holes keep their coordinates; the depth is centred on 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshExtrude {
    pub id: String,
    /// Corner points in metres, either way round, at least 3: `[x, y]` with the default
    /// `axis` z, `[x, z]` with y, `[z, y]` with x. It closes by itself.
    pub outline: Vec<[f64; 2]>,
    /// Outlines cut out of it. They must not touch it or each other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holes: Option<Vec<Vec<[f64; 2]>>>,
    /// Thickness along `axis`.
    pub depth: f64,
    /// Default false. True runs a smooth curve through the points; a point given twice in a
    /// row is a sharp corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    /// Curve steps between two points, 1..=64, default 8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// Direction of the depth, default `z`. The end faces are tagged `front` and `back` (z),
    /// `top` and `bottom` (y) or `right` and `left` (x), the walls `side`, those of holes `hole`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Axis>,
    /// Round the edges of both end faces by this many metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bevel: Option<f64>,
    /// Steps of the rounding, 1 (a flat chamfer) to 16, default 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bevel_segments: Option<u32>,
}

/// How lines of text line up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// Solid 3D letters, readable from +Z, centred on the origin. One mesh; tagged like
/// `mesh.extrude`. The built-in font (DejaVu Sans Bold) has Latin, Greek and Cyrillic letters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshText {
    pub id: String,
    /// The text; `\n` starts a new line.
    pub text: String,
    /// Height of a capital letter in metres, default 0.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Thickness of the letters, default a fifth of `size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
    /// Default `center`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    /// Distance between lines, times the normal one. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
    /// A TrueType or OpenType font file under the asset root. The built-in ones (Latin, Greek,
    /// Cyrillic, Arabic, Hebrew, Indian scripts) step in for letters it does not have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Straight pieces per curve, 1..=32, default 6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// Round the edges of both end faces by this many metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bevel: Option<f64>,
    /// Steps of the rounding, 1 (a flat chamfer) to 16, default 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bevel_segments: Option<u32>,
}

/// A mesh from its corner points and faces, for shapes no other op makes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshPolygons {
    pub id: String,
    /// `[x, y, z]` in metres.
    pub vertices: Vec<[f64; 3]>,
    /// Vertex numbers from 0, counter-clockwise seen from outside, 3 or more per face.
    pub faces: Vec<Vec<u32>>,
    /// A tag per face, for edge selectors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// Linear RGB per vertex, times the material's `base_color`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors: Option<Vec<[f64; 3]>>,
}

/// Shape of the noise in `mesh.displace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NoiseKind {
    /// Rolling hills, dents.
    Soft,
    /// Sharp crests: mountains, crumpled rock.
    Ridged,
}

/// Which way `mesh.displace` moves points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DisplaceAlong {
    /// In and out along the surface, half of `height` each way.
    Normal,
    /// Upwards by 0 to `height`.
    Up,
}

/// What a landscape is like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TerrainKind {
    /// Ridges and peaks with valleys that rivers cut, low at all edges; snow on top.
    Mountains,
    /// Round and green.
    Hills,
    /// Low and flat along Z through the middle, mountains on both sides.
    Valley,
    /// Beaches at y = 0, a hilly inside, the sea floor beyond: for `mesh.ocean`.
    Island,
    /// Sand, blown towards +X.
    Dunes,
    /// High plains with gorges whose walls go down in steps.
    Canyon,
}

/// A place made level, for a house or a village.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerrainLevel {
    /// x and z, metres from the middle.
    pub at: [f64; 2],
    pub radius: f64,
    /// Metres above the lowest ground. Default: what the ground there is on average.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
}

/// A road that cuts and fills the ground so that it rises gently.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerrainRoad {
    /// Points `[x, z]` that it goes by; bends are rounded.
    pub path: Vec<[f64; 2]>,
    /// Default 6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// White lines along both edges and dashes in the middle. The mesh of the roads then has its
    /// own colours, for its own material or a white one.
    #[serde(default)]
    pub lines: bool,
}

/// A lake sunk into the ground, with a shore that winds. Its water is part of the mesh `ID_water`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerrainLake {
    /// x and z of its middle, metres from the middle of the land.
    pub at: [f64; 2],
    /// Metres across along x and z, about.
    pub size: [f64; 2],
    /// Default a twentieth of its shorter side, at most 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
    /// Height of the water. Default: that of the low ground round it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
}

/// A river. It cuts into the ground where that rises, for water never runs uphill; begin or end it
/// in a lake to join them. Its water is part of the mesh `ID_water`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerrainRiver {
    /// Points `[x, z]` from its source down; bends are rounded.
    pub path: Vec<[f64; 2]>,
    /// Default 8; at least two cells of the land.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Default an eighth of the width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
}

/// A landscape as water and wind shape it, in metres about its middle, with its lowest ground (or
/// the sea) at y = 0. It is coloured by height and slope and has materials of its own: name none in
/// `node.create`. A note says how high it is where. Trees and rocks come on it with `node.scatter`, a level
/// place for a house with `level`, water with `lakes` and `rivers`, a road with `roads`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshTerrain {
    pub id: String,
    pub kind: TerrainKind,
    /// Metres along x and z, 1 to 100000. Default `[400, 400]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f64; 2]>,
    /// Metres from the lowest ground to the highest. Default a share of the size: mountains and valley 0.28,
    /// island 0.15, canyon 0.14, hills 0.07, dunes 0.045.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// A valley only: mountains close it at its far end, -z. Default false: open at both.
    #[serde(default)]
    pub closed: bool,
    /// Another number, another landscape. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    /// Cells along the longest side, 16 to 768. Default 256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
    /// 0: sharp and fresh; 1 (default): worn by rivers and rain; up to 3: old.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wear: Option<f64>,
    /// Snow lies from this height up. Default: from 0.62 of the height on mountains and round a
    /// valley, none elsewhere; 0 covers all but the steepest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snow: Option<f64>,
    /// False leaves it without colours, for a material of your own. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors: Option<bool>,
    /// Places made level.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub level: Vec<TerrainLevel>,
    /// Their water is a second mesh, `ID_water`, dark where it is deep: show it with a smooth material.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lakes: Vec<TerrainLake>,
    /// Water of the same mesh `ID_water`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rivers: Vec<TerrainRiver>,
    /// Roads, over water on a dam; their surface is a second mesh, `ID_road`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roads: Vec<TerrainRoad>,
}

/// A copy of a mesh with its points moved by noise: terrain from a `mesh.plane` with many
/// `divisions`, rocks from a sphere, rough bark. It moves existing points only, so the source needs enough of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshDisplace {
    pub id: String,
    pub source: String,
    /// Total height of the bumps in metres.
    pub height: f64,
    /// Width of the largest bumps in metres. Default a third of the mesh's longest side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Layers of finer and finer detail, 1..=8, default 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
    /// Default `soft`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<NoiseKind>,
    /// Default `normal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<DisplaceAlong>,
    /// Another number, another shape. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// A copy of a mesh with new places for its textures. With `tile` (the default) they lie flat on
/// it from six sides at one real size, like Blender's cube projection: for bricks, wood, tiles.
/// On walls the picture stands upright (its top is +Y) and reads the right way round from
/// outside; on what faces up, its right is +X and its top -Z. `repeat` of a pattern counts
/// within one `tile`: `tile` 2 with `repeat` 4 makes tiles of 0.5 m.
/// With `islands` the surface is cut open and laid out flat, every part with a place of its own
/// in one picture: to paint labels, faces and packaging. The response notes where each part
/// is; an export with format `svg` draws it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshUnwrap {
    pub id: String,
    pub source: String,
    /// Metres one texture picture covers, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile: Option<f64>,
    /// Lay it out flat instead. The fields below say how, and each of them implies this.
    #[serde(default)]
    pub islands: bool,
    /// Edges to cut at, besides those that `angle_deg` finds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seams: Option<EdgeSelector>,
    /// Cut where the surface turns by more than this. Default 66; 180 keeps as much together as
    /// goes (a box unfolds in one piece).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// Cut again where a place would come out this many times too large or small. Default 1.5;
    /// 1.1 gives more and flatter parts, as sewing patterns need. 1.05 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stretch: Option<f64>,
}

/// Faces of a mesh: a tag such as `"top"`, `"all"`, those that face one way, those where a
/// formula of `p` (the face's middle) and `n` (its normal) is above 0, or a list of these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FaceSelector {
    Tag(String),
    Facing {
        facing: Side,
        /// How far off they may face, default 30.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within_deg: Option<f64>,
    },
    /// Such as `"p.y > 0.5"` or `"n.y > 0.9 ? random(p) - 0.5 : 0"`.
    Where {
        #[serde(rename = "where")]
        formula: String,
    },
    Any(Vec<FaceSelector>),
}

/// Which side of a surface its thickness goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShellPlace {
    Inside,
    Outside,
    Middle,
}

/// A side such as `"+x"`, or any direction `[x, y, z]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum CutWay {
    Side(Side),
    Way(Vec3),
}

/// The side that stays: `"+x"`, a direction `[x, y, z]`, or `"both"`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum CutKeep {
    Both(CutBoth),
    One(CutWay),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CutBoth {
    Both,
}

/// Metres along the way the plane looks, or a point it goes through.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum CutAt {
    Along(f64),
    Point(Vec3),
}

/// What a brush does to the surface it goes over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrushKind {
    /// Lays on a soft strip of clay (takes it off with a `height` below 0).
    Clay,
    /// A sharp fold: a groove by default, a ridge with a `height` above 0.
    Crease,
    /// Blows it up.
    Inflate,
    /// Levels it towards its own mean plane.
    Flatten,
    /// Evens it out.
    Smooth,
    /// Draws it together towards the line.
    Pinch,
    /// Reptile scales, pebbled leather.
    Scales,
    /// Small pits: skin, orange peel, sponge, pumice.
    Pores,
    /// Fine folds; in a stroke they run along it: old skin, bark, cloth.
    Wrinkles,
    /// Broken into plates: dry mud, old paint, lava, stone.
    Cracks,
    /// Hammered metal, chipped flint.
    Dents,
    /// Uneven lumps: rock, tree bark from afar, plaster.
    Lumps,
}

/// One stroke, or several.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum BrushPaths {
    One(Vec<Vec3>),
    Many(Vec<Vec<Vec3>>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BrushStep {
    pub brush: BrushKind,
    /// The stroke goes along a curve through these points; each is laid onto the nearest spot of
    /// the surface, so about right is enough. One point is a dab, a list of lists several
    /// strokes. Left out: all over the mesh (not with `clay`, `crease`, `flatten`, `pinch`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<BrushPaths>,
    /// Half the width of the stroke. Default a tenth of the mesh's size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// How far out it goes, below 0: in. Default a third of `size` (`crease`: half of it, in), of
    /// a pattern a quarter of `grain`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// For `flatten`, `smooth` and `pinch`: 0 to 1, default 0.7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// Size of one scale, pore, plate or fold of a pattern. Default 1/30 of the mesh's size, at
    /// most half of `size` in a stroke.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain: Option<f64>,
    /// Does the same on the other side of the plane through the origin across this axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<Axis>,
    /// Does the same this many times, evenly round the Y axis (or `around_axis`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub around: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub around_axis: Option<Axis>,
    /// Thin at both ends. Default true, false for patterns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taper: Option<bool>,
    /// Only these faces change. Default all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<FaceSelector>,
    /// Longest side of the triangles it makes where it goes. Default a seventh of `size` or a
    /// fifth of `grain`, whichever is less.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine: Option<f64>,
    /// Another number, another pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// One change to a whole mesh. Lengths are in metres, in the mesh's own coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModifyStep {
    /// Keeps the part on the `keep` side (`"+x"`) of the plane at `at` (default 0) and adds its
    /// mirror image. Both are joined into one where they meet.
    Mirror {
        keep: Side,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<f64>,
    },
    /// Bends what runs along `axis` by `deg` towards `toward` (360: a ring), from its lower end
    /// up, or only between `from` and `to`. It is cut finely enough first.
    Bend {
        axis: Axis,
        toward: Side,
        deg: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<f64>,
    },
    /// Turns the far end about `axis` by `deg`, and what lies between by its part of that.
    Twist {
        axis: Axis,
        deg: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<f64>,
    },
    /// Makes the far end `scale` times as wide: 0.5 half, 0 a point, 2 twice.
    Taper {
        axis: Axis,
        scale: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<f64>,
    },
    /// A soft cage around the mesh, like Blender's Lattice: move some of its points and the mesh
    /// goes along, smoothly. It is cut finely enough first.
    #[serde(alias = "cage")]
    Lattice {
        /// Points of the cage along X, Y and Z, 2 to 12 each. `[3,3,3]` has one in the middle.
        grid: [u32; 3],
        /// Applied in order, on top of each other.
        moves: Vec<CageMove>,
    },
    /// Turns a surface into a wall of this thickness: a closed mesh becomes hollow, an open one
    /// a bowl or sheet. New faces are tagged `inside` and `rim`.
    #[serde(alias = "solidify")]
    Shell {
        thickness: f64,
        /// Default `inside`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<ShellPlace>,
    },
    /// Only bars along the edges, this thick: cages, trusses, fences.
    #[serde(alias = "wireframe")]
    Wire { thickness: f64 },
    /// Draws faces in from their border by `inset`, then pulls them out by `depth` (in, if
    /// below 0). They keep their tags; new ones get `wall`. `each`: every face for itself.
    #[serde(alias = "inset")]
    Extrude {
        faces: FaceSelector,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depth: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inset: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        each: Option<bool>,
    },
    /// Leaves faces out.
    Delete { faces: FaceSelector },
    /// Names faces, in place of the tag they had: for `materials` of a node, or later steps.
    Tag { faces: FaceSelector, name: String },
    /// Faces that meet at less than `smooth_deg` are shaded as one round surface, others show
    /// their edge. 0: every facet shows (low-poly look), 180: none does; 40 if never given.
    #[serde(alias = "smooth_shading", alias = "shading")]
    Shade { smooth_deg: f64 },
    /// Cuts with a plane at `at` and leaves out what is not on the `keep` side; the opening is
    /// closed by a lid tagged `cut`. `keep: "both"` only adds edges there, to pull or bend at.
    #[serde(alias = "bisect", alias = "slice")]
    Cut {
        keep: CutKeep,
        /// Where along that axis (default 0), or a point the plane goes through.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<CutAt>,
        /// The way the plane looks, for `keep: "both"`. Default `"+y"`: level.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        across: Option<CutWay>,
        /// Leaves the cut open. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        open: Option<bool>,
    },
    /// A smooth tube, tagged `bridge`, from one place of the mesh to another, grown together
    /// with it: a handle on a jug, a neck between two bodies, a tunnel through a block (ends
    /// that look away from each other), like Blender's Bridge Edge Loops.
    #[serde(alias = "handle", alias = "tunnel")]
    Bridge {
        /// Where it starts and ends: `{"at":[x,y,z],"radius":r}` cuts a round hole where the
        /// surface is nearest, `{"at":[x,y,z]}` takes the opening nearest to it, a choice of
        /// faces (`"top"`, `{"where":..}`) makes way for it.
        between: [BridgeEnd; 2],
        /// Places its middle goes through on the way. Without, it finds a fitting bow.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path: Vec<Vec3>,
        /// How far it goes straight out before it turns; 0 is the shortest way. Fits the ends
        /// if not set (1 for ends that face each other, 2 for a handle on a flat side).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bow: Option<f64>,
        /// Thickness halfway, as part of that at the ends. Default 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        middle: Option<f64>,
        /// Radius in metres of the soft transition at both ends, less than that of the ends:
        /// the tube is thinner than its hole by this. Default 0, a sharp edge.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        soft: Option<f64>,
    },
    /// Closes every opening with a lid tagged `fill`: scans, cups that are to be solid.
    #[serde(alias = "close_holes")]
    Fill,
    /// Pulls at a place as at clay: what lies round `at` moves by `by` (or grows by `scale`),
    /// less and less out to `reach`. The mesh needs points there.
    #[serde(alias = "grab")]
    Pull {
        at: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<Vec3>,
        /// 1.5: half as large again; below 1 pinches. Default 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f64>,
        reach: f64,
    },
    /// Lays what runs along `axis` along a path, from its lower end on: signs on a hill, text
    /// round a badge, tails, arches. What was up (+Y, or +Z with axis y) stays up, unless the
    /// path climbs steeply.
    #[serde(alias = "curve")]
    Follow {
        axis: Axis,
        /// In the mesh's own coordinates; closed if it ends where it begins.
        path: Vec<Vec3>,
        /// A curve through the points (default), or straight pieces.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        smooth: Option<bool>,
        /// Stretched from end to end (default), or as long as it was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stretch: Option<bool>,
    },
    /// `count` copies in one mesh, each `step` further along, or evenly about `axis` through
    /// `center` (default origin) over `total_deg` (default 360).
    #[serde(alias = "array")]
    Repeat {
        count: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<Vec3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis: Option<Axis>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<Vec3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_deg: Option<f64>,
    },
    /// Moves every point by a formula of `p` (where it is) and `n` (its normal), as in
    /// `material.nodes`: a number moves it along its normal, `vec3(x, y, z)` any way.
    Move {
        by: String,
        /// Named steps `by` uses, such as `{"k": "smoothstep(0, 1, p.y)"}`.
        #[serde(
            default,
            rename = "let",
            skip_serializing_if = "std::collections::BTreeMap::is_empty"
        )]
        lets: std::collections::BTreeMap<String, Formula>,
    },
    /// Works the surface like clay, along strokes or all over. The mesh gets finer there by itself.
    Brush(Box<BrushStep>),
    /// Evens out bumps, keeping the size: 1 to 200 rounds, default 10.
    Smooth {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rounds: Option<u32>,
    },
    /// Fewer triangles where they are missed least: `ratio` of what there is (0 to 1), or at
    /// most `triangles`.
    #[serde(alias = "simplify")]
    Decimate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ratio: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        triangles: Option<u32>,
    },
    /// A new skin of even squares, `detail` (8 to 200, default 64) along the longest side; parts
    /// that overlap become one. The mesh must be closed. Tags and textures are lost.
    Remesh {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<u32>,
    },
    /// A new skin of four-sided faces only, all about the same size, that run along the form, like
    /// Blender's Quad Remesh: for sculpts, scans and solids that are to be edited, bent or
    /// animated. About `faces` of them (default 4000, 50 to 100000). Edges sharper than
    /// `crease_deg` (default 40), borders and the borders of tags stay where they are. Tags,
    /// colours, joints and named shapes are kept, textures lost. `symmetric: "x"` makes both
    /// sides of x = 0 alike, from the one with the larger x.
    #[serde(alias = "retopo", alias = "quad_remesh", alias = "quadriflow")]
    Quads {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        faces: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        crease_deg: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetric: Option<Axis>,
    },
    /// Joins points closer than `distance` (default a millionth of the size).
    Weld {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        distance: Option<f64>,
    },
    /// Lays points onto the nearest spot of the mesh `onto`, `offset` in front of it: only
    /// those within `reach`, if given.
    #[serde(alias = "shrinkwrap")]
    Wrap {
        onto: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reach: Option<f64>,
    },
}

/// Where a bridge starts or ends: a spot on the surface or an opening, or faces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum BridgeEnd {
    Spot {
        at: Vec3,
        /// Cuts a round hole of this radius. Without, the nearest opening is taken.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        radius: Option<f64>,
    },
    Faces(FaceSelector),
}

/// Moves points of a cage: all that `at` names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CageMove {
    /// Which point along X, Y and Z, from 0 at the lower end; null for all along that axis:
    /// `[null,2,null]` is the whole top of a `[3,3,3]` cage.
    pub at: [Option<u32>; 3],
    /// By so many metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Vec3>,
    /// Draws them apart (above 1) or together (below), from their middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Vec3>,
}

/// A copy of a mesh with changes made one after the other, like Blender's modifier stack:
/// mirror, bend, twist, taper, lattice, follow, cut, fill, bridge, pull, brush (sculpting), shell, wire, extrude, delete, tag,
/// repeat, move, smooth, decimate, remesh, quads, weld, wrap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshModify {
    /// The new mesh.
    pub id: String,
    /// The mesh to start from. This or `node`.
    #[serde(default, alias = "mesh", skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Starts from the mesh this node wears and has it wear the new one. The joints that bend it
    /// (a creature, a person, an animal) and its named shapes (a face) go on working.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    pub steps: Vec<ModifyStep>,
}

/// Spread copies of a node at random over another node's surface: trees on terrain,
/// sprinkles, pebbles, grass. The node itself becomes the first; copies share its mesh and
/// material and are named `{prefix}_{i}`. The lowest point of the node's mesh sits on the surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeScatter {
    #[serde(alias = "node")]
    pub id: String,
    /// The node to spread over.
    pub on: String,
    /// How many in all, 1..=5000.
    pub count: u32,
    /// Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    /// Smallest and largest size, times the node's scale. Default `[1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<[f64; 2]>,
    /// Default true: turned at random about the up direction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spin: Option<bool>,
    /// Default false: upright. True stands them square to the surface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<bool>,
    /// Only where the surface is at most this steep (0 = level, facing up). Default 60; 180 is all round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_slope_deg: Option<f64>,
    /// Least distance between two of them in metres. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_distance: Option<f64>,
    /// Only where the surface is between these world heights: trees above the beach and below the snow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub between_y: Option<[f64; 2]>,
    /// They stand in groves about this many metres wide, with clearings between them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groves: Option<f64>,
    /// Not on, over or under these nodes and what is below them, seen from above: roads, houses,
    /// a pond. A camera: they do not stand in its way to what it looks at.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<String>,
    /// How many metres they keep from the nodes in `avoid`. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<f64>,
    /// How deep they stand in the surface, metres. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sink: Option<f64>,
    /// Default: the node's ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
}

/// What stands in for a mesh when things collide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CollisionShape {
    /// Follows the mesh: ball, box or hull if it is one, else several hulls together.
    Auto,
    Box,
    Sphere,
    /// As if wrapped tightly: hollows are filled. Fastest for detailed meshes.
    Hull,
}

/// A node that falls, with settings of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BodySettings {
    /// A node ID, or the start of several and `*`: `"brick*"`.
    pub node: String,
    /// Kilograms. Default: from `density` and the volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass: Option<f64>,
    /// Kilograms per cubic metre, default 500 (wood). Water 1000, stone 2500, steel 7800.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<f64>,
    /// 0 is ice, 1 is rubber. Default: that of the op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction: Option<f64>,
    /// 0 stops dead, 1 bounces back up. Default: that of the op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounce: Option<f64>,
    /// Metres per second at the start, in the world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<Vec3>,
    /// Degrees per second about the world axes at the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spin_deg: Option<Vec3>,
    /// Default auto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<CollisionShape>,
    /// Frame it is let go at; until then it stays, or follows its keyframes. Default `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<i64>,
    /// For the pieces of a `node.break` (name the broken node) or bricks (`"brick*"`): those
    /// that touch stay stuck together until something hits them hard enough, and then break
    /// from there. 1 is pottery, 0.3 glass, 5 mortar, 20 concrete. Above 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// With strength: also stuck to the floor and to still things they touch, as a window in
    /// its frame. Default false: it stands or falls as one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchored: Option<bool>,
    /// It squashes, wobbles and springs back (clay keeps its dents). Needs a closed mesh; the
    /// node gets a new mesh `<node>_soft` that changes shape and stays where it is itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft: Option<SoftKind>,
    /// Soft: 1 is usual for what it is made of, 2 twice as firm, 0.5 half. 0.05 to 20.
    /// People, animals, creatures (all that bends with joints falls limp by itself): 0, the
    /// default, is limp as a rag doll, 1 holds the pose it is let go in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmness: Option<f64>,
    /// Soft: this side stays with the node and follows its keyframes while the rest wobbles:
    /// `-y` for a jelly on a tray or a tail on a body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_side: Option<Side>,
    /// Soft: cells along its longest side, 4 to 24, default 10. More show finer bends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
}

/// What a soft thing is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SoftKind {
    /// Wobbles: jelly, pudding, a belly.
    Jelly,
    /// Bounces: a rubber ball, a tyre, a balloon full of water.
    Rubber,
    /// Gives way and comes back slowly: a cushion, foam, a mattress.
    Cushion,
    /// Keeps its dents: clay, dough, snow.
    Clay,
}

/// A node that falls: its ID (or `"brick*"` for all that start so), or settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FallingNode {
    Id(String),
    Settings(BodySettings),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum JointType {
    Fixed,
    /// Turns every way about the point: chains, ropes of beads, ragdolls.
    Ball,
    /// Turns about an axis only: doors, wheels, pendulums.
    Hinge,
    /// Goes along an axis without turning: drawers, lifts, pistons, the hub of a sprung wheel.
    Slide,
    /// Keeps two points no farther apart than `length`: ropes, strings, leashes.
    Rope,
    /// Pulls and pushes two points until they are `length` apart: bungee cords, springs.
    Spring,
}

/// How a joint swings back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointSpring {
    /// Swings per second that `a` would make if `b` stood still; more is stiffer. Default 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hertz: Option<f64>,
    /// 0 swings on and on, 1 comes back without swinging. Default 0.3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damping: Option<f64>,
}

/// What drives a hinge or a slide.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointMotor {
    /// Degrees a second about the axis of a hinge, metres a second along that of a slide.
    /// Below 0 goes the other way.
    pub speed: f64,
    /// It pushes no harder than this: newton metres for a hinge, newtons for a slide. Default:
    /// as hard as it takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force: Option<f64>,
    /// First frame it runs. Default: from the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Frame at which it stops and lets go. Default: never. For a stop that holds, give the
    /// joint limits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

/// Holds a falling node to another node, or to the world, at a point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhysicsJoint {
    pub kind: JointType,
    /// A falling node.
    pub a: String,
    /// Another falling node or an obstacle. Default: the world itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
    /// World position at the start. Of a rope or spring: its end on `a`.
    pub at: Vec3,
    /// The other end of a rope or spring, on `b` or in the world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec3>,
    /// Metres of a rope or of a spring at rest. Default: from `at` to `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    /// World direction a hinge turns about, default `[0, 0, 1]`, or `a` slides along, default
    /// `[0, 1, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Vec3>,
    /// How far a hinge turns, from where it starts: least and most degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_deg: Option<[f64; 2]>,
    /// How far a ball joint bends every way, in degrees, 1 to 170: necks, elbows, stiff chains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swing_deg: Option<f64>,
    /// How far a slide goes, from where it starts: least and most metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<[f64; 2]>,
    /// Brings a hinge or slide back to where it started: doors that close, the suspension of a
    /// wheel. Of the kind `spring`: how it swings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spring: Option<JointSpring>,
    /// Drives a hinge or slide: wheels, fans, lifts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motor: Option<JointMotor>,
    /// Newtons of pull at which it comes apart. Something of 1 kg hangs with 9.8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaks: Option<f64>,
}

/// `false` for none, `true` for one at y = 0, or its height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PhysicsFloor {
    On(bool),
    At(f64),
}

/// What becomes of a simulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PhysicsResult {
    /// Keyframes: play it, render a GIF, export it.
    Animate,
    /// Only the place where each comes to rest: a natural heap for a still picture.
    Settle,
}

/// Let nodes fall, collide and come to rest. The motion is stored as ordinary keyframes, so
/// it renders, exports and edits like any other animation. Every other visible node with a
/// mesh is an obstacle; those with keyframes push what they meet. Children move with the
/// falling node they belong to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhysicsSimulate {
    /// What falls.
    pub nodes: Vec<FallingNode>,
    /// Only these (and their children) are in the way. Default: every other visible node with a mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obstacles: Option<Vec<String>>,
    /// Default animate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<PhysicsResult>,
    /// First frame, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame. Default 120 frames after `from`; settle stops by itself, after 600 at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Metres per second squared, default `[0, -9.81, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gravity: Option<Vec3>,
    /// An endless floor. Default: at y = 0, or under the lowest thing if that is lower.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<PhysicsFloor>,
    /// For all that have none of their own and for obstacles. Default 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction: Option<f64>,
    /// As friction. Default 0.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounce: Option<f64>,
    /// What holds together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joints: Option<Vec<PhysicsJoint>>,
    /// Explosions: each throws what is near away, and breaks what is held by `strength`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bursts: Option<Vec<PhysicsBurst>>,
}

/// A sudden push away from a point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhysicsBurst {
    /// In the world. A little below what should fly up.
    pub at: Vec3,
    /// Default `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    /// Metres per second given to things right beside it, default 10; less farther off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// Metres it reaches, default 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
}

/// Cut a node's mesh (a solid) into pieces that fit together: nodes `<id>_1`, `<id>_2`, ..
/// below it, each with a mesh `<id>_1_mesh`. The node itself stays as their group. Then let
/// them fall with `physics.simulate`: `{"node":"<id>","strength":1}` holds them together
/// until they are hit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeBreak {
    /// The node to break.
    pub id: String,
    /// About how many, 2 to 500, default 30. Hollow things give some more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pieces: Option<u32>,
    /// Another number breaks it another way. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// Where it is hit, in the world: pieces are smaller there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub around: Option<Vec3>,
    /// Long splinters along this axis of the mesh: wood.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain: Option<Axis>,
    /// Material of the faces where it broke. Default: that of the node. They have the tag
    /// `inside`; with a material they are nodes of their own, `in_<id>_1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<String>,
}

/// Side of the world a cloth is held at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Side {
    #[serde(rename = "+x")]
    PlusX,
    #[serde(rename = "-x")]
    MinusX,
    #[serde(rename = "+y")]
    PlusY,
    #[serde(rename = "-y")]
    MinusY,
    #[serde(rename = "+z")]
    PlusZ,
    #[serde(rename = "-z")]
    MinusZ,
}

/// Let a node's mesh fall as cloth, and store the shape it rests in, or its motion, as
/// a new mesh on that node: tablecloths, blankets, curtains, flags. Start from a sheet with
/// enough points (`mesh.plane` with `divisions` 30..60) placed above or beside the things.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshDrape {
    /// The new mesh.
    pub id: String,
    /// The node whose mesh is the cloth.
    pub node: String,
    /// Only these (and their children) are in the way. Default: every other visible node with a mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<Vec<String>>,
    /// World positions: the cloth is held at its points nearest to these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<Vec<Vec3>>,
    /// Hold the whole edge that lies farthest this way: `+y` for a curtain, `-x` for a flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_side: Option<Side>,
    /// Default settle: the shape it comes to rest in. Animate keeps the whole motion, seen from
    /// frame `from` to `to`; naming `to` is enough to ask for it. Things with keyframes then
    /// push the cloth, people too, and a held cloth follows its own node: a flag on a pole, a
    /// cape on `mia_upper_chest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<PhysicsResult>,
    /// First frame of the motion, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame of the motion, default 120 frames after `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Seconds simulated before `from` with everything else standing still, so that a flag
    /// already flies at the first frame. Default 0, at most 10. Animate only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_in: Option<f64>,
    /// The frame at which `pins` and `pin_side` let go. Animate only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<i64>,
    /// How unsteady the wind is, 0 to 1. Default 0.5 for animate, 0 for settle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gusts: Option<f64>,
    /// Settle: longest time to fall, default 5, at most 20. It stops when it rests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// 0 is silk, 0.3 cotton (default), 1 leather.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stiffness: Option<f64>,
    /// Kilograms per square metre, default 0.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// Default 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction: Option<f64>,
    /// It tears where its threads are stretched by more than this share of their length, 0.01 to 2:
    /// paper 0.05, old linen 0.1, good cotton 0.3, which only frays in a storm. Default: it never does. For a banner someone
    /// runs through, a sail in a storm, a sheet with too much on it. Its `divisions` are how
    /// finely it can tear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tear: Option<f64>,
    /// Metres it stays clear of things, default 1/200 of its size, at most the way
    /// between its points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// Metres per second, in the world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<Vec3>,
    /// Metres per second squared, default `[0, -9.81, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gravity: Option<Vec3>,
    /// An endless floor. Default: at y = 0, or under the lowest thing if that is lower.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<PhysicsFloor>,
}

/// Liquid that is there at the start: the inside of a vessel (`in`), a box (`at`, `size`), a
/// ball (`at`, `radius`) or an upright cylinder (`at`, `radius`, `height`). `at` is the middle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LiquidFill {
    /// A node that can hold liquid as it stands: a cup, a bowl, a bath, or the group it is in.
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub vessel: Option<String>,
    /// How high the vessel is filled, 0..1 of its height. Default 0.7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Metres per second at the start. Default none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<Vec3>,
}

/// A stream of liquid: a tap, a jug out of the picture, a fountain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LiquidPour {
    /// Where it comes from, clear of everything.
    pub at: Vec3,
    /// Of the stream, in metres.
    pub radius: f64,
    /// Metres per second, default `[0, -0.5, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<Vec3>,
    /// First frame, default the first of the simulation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Frame at which it stops, default never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

/// A box in the world.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub min: Vec3,
    pub max: Vec3,
}

/// Water, milk, honey: liquid that falls, splashes and fills what holds it. Makes a mesh in
/// world coordinates that is another shape at every frame: show it with a node without a
/// transform and a material (water: transmission 1, ior 1.33, roughness 0). Every other
/// visible mesh is in its way; those with keyframes push and tip it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshLiquid {
    /// The new mesh.
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fill: Vec<LiquidFill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pour: Vec<LiquidPour>,
    /// Animate (default) keeps the motion from frame `from` to `to`; settle only the shape at
    /// rest, for a still picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<PhysicsResult>,
    /// First frame, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame, default 90 frames after `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Settle: longest time to come to rest, default 5, at most 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// In Pa s: water 0.001 (default), oil 0.1, syrup 3, honey 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viscosity: Option<f64>,
    /// Grid cells along the longest side of the space it is worked out in, 16 to 200, default 64.
    /// Twice as many show finer drops and take about ten times as long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
    /// The space it is worked out in; what leaves it is gone. Default: around the vessel, or
    /// around the liquid and the floor below it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Region>,
    /// The sides of `within` hold the liquid in: a tank, a stretch of sea. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub walls: Option<bool>,
    /// Only these nodes (and their children) are in the way. Default: every visible one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solids: Option<Vec<String>>,
    /// Nodes that fall into it, float, bob and sink, as in `physics.simulate`: `["duck",
    /// {"node":"stone","density":2500}]`. They get keyframes. Below 1000 kg/m3 they float
    /// (default 500, half under; ice 917); they need closed meshes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floats: Vec<FallingNode>,
    /// White water where it is fast and torn: spray that flies, foam that drifts, bubbles that
    /// rise. 0 none (default), 1 as usual, up to 4. Makes a second mesh `ID_foam`: show it with
    /// a node of its own and a white rough material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foam: Option<f64>,
    /// Metres per second squared, default `[0, -9.81, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gravity: Option<Vec3>,
    /// An endless floor. Default: at y = 0, or under the lowest thing if that is lower.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<PhysicsFloor>,
}

/// Where smoke or fire comes from: `node` (all over its surface), `at` with `radius` (a ball),
/// or `at` with `size` (a box around `at`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SmokeSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec3>,
    /// Flames: 0 none (default), 1 a good fire, more for higher flames, up to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fire: Option<f64>,
    /// Thickness of the smoke, 0 to 4. Default 1, with `fire` a thin 0.15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoke: Option<f64>,
    /// Blown out at this speed (m/s): a jet, a chimney, an explosion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<Vec3>,
    /// First frame. Default: it has been burning for `lead_in` seconds already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Frame at which it stops, default never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

/// Fire and smoke that rise, swirl and flow around things. Makes a volume: it shows by itself,
/// without a node or a material, in every render from frame `from` on. Flames light the scene
/// and flicker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VolumeSmoke {
    /// The new volume.
    pub id: String,
    pub sources: Vec<SmokeSource>,
    /// First frame, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame, default 90 frames after `from`. The same as `from` for a still picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Seconds it has been going at frame `from`, 0 to 20. Default 2, or 0 if every source has
    /// a `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_in: Option<f64>,
    /// Metres per second. A breeze is 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<Vec3>,
    /// How fast it goes up: 1 (default) as hot gas does, 0 it hangs in the air.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rise: Option<f64>,
    /// Small whirls, 0 (calm) to 1 (wild), default 0.3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swirl: Option<f64>,
    /// Seconds a flame lasts, default 0.5: longer for higher flames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burn: Option<f64>,
    /// Seconds until half of the smoke is gone. Default never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<f64>,
    /// Of the smoke, a colour as in `material.nodes`: default grey `[0.6,0.6,0.6]`, steam
    /// `[1,1,1]`, burning oil `[0.05,0.05,0.05]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Formula>,
    /// Of the flames. Default as a wood fire: from white-yellow to red.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fire_color: Option<Formula>,
    /// How well smoke hides what is behind it: its thickness 1 takes away this share of the
    /// light per metre. Default so that the largest source is hidden in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<f64>,
    /// Of the flames, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<f64>,
    /// Flames light what is around them (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<bool>,
    /// Grid cells along the longest side of the space it is worked out in, 16 to 200, default
    /// 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
    /// The space it is worked out in; it fades out at its sides. Default: room above the
    /// sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Region>,
    /// Only these nodes (and their children) are in the way. Default: every visible one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solids: Option<Vec<String>>,
    /// An endless floor. Default: at y = 0, or under the lowest thing if that is lower.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<PhysicsFloor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// A cloud, fog, mist or a glow that stands still, by a formula. Formulas are as in
/// `material.nodes`, with `p` (metres from the middle of the box) and `u` (-1 to 1 across the
/// box). Fog in a room with sun through a window shows shafts of light.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VolumeCreate {
    /// The new volume.
    pub id: String,
    /// Middle of the box.
    pub at: Vec3,
    /// Of the box, in metres.
    pub size: Vec3,
    /// Share of the light that a metre takes away: fog outdoors 0.05 to 0.3, in a lit room
    /// 0.003 to 0.01 (more and it is milk), a cloud 10 or more over its size in metres.
    pub density: Formula,
    /// Light that a metre sends out, any brightness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fire: Option<Formula>,
    /// Default white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Formula>,
    /// Of `fire`, default as a wood fire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fire_color: Option<Formula>,
    /// What glows lights what is around it (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<bool>,
    /// Grid cells along the longest side, 8 to 200, default 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// Takes a volume away.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VolumeDelete {
    pub id: String,
}

/// Takes lights away, and how they change over time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightDelete {
    /// One or several; `"lamp_*"`: all whose name starts so.
    pub id: Names,
}

/// Takes cameras away, and how they move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraDelete {
    /// One or several; `"shot_*"`: all whose name starts so.
    pub id: Names,
}

/// What a texture pattern draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PatternKind {
    Checker,
    Stripes,
    Dots,
    /// Square tiles with joints.
    Tiles,
    /// Bricks, twice as wide as high, with mortar.
    Bricks,
    /// Wood grain running along V.
    Wood,
    /// Floor boards along V.
    Planks,
    Marble,
    /// Clouds.
    Noise,
    /// Irregular cells with joints: cobbles, cracked earth, giraffe.
    Cells,
}

/// Which map of the material a pattern is drawn for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PatternMap {
    Color,
    Normal,
    Roughness,
}

/// A picture drawn by formula. It tiles without a seam. The same `kind`, `repeat` and
/// `seed` with another `map` fits on top: colours, bumps and gloss of one brick wall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TexturePattern {
    pub kind: PatternKind,
    /// `color` (default; for `base_color_texture`), `normal` (bumps, for `normal_texture`) or
    /// `roughness` (for `roughness_texture`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<PatternMap>,
    /// Linear RGB, 2 to 8 of them. `tiles`, `bricks`, `planks` and `cells` need 3 or more: the last is
    /// the joints'. Default: natural colours for the kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors: Option<Vec<[f64; 3]>>,
    /// How many across the picture, 1..=64, default 4 (wood, marble, noise and cells 1). A picture
    /// is square: `planks` are `repeat` boards wide and two boards long, so 8 make boards four
    /// times as long as wide; the mesh's UVs (`mesh.unwrap` with `tile`) say how many metres it
    /// covers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
    /// Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    /// Pixels per side, 16..=4096, default 1024.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// How deep the bumps of a `normal` map are, 0..=20, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// Roughness on top and in the joints, for a `roughness` map. Default `[0.4, 0.9]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<[f64; 2]>,
}

/// Let a node travel along a path, facing where it goes: cars, trains, boats, birds, planes,
/// balls. Its children come along. Written as keyframes; the response `notes` tell how far and
/// how fast. People and animals walk with `character.move`. A camera behind it: `camera.move`
/// with `follow`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeMove {
    pub id: String,
    /// 2 to 1000 points in the world, for the node's origin. A last point equal to the first
    /// closes the loop.
    pub path: Vec<Vec3>,
    /// Default true: a smooth curve. False: straight pieces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    /// Frame it sets off at, default 0. What it does later than that is replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Frame it arrives at. Give this or `speed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Metres a second. A town car 14, a bicycle 5, a train 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// Sets off and stops gently. Default true, on a closed loop false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gentle: Option<bool>,
    /// Times around a closed loop, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laps: Option<f64>,
    /// Metres further along the path all the time, default 0: the carriages of a train come
    /// after its engine with -6, -12 ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// Which side of the node is its front, default `+z`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward: Option<Side>,
    /// Default `full`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<PathTurn>,
    /// Leans into curves: 0 (default) stays upright, 1 as a motorbike or a plane has to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lean: Option<f64>,
    /// Nodes to drive on, with what is below them: it follows their height and tilts with
    /// them. Heights in `path` are then above the ground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
    /// Nodes below it that roll along: their origin is the hub, the size comes from their mesh.
    /// `car_wheel_*` names all that start so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wheels: Option<Vec<String>>,
    /// Those among the wheels that steer (`car_wheel_f*`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steers: Option<Vec<String>>,
}

/// Copy a node with everything below it: a table with its plates, a car, a person, a lamp with
/// its light. The copy shares meshes and materials, moves the same way over time, and hangs on
/// the same parent. Its parts are named after it: a `cup` with `cup_handle` copied `to`
/// `mug` has `mug_handle`; a part `spoon` becomes `mug_spoon`. A copied person or animal is one of its
/// own (`character.move` and all). For rows, rings and grids: `node.pattern`; for many here and
/// there: `node.scatter`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeCopy {
    #[serde(alias = "node", alias = "from", alias = "source")]
    pub id: String,
    /// The ID of the copy.
    #[serde(alias = "new_id", alias = "as", alias = "name")]
    pub to: String,
    /// How far from the node (or from its mirror image) the copy is.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "offset",
        alias = "move"
    )]
    pub by: Option<Vec3>,
    /// The copy as in a mirror: a left shoe from a right one, the other wing. The mirror stands
    /// across this axis, at `plane`; it mirrors all below as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<Axis>,
    /// Where the mirror stands on its axis, seen from the node's parent. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<f64>,
    /// Where the copy is, seen from its parent. Default: where the node is.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "at",
        alias = "position"
    )]
    pub translation: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Quat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_euler_deg: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_axis_angle_deg: Option<Quat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Vec3>,
    /// Stands the copy on this node, or on the highest of several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
}

/// Copy a node, with all below it, into a pattern. Copies share meshes and materials, move as
/// it does, have the same parent, and are named `{prefix}_{i}` for `i` = 1..count (the node itself is instance 0).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodePattern {
    pub id: String,
    pub pattern: Pattern,
    /// Default: the node's ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Stands every copy, and the node itself, on these nodes, whatever the ground is like: fence
    /// posts over a hill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
}

/// What can do without a thing: see `hide_from` of `node.create`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum HideFrom {
    Camera,
    #[serde(alias = "mirrors")]
    Reflections,
    Shadows,
}

/// One node or several.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Names {
    One(String),
    Many(Vec<String>),
}

impl Names {
    pub fn list(&self) -> &[String] {
        match self {
            Names::One(s) => std::slice::from_ref(s),
            Names::Many(v) => v,
        }
    }

    /// Where the one with this number stands in a request.
    pub fn field(&self, i: usize) -> String {
        match self {
            Names::One(_) => "on".into(),
            Names::Many(_) => format!("on/{i}"),
        }
    }
}

/// One number for both directions, or one for each.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Each {
    Both(f64),
    Two([f64; 2]),
}

/// Metallic-roughness PBR material (glTF 2.0 semantics). Texture paths resolve under the
/// configured asset root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialCreate {
    pub id: String,
    /// Linear RGBA. Default `[0.8,0.8,0.8,1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_color: Option<Color4>,
    /// 0..1, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f64>,
    /// 0..1, default 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f64>,
    /// Linear RGB emission, default black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive: Option<Vec3>,
    /// Glass: share of light that goes through instead of scattering, 0..1, default 0. 1 is
    /// clear glass or water, tinted by `base_color`; use it with a low `roughness` (more is
    /// frosted). Closed meshes bend light like solid glass; open ones act as a thin sheet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission: Option<f64>,
    /// How strongly glass bends light, 1..4, default 1.5: water 1.33, glass 1.5, diamond 2.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ior: Option<f64>,
    /// A layer of clear lacquer on top, 0..1: car paint, varnished wood, glazed pottery, wet
    /// things. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "clearcoat")]
    pub coat: Option<f64>,
    /// How rough that layer is, 0..1, default 0.03.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "clearcoat_roughness"
    )]
    pub coat_roughness: Option<f64>,
    /// Linear colour of the soft light at the edges of cloth: velvet, satin, felt, fuzz.
    /// Default black: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheen: Option<Vec3>,
    /// How widely the sheen spreads, 0..1, default 0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheen_roughness: Option<f64>,
    /// How far light travels under the surface, in metres, 0 to 1, default 0: skin 0.008, wax
    /// and soap 0.02, marble 0.01, milk 0.015, leaves 0.002. Edges of shadows soften, and thin
    /// parts glow with a light behind them. Traced, so it takes longer to render.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsurface: Option<f64>,
    /// How far red, green and blue travel in proportion, 0..1 each. Default: `base_color`, its
    /// strongest channel as 1. Skin: `[1, 0.35, 0.2]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsurface_color: Option<Vec3>,
    /// The colours of soap bubbles, oil on water, beetles and pearls, which change with the
    /// angle: how much of the surface has such a film, 0..1, default 0. A bubble: a sphere with
    /// `transmission: 1, ior: 1, roughness: 0, iridescence: 1`. On dark or metal things it is
    /// strongest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iridescence: Option<f64>,
    /// How thick that film is, in nanometres, 0..1000: which colours it has. One number, or
    /// `[thin, thick]`: thin on top and thick below, with swirls, as gravity makes it on a
    /// bubble. Default `[200, 650]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film_nm: Option<Each>,
    /// How strongly the film bends light, 1..3, default 1.33 (soap water): more is more
    /// colourful. Oil 1.5, heated steel or titanium 2.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film_ior: Option<f64>,
    /// Rainbows in glass: how much more it bends blue than red, 0..5, default 0. Glass 0.3,
    /// diamond 0.36, crystal 0.6; 1 and more is stronger than real. For closed shapes with
    /// `transmission`; needs `quality` "high" or "final", and "final" also shows the rainbows
    /// it throws on things.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispersion: Option<f64>,
    /// Texture IDs (from `texture.create`) per slot. `metallic_roughness` is glTF-packed
    /// (G = roughness, B = metallic); `roughness` is a single-channel map read from R.
    /// Texture values multiply the matching factors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_color_texture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_texture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_texture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic_roughness_texture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occlusion_texture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive_texture: Option<String>,
    /// How often the pictures repeat across what they covered: 4, or `[4, 2]` for across and
    /// down. Bricks, tiles, cloth: more is finer. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_scale: Option<Each>,
    /// Moves the pictures to the right and down on the surface, in widths of a picture. Scroll
    /// with `value.animate`: belts, water, screens, tracks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_offset: Option<[f64; 2]>,
    /// Turns the pictures anticlockwise about the middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_turn_deg: Option<f64>,
    /// How solid it is, 0 (gone) to 1, default 1: ghosts, holograms, tinted film, decals. The
    /// same as the fourth number of `base_color`. Things behind show through unbent; for glass
    /// and water use `transmission`. To fade over time: `node.fade`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// The alpha of the colour's picture blends softly (glTF `BLEND`): smoke cards, soft-edged
    /// decals, lace. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_blend: Option<bool>,
    /// Glass and liquids of closed shape: the colour white light has after
    /// `attenuation_distance` metres inside. Thick parts are deeper in colour than thin ones:
    /// juice, sea water, bottle glass, gems. Leave `base_color` white with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attenuation_color: Option<Vec3>,
    /// Metres of glass that give white light the `attenuation_color`. Default 0.1 if only the
    /// colour is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attenuation_distance: Option<f64>,
    /// If set, fragments with alpha below this are discarded (glTF `MASK`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_cutoff: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub double_sided: Option<bool>,
}

/// An image resource for material texture slots. Give exactly one of `pattern` (drawn by formula), `path` (a PNG, JPEG,
/// TGA, BMP, SVG or GIF under the runtime's asset root) or `data_base64` (the bytes of such a file), or `frames`. The bytes are read once and
/// stored content-hashed, so later edits to the file do not change the scene; a replay
/// whose file changed is caught by the scene hash. Colour space follows the slot:
/// `base_color` and `emissive` are sRGB, the others linear.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextureCreate {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<TexturePattern>,
    /// A drawing `<svg ...>...</svg>` as a picture: labels, posters, signs, screens. What it
    /// leaves empty is see-through with a material's `alpha_blend`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    /// Pixels on the longer side of an SVG's picture, default 1024; the most there are of a
    /// moving picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<u32>,
    /// Pictures that follow one another (files under the asset root), for a screen, a sign, a
    /// flame: at most 600. `["clip/*.jpg"]` takes all such files in the order of their numbers.
    /// An animated GIF or PNG in `path` moves by itself, and so does a video (.mp4, .mov, .webm,
    /// .mkv, .avi), for which the program `ffmpeg` has to be installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<Vec<String>>,
    /// Pictures per second. Default: as the file says, 12 for `frames`. A video keeps its speed:
    /// this many pictures of each of its seconds are taken, by default its own, at most 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    /// Of a video: the second in it at which to start, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// Of a video: how much of it to take. Default: to its end, at most 600 pictures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// The scene's frame at which a moving picture starts, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// It stops at its last picture. Default false: it starts again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub once: Option<bool>,
}

/// Hair, fur or grass: thin strands that grow out of a mesh, as one new mesh in the same place.
/// Show it with a `node.create` that has the source's node as `parent` (no transform) and a
/// material (white `base_color`; the strands bring their colours).
///
/// Formulas (see `material.nodes`) know `p` and `n` of the root in the source mesh, `strand` (a
/// number per strand, 0 to 1) and, for `color`, `along` (0 root, 1 tip).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshHair {
    pub id: String,
    /// The mesh it grows on.
    pub source: String,
    /// How many strands, 1..=100000. Fur on a toy 30000, a head 40000, a lawn of 4 x 4 m 40000.
    pub count: u32,
    /// Metres.
    pub length: Formula,
    /// Share of strands that grow at a place, 0 to 1: `"n.y > 0.2"`, `"noise(p * 4) > 0.5"`.
    /// Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<Formula>,
    /// Added to the way out of the surface: `[0,-2,0]` lies downwards, `"cross(n, p) * 3"` whirls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comb: Option<Formula>,
    /// Default a light brown that gets lighter towards the tip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Formula>,
    /// Half the thickness at the root in metres. Default 1/150 of the length (real hair, 0.00004,
    /// is too thin to see from afar). Fewer, thicker strands look fuller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Real feathers with a shaft and vanes in place of strands: a mask, a hat, a fan, a boa, a
    /// costume, a bird of your own. They keep a distance, so that they overlap like tiles: `count`
    /// is then the most there can be. The material `<id>_mat` is made with them: give it to the
    /// node. `radius` is half their width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feathers: Option<FeatherKind>,
    /// Flat blades, for grass. Default false: round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blades: Option<bool>,
    /// Points along a strand, 2..=32, default 6. Curls need 5 per turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
    /// How much it hangs, 0 to 1, default 0.2. Long hair 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub droop: Option<f64>,
    /// How much shorter some strands are, 0 to 1, default 0.3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vary: Option<f64>,
    /// 0 to 1, default 0.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frizz: Option<f64>,
    /// Radius of curls in metres, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curl: Option<f64>,
    /// Turns from root to tip, default 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<f64>,
    /// How much strands gather in locks or tufts, 0 to 1, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clump: Option<f64>,
    /// How many locks, default a fortieth of the strands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clumps: Option<u32>,
    /// Sways in this wind (m/s) from frame `from` to `to`. A breeze is 2, strong wind 8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FeatherKind {
    /// Small and round, as on a breast: a coat that lies flat. `comb` tells which way.
    #[serde(alias = "small", alias = "body")]
    Round,
    /// Long and stiff, as in wings and tails: fans, headdresses, arrows.
    Long,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TreeKind {
    /// Wide and round. With a `leaf_color` also a maple in autumn or a cherry in blossom.
    Oak,
    /// Slender, white bark with dark marks.
    Birch,
    /// A pointed evergreen with open whorls of limbs.
    Pine,
    /// Dense and dark with hanging boughs, 16 m: mountain woods, a Christmas tree.
    Spruce,
    /// A narrow dark column.
    Cypress,
    /// Twigs hang down to near the ground.
    Willow,
    Palm,
    /// No trunk, many stems. 1.2 m unless `height` says otherwise.
    Bush,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TreePart {
    Wood,
    Leaves,
}

/// A tree or bush, grown from a seed: one mesh that stands on Y = 0 round the origin, bark and
/// leaves in their own colours (use a white material; its `base_color` tints all). For a wood make
/// two or three and spread them with `node.scatter`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshTree {
    pub id: String,
    pub kind: TreeKind,
    /// Metres, about. Default as the kind grows: 8 to 12, a bush 1.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Each seed grows another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    /// Share of the leaves, 0 (bare, winter) to 1. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaves: Option<f64>,
    /// Linear RGB. Default the green of the kind; autumn `[0.6,0.18,0.02]`, blossom `[0.8,0.4,0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf_color: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bark_color: Option<Vec3>,
    /// How many leaves and twigs, 0.05 to 1.5. Default 1. Woods need no less of it: trees far
    /// away are drawn with fewer leaves by themselves. For games and small files: below 0.1 a
    /// pine, spruce or cypress is one ragged shape of some hundred triangles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<f64>,
    /// Only the wood or only the leaves, to give each a material of its own. Same seed: they fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<TreePart>,
    /// Sways in this wind (m/s) from frame `from` to `to`; without `to` it is bent once. A breeze
    /// is 3, a storm 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

/// What flies: each kind sets the numbers below that are not named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParticleKind {
    /// Thrown up, fall and bounce.
    Sparks,
    /// Glowing bits that rise from a fire and whirl.
    Embers,
    Rain,
    Snow,
    /// Hangs in the air.
    Dust,
    /// A burst of tumbling paper.
    Confetti,
}

/// What becomes of a particle that meets something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParticleHit {
    Die,
    Bounce,
    Stick,
    /// Flies on through everything.
    Pass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParticleShape {
    /// Thin, along its way, `trail` seconds long.
    Streak,
    Ball,
    /// A flat square that tumbles.
    Flake,
}

/// Where particles start: a point or ball or box in the world, or the surface of a node.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParticleSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Anywhere in a ball round `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Anywhere in a box round `at`: wide and flat above the scene for rain and snow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec3>,
    /// The surface of this node's mesh, wherever it is at the time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
}

/// How a `mesh.rope` looks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RopeLook {
    /// Ropes, cables, strings, leashes, hoses.
    #[default]
    Rope,
    /// Links of wire, every other one turned.
    Chain,
    /// A coil that is always straight between its ends and as long as they are apart.
    Spring,
}

/// What an end of a rope is tied to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RopeTie {
    /// It goes where this node goes: a lamp, a hand (`mia_hand_r`), a collar.
    pub node: String,
    /// World position at frame `from`. Default: where the node itself is, its own zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
}

/// A world position that stays, or `{"node":"lamp","at":[0,2,0]}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum RopeEnd {
    At(Vec3),
    On(RopeTie),
}

/// A rope, cable, leash, chain or coil spring from `a` to `b`. It hangs by its weight, swings when
/// its ends move, blows in the wind and lies on the floor; it does not meet other things. The
/// result is a mesh in world coordinates: show it with a `node.create` without a transform. It
/// holds nothing: a joint of `physics.simulate` does, and this one, made after it, shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshRope {
    pub id: String,
    /// Default rope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<RopeLook>,
    pub a: RopeEnd,
    /// Without it the rope hangs free from `a`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<RopeEnd>,
    /// Metres. Default: as far as the ends are apart at first, so it is taut. A tenth more hangs
    /// a fifth of that way deep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    /// Half the thickness of the rope or wire. Default 0.01, chains and springs 0.004.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Turns of a spring, 1 to 300.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coils: Option<u32>,
    /// Half as wide as a spring is. Default 6 times `radius`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coil_radius: Option<f64>,
    /// First frame of the motion, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame of the motion. Without `from` and `to` it hangs still.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Metres per second, in the world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<Vec3>,
    /// How unsteady the wind is, 0 to 1. Default 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gusts: Option<f64>,
    /// Kilograms per metre: a light one swings more in the wind. Default: hemp, or steel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// Metres per second squared, default `[0, -9.81, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gravity: Option<Vec3>,
    /// What a long one lies on. Default: at y = 0, or at its lowest end if that is lower.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<PhysicsFloor>,
}

/// A mesh from a formula, still or moving: what Blender builds with Geometry Nodes, metaballs and
/// wave modifiers. Give one of `surface`, `curve`, `solid`, or `source` with `move`. Formulas are
/// those of `material.nodes`; `t` is the time in seconds since `from`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshFormula {
    pub id: String,
    /// A place for every `u` and `v` from 0 to 1: `"vec3(u*4-2, 0.2*sin(u*12+t*3), v*4-2)"`.
    /// Edges that meet are joined, so round things and rings are closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Formula>,
    /// A tube along the places for `u` from 0 to 1: `"vec3(cos(u*30), u*2, sin(u*30))"`. It is
    /// closed where the ends meet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<Formula>,
    /// The tube's radius, a number or a formula of `u` and `t`. Default 0.02.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<Formula>,
    /// Solid wherever this is below 0, of the place `p`: `"length(p)-0.5"` is a ball.
    /// `box(p, half)`, `segment(p, a, b)-r`, `ring(p, R)-r` are other shapes; `min` joins,
    /// `max` keeps what they share, `max(a, -b)` cuts b out, `smin(a, b, 0.1)` joins softly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid: Option<Formula>,
    /// The box a solid is looked for in, default 2 m each way. What goes on past it is cut off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec3>,
    /// The middle of that box, default the origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Cells of a solid along the box's longest side, 8 to 200, default 64. Edges come out
    /// rounded by about a cell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
    /// A mesh to move by `move`; it stays as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// How far every point of `source` goes, of its place `p` and normal `n`: a number goes
    /// along the normal, a `vec3` that way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#move: Option<Formula>,
    /// Surface: faces along u and v, default 64. Curve: pieces along it and sides round it,
    /// default `[200, 12]`. One number is for u only of a curve, for both of a surface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Counts>,
    /// Colour of every point, of `p` and `n` (and `u` and `v`), as it is at first. It is
    /// multiplied with the material's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Formula>,
    /// Named steps the others use.
    #[serde(
        default,
        rename = "let",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub lets: std::collections::BTreeMap<String, Formula>,
    /// First frame of the movement, default 0. Without `from` and `to` it stands still.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame, default 120 after `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Another number, other noise. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// One count, or two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Counts {
    One(u32),
    Two([u32; 2]),
}

/// Open water to the horizon with the waves a wind makes: the sea, or a lake with little wind. The
/// result is a mesh in world coordinates: show it with a `node.create` without a transform and
/// without a material: it wears `ID_mat`, made for it (ripples on dark blue-green). It has no bottom; rocks
/// simply stand in it, and with `shore` it breaks on the land. `mesh.liquid` is for water in vessels
/// and splashes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshOcean {
    pub id: String,
    /// Metres per second, 0.5 to 25, default 7. 2: a calm lake; 5: a breeze, waves of half a metre;
    /// 8: 1.4 m and white caps; 12: 3 m, rough; 18: a storm with 7 m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<f64>,
    /// Where the waves run to: 0 (default) is +Z, 90 is +X.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading_deg: Option<f64>,
    /// Metres from trough to crest of the higher waves, if not what the wind makes; up to 2.5 times that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// How sharp the crests are, 0 to 1. Default 0.8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choppy: Option<f64>,
    /// The level of the calm water, and the place where its net is finest: what the camera looks
    /// at. Default `[0, 0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Metres from `at` to its edge, 5 to 20000. Default 2000: the horizon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<f64>,
    /// Points on every ring of its net, 32 to 512. Default 200: cells of 3 cm at one metre
    /// from `at`, 30 cm at ten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
    /// First frame of the motion, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame of the motion. Without `from` and `to` it stands still, for one picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// The last frame is as the first, for a GIF that goes on and on. Best with 6 seconds or more.
    /// Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<bool>,
    /// White caps, surf and wakes, a second mesh `ID_foam` to show with the material `ID_foam_mat`: 1 is as
    /// much as such a wind makes (nearly no caps below 6 m/s), up to 20. Default 0: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foam: Option<f64>,
    /// Nodes that ride on it: they get keyframes that heave, roll and drift with the waves, on top of
    /// the way they already go (`node.move`). Place them as they lie in calm water. Those that move on
    /// leave a wake.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floats: Vec<String>,
    /// How high the wakes are: 1 (default) is as their speed and weight make them, 0 none, up to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<f64>,
    /// Nodes of the land that comes out of the water (`mesh.terrain` of kind `island`, beaches).
    /// Within 250 m of `at` waves turn towards it, steepen, break, run up the sand and, with
    /// `foam`, turn white. The mesh then has its own colours, the ground showing where it is
    /// shallow, and `ID_mat` is white: so should another material for it be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shore: Vec<String>,
    /// Another number, another sea. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// Sparks, embers, rain, snow, dust, confetti, or copies of a mesh (leaves, coins): many small
/// things that fly with the air, fall, and meet the visible meshes. The result is a mesh in
/// world coordinates that moves from frame `from` to `to`: show it with a `node.create` without
/// a transform. A material that glows (`emissive`) shines in the colours of the particles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshParticles {
    pub id: String,
    /// `sparks`, `embers`, `rain`, `snow`, `dust` or `confetti`. All other fields can change it.
    pub kind: ParticleKind,
    pub source: ParticleSource,
    /// New ones per second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<f64>,
    /// How many start all at once at frame `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burst: Option<u32>,
    /// Seconds each lasts, at most. Some last a little shorter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life: Option<f64>,
    /// Half the thickness in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// How much smaller some are, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vary: Option<f64>,
    /// The speed they start with, m/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<Vec3>,
    /// Speed added in a direction by chance, up to this, m/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<f64>,
    /// Speed away from the surface of the source node, m/s. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outward: Option<f64>,
    /// Share of gravity they feel, -10 to 10: 1 falls, 0 floats, below 0 rises.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// How strongly the air holds them, per second. They fall at 9.81 * weight / drag m/s in the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drag: Option<f64>,
    /// m/s, default none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<Vec3>,
    /// Speed of the whirls in the air, m/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swirl: Option<f64>,
    /// `die`, `bounce`, `stick` or `pass`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit: Option<ParticleHit>,
    /// Droplets thrown up where one ends at a surface (`hit: "die"`), 0 (default) to 12: 3 for
    /// rain on a street.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub splash: Option<u32>,
    /// Nodes in the way. Default: every visible mesh but moving cloth and liquids.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solids: Option<Vec<String>>,
    /// A ground they also meet: its height, or `false` for none. Default y = 0, or the lowest
    /// thing if that is below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<PhysicsFloor>,
    /// `streak`, `ball` or `flake`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<ParticleShape>,
    /// Copies of this mesh instead, `radius` half as large as its longest side. They tumble.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<String>,
    /// Seconds of flight a streak is long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trail: Option<f64>,
    /// A colour or a formula with `particle` (another number for each, 0 to 1) and `along`
    /// (0 at the tail, 1 at the head): `"hsv(particle, 0.8, 1)"`. The material's colours are
    /// multiplied by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Formula>,
    /// Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Default 90 frames after `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// New ones stop at this frame. Default: they never stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<i64>,
    /// Seconds they fly before frame `from`. Default: long enough for rain, snow, dust and
    /// embers to be everywhere already, else 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_in: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// A value, or keys `[[frame, value], ...]` for one that changes in a clip, as when walking from
/// a sunny street into a dark hall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Exposure {
    One(f64),
    Keys(Vec<(f64, f64)>),
}

impl Exposure {
    pub fn keys(&self) -> Vec<(f64, f64)> {
        match self {
            Exposure::One(v) => vec![(0.0, *v)],
            Exposure::Keys(k) => k.clone(),
        }
    }

    /// The value at `frame`: gently from key to key, as an eye gets used to the light.
    pub fn at(&self, frame: f64) -> f64 {
        let keys = self.keys();
        let next = keys.partition_point(|k| k.0 <= frame);
        let (Some(a), b) = (keys.get(next.saturating_sub(1)), keys.get(next)) else {
            return 0.0;
        };
        match b.filter(|_| next > 0) {
            None => a.1,
            Some(b) => {
                let t = (frame - a.0) / (b.0 - a.0);
                a.1 + (b.1 - a.1) * t * t * (3.0 - 2.0 * t)
            }
        }
    }
}

/// A number, a linear RGB colour, or a formula such as
/// `"mix(#b0b4b8, #6b2f14, smoothstep(0.4, 0.6, noise(p * 8)))"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Formula {
    Number(f64),
    Color([f64; 3]),
    Text(String),
}

impl Formula {
    pub fn text(&self) -> String {
        match self {
            Formula::Number(v) => format!("{v:?}"),
            Formula::Color([r, g, b]) => format!("rgb({r:?}, {g:?}, {b:?})"),
            Formula::Text(t) => t.clone(),
        }
    }
}

/// A material worked out by formulas: rust at the edges, dirt in the corners, moss on top,
/// wood that runs through the whole object. What Blender does with a graph of shader nodes.
/// The result is baked into textures, so it also shows in reflections, bounced light and GLB
/// files. Used again on the same `id` it replaces the maps named.
///
/// Formulas know `p` (place on the mesh in metres), `n` (normal; `n.y` is 1 on top), `uv`,
/// numbers, `#rrggbb`, + - * / % ^, < > == && || !, `a ? b : c`, `.x .y .z`, the names in `let`, and
/// abs floor ceil fract sqrt exp log sin cos tan atan2(y,x) min max pow mod step smoothstep(from,to,x)
/// clamp(x,low,high) mix(a,b,share) saturate length distance dot cross normalize vec2 vec3 rgb
/// hsv blackbody(kelvin) ramp(x,colour,colour,...). Patterns, 0 to 1: noise(p,detail)
/// ridged(p,detail) cracks(p) (0 in the crack) random(floor(p)) cells(p) (.x distance to the
/// middle, .y to the border, .z a number per cell). bricks tiles planks wood marble checker
/// stripes dots pebbles (uv,repeat): .x tone, .y share of joint, .z height. With `mesh` also
/// edge(metres): 1 on sharp edges, and cavity(metres): 1 deep in corners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialNodes {
    pub id: String,
    /// The mesh it is for: `p`, `n`, edge and cavity are read from it, nothing repeats or
    /// stretches, and the mesh gets UVs to match. Without it the maps are a picture that repeats
    /// (multiply `uv` by whole numbers) for any mesh with UVs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<String>,
    /// Named steps, in any order: `{"rust": "smoothstep(0.5, 0.6, noise(p * 9) + edge(0.02) * 0.4)"}`.
    #[serde(
        default,
        rename = "let",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub lets: std::collections::BTreeMap<String, Formula>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_color: Option<Formula>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<Formula>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<Formula>,
    /// Glow, any brightness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive: Option<Formula>,
    /// Bumps, in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<Formula>,
    /// Holes where this is below 0.5; with `alpha_blend`, how solid it is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<Formula>,
    /// `alpha` blends softly instead of cutting holes. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_blend: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ior: Option<f64>,
    /// Texels along a side, 64 to 2048, default 1024.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// Without `mesh`: how many metres the picture covers, for `height`. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile: Option<f64>,
    /// Another number, another pattern. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// Change some fields of an existing material. Omitted fields keep their value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialUpdate {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_color: Option<Color4>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ior: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "clearcoat")]
    pub coat: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "clearcoat_roughness"
    )]
    pub coat_roughness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheen: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheen_roughness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsurface: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsurface_color: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iridescence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film_nm: Option<Each>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film_ior: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispersion: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_blend: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attenuation_color: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attenuation_distance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_cutoff: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub double_sided: Option<bool>,
    /// Texture IDs; `null` clears a slot.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub base_color_texture: Option<Nullable<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub normal_texture: Option<Nullable<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub roughness_texture: Option<Nullable<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub metallic_roughness_texture: Option<Nullable<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub occlusion_texture: Option<Nullable<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub emissive_texture: Option<Nullable<String>>,
    /// How often the pictures repeat across what they covered: 4, or `[4, 2]` for across and
    /// down. Bricks, tiles, cloth: more is finer. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_scale: Option<Each>,
    /// Moves the pictures to the right and down on the surface, in widths of a picture. Scroll
    /// with `value.animate`: belts, water, screens, tracks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_offset: Option<[f64; 2]>,
    /// Turns the pictures anticlockwise about the middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_turn_deg: Option<f64>,
}

/// A node in the transform hierarchy, optionally drawing a mesh with a material.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeCreate {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<String>,
    /// Without it and without `materials` a mesh wears the materials that carry its name, if there
    /// are such: `MESH_mat`, and `MESH_TAG_mat` on faces with a tag. Lands and seas have them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Other materials for some faces, by their tag: `{"inside": "gold", "lid": "wood"}`.
    /// `mesh.modify` with a `tag` step names any faces.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub materials: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Local translation, default `[0,0,0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<Vec3>,
    /// Local rotation as XYZW quaternion (normalised on input), default identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Quat>,
    /// Local rotation as XYZ Euler degrees (applied X, then Y, then Z). Alternative to `rotation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_euler_deg: Option<Vec3>,
    /// Rotation as `[axis_x, axis_y, axis_z, degrees]`: a turn about an axis (any length,
    /// non-zero), right-handed. Alternative to `rotation` and `rotation_euler_deg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_axis_angle_deg: Option<Quat>,
    /// Local scale, default `[1,1,1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Who does not see it, though it is there: any of `"camera"` (still lights, mirrors and
    /// shades: a glowing card, a wall behind the camera), `"reflections"` (mirrors, glass and
    /// bounced light do without it) and `"shadows"` (throws none). Also for all below it.
    /// `[]`: seen by all again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_from: Option<Vec<HideFrom>>,
    /// Skin (from `skin.create`) that deforms this node's mesh. The node's mesh must have the
    /// same content as the skin's mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin: Option<String>,
    /// Stands it on these nodes (a terrain, a table), with its lowest point on their surface as
    /// seen from above. The y in `translation` is then how far above it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
    /// Makes it a group of these nodes, and what is below them: `["table", "chair_*"]`. They stay
    /// where they are in the world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Names>,
}

/// Value that may be explicitly cleared with JSON `null`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Nullable<T> {
    Set(T),
    Clear(()),
}

/// Distinguishes an omitted field (`None`, via `default`) from an explicit `null`.
fn nullable<'de, D, T>(de: D) -> Result<Option<Nullable<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(match Option::<T>::deserialize(de)? {
        Some(v) => Nullable::Set(v),
        None => Nullable::Clear(()),
    }))
}

/// Change an existing node. Omitted fields are unchanged; `parent`, `mesh` and
/// `material` accept `null` to clear them.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeUpdate {
    pub id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub mesh: Option<Nullable<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub material: Option<Nullable<String>>,
    /// Materials of faces with these tags; `null` takes one away, or all of them. Tags not
    /// named keep theirs.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub materials: Option<Nullable<std::collections::BTreeMap<String, Option<String>>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub parent: Option<Nullable<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Quat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_euler_deg: Option<Vec3>,
    /// Rotation as `[axis_x, axis_y, axis_z, degrees]`: a turn about an axis (any length,
    /// non-zero), right-handed. Alternative to `rotation` and `rotation_euler_deg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_axis_angle_deg: Option<Quat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_from: Option<Vec<HideFrom>>,
    /// Set or clear (`null`) the node's skin.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nullable"
    )]
    pub skin: Option<Nullable<String>>,
    /// Stands it on these nodes, such as a terrain or a table, with its lowest point on their
    /// surface. The y in `translation`, if given, is how far above it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
}

/// Delete a mesh that no node uses, such as the operands of a boolean or a version since
/// replaced. A mesh in use fails with `IN_USE`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshDelete {
    pub id: String,
}

/// Delete a node. A node with children needs `recursive: true`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeDelete {
    pub id: String,
    #[serde(default)]
    pub recursive: bool,
}

/// Give a node its own copy of its shared mesh (and material, if `material` is given),
/// so later edits to the copy do not affect other nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeMakeUnique {
    pub id: String,
    /// ID for the copied mesh.
    pub mesh: String,
    /// Optional ID for a copied material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
}

/// Reshapes an object made of several parts as one: everything below the node bends, twists or
/// leans together, a bottle with its cap and label, a whole model. Coordinates are those of
/// the node. Each part gets a mesh of its own, `{part}_deformed`, so copies keep their shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeDeform {
    pub node: String,
    /// As in `mesh.modify`, of these kinds: `bend`, `twist`, `taper`, `lattice`, `pull`, `move`,
    /// `follow`. Ends and cages are measured on all parts together.
    pub steps: Vec<ModifyStep>,
}

/// A solid part in one command, as a machinist would say it: what to put there, what to take
/// away, which edges to round, in this order. Mugs, brackets, lids, boxes for electronics, knobs,
/// bolts. Makes the node `id`, its mesh `{id}_mesh` and, with a colour, the material `{id}_mat`.
/// `{"id":"mug","color":[0.02,0.12,0.35],"steps":[{"add":"cylinder","radius":0.04,"to":[0,0.09,0]},
/// {"add":"tube","radius":0.005,"path":[[0.038,0.073,0],[0.063,0.045,0],[0.038,0.017,0]]},
/// {"cut":"cylinder","radius":0.036,"from":[0,0.005,0],"to":[0,0.1,0]}]}`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PartCreate {
    pub id: String,
    /// One after the other, 1 to 500. Places are in metres, in the part's own frame. The first
    /// adds something.
    pub steps: Vec<PartStep>,
    /// Where the part's origin goes, default `[0, 0, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_euler_deg: Option<Vec3>,
    /// A material that is there already. Or say `color`, `roughness`, `metallic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Linear RGB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Default 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f64>,
    /// 1 for bare metal. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f64>,
    /// Clear varnish or glaze on top, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coat: Option<f64>,
    /// Takes the place of the part with this ID: say all steps anew. Place, material, movement
    /// and what hangs on it stay unless given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace: Option<bool>,
}

/// One step of a part: exactly one of `add`, `cut`, `keep`, `round` or `chamfer` says what. With
/// `add`, `cut` or `keep`, a `round` or `chamfer` is for the edges of that shape alone.
///
/// Shapes: `box` (`from` and `to` are opposite corners; or `size`, in the middle of `at`);
/// `cylinder` (`from` and `to` are the middles of its ends; or `height` and `axis`, in the middle
/// of `at`; `radius`, `top_radius` at `to`); `hex` (the same with `width` across the flats, or
/// `screw` for a bolt's head, and `head: "nut"` for a nut); `sphere` (`radius`, `at`); `torus`
/// (`radius`, `tube`, `axis`, `at`); `tube` (`path`, `radius`); `extrude` (`outline`, `height` along
/// `axis`, in the middle of `at`); `lathe` (`profile` of `[radius, height]`, `axis`, `at`); `text`
/// (`text`, `width` of the letters' height, `height` of the relief, facing +Z); `drawing` (`file`, a
/// DXF of a CAD program: what its lines enclose, holes left open, `height` along `axis`, in the
/// middle of `at`; its zero stays on `at`; readable from the `axis`' side); `hole` (only to
/// cut: `from` where the screw goes in, `to` its end; `screw` and `head`, or `radius`); `thread` (a
/// real one, from `from` to `to`: `screw`, or `radius` and `pitch`; cut, it makes a threaded hole).
/// Or the ID of any closed mesh, such as a gear of `mesh.gear`, at `at`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PartStep {
    /// Puts this shape there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add: Option<String>,
    /// Takes this shape away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<String>,
    /// Leaves only what is inside this shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<String>,
    /// Rounds edges by this radius.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<f64>,
    /// Breaks edges flat by this width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamfer: Option<f64>,
    /// Which edges, as in `mesh.bevel`. Default all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<EdgeSelector>,
    /// Default the origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec3>,
    /// Its middle (of a mesh, `lathe` or `text` its origin), in place of `from` and `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Turned about `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_euler_deg: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tube: Option<f64>,
    /// Default y; z for `extrude` and `drawing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Axis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<Vec3>>,
    /// As in `mesh.extrude`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<Vec<[f64; 2]>>,
    /// As in `mesh.lathe`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Vec<[f64; 2]>>,
    /// A smooth curve through the points of `outline`, `profile` or `path`. Default only for
    /// `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Asset path of a `.dxf` for `drawing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Only these layers of the `drawing`: an outline first, then its pockets with less `height`.
    /// Default all with full lines that are switched on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<String>>,
    /// Of the `drawing`: `mm`, `cm`, `m`, `in` or `ft`. Default as its file says, else `mm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// A metric screw, `M2` to `M24`: the right hole, thread or nut for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screw: Option<String>,
    /// What a `hole` is like at `from`. Default `plain`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<PartHead>,
    /// From one ridge of a `thread` to the next. Default as usual for the screw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f64>,
    /// Room all round between a cut `thread` or `hex` and what goes in, default 0.0001. Printed
    /// ones want 0.0002. An added `thread` gets that much thinner; default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play: Option<f64>,
    /// Corners round a circle, 3 to 1024. Default 48.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
    /// The same again in a row, grid or ring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<Pattern>,
    /// Name of its faces, for `edges`, colours of their own or `mesh.modify`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

/// How a screw hole begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PartHead {
    /// The screw slips through.
    Plain,
    /// Sunk wide and flat for a cylinder head.
    Counterbore,
    /// A cone for a countersunk head.
    Countersink,
    /// Narrow: to cut a thread in, or for a screw that cuts its own.
    Tap,
    /// For a brass insert pressed in hot, M2 to M6.
    Insert,
    /// Of a `hex`: as thick as a nut.
    Nut,
}

/// A bolt of lightning, or a spark: a jagged channel with forks that glows, and the light it
/// throws on everything around. With `strikes` it is there only when it strikes, flashing
/// several times within 11 frames as real ones do. Makes the node `id` with the mesh `id_mesh`
/// (tags `main` and `fork`), the material `id_mat` and the lights `id_light_1` to `_3`. Pictures
/// gain by `glow: true`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightningCreate {
    pub id: String,
    /// Where it starts, such as in a cloud.
    pub from: Vec3,
    /// Where it strikes.
    pub to: Vec3,
    /// Frames at which it strikes, more than 11 apart. Left out, it stands still, lit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikes: Option<Vec<i64>>,
    /// Side channels, 0 to 60, default 9.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forks: Option<u32>,
    /// How crooked it is, 0 to 1, default 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jag: Option<f64>,
    /// Of the main channel in metres, default 0.0016 of its length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Linear RGB, default a cold blue white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec3>,
    /// Times as bright as usual the channel itself looks, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow: Option<f64>,
    /// Light it throws around at its brightest, default 150 times its length squared: 54000
    /// for 19 m. 0 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lumens: Option<f64>,
    /// Another number, another bolt. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// Directional (sun) light. Shines along `direction`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightDirectional {
    pub id: String,
    /// World-space direction the light travels, default `[-1,-2,-1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Vec3>,
    /// Illuminance in lux, default 10000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lux: Option<f64>,
    /// Linear RGB tint, default white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec3>,
    /// Colour by temperature in kelvin instead of, or multiplied with, `color`: candle 1900,
    /// bulb 2700, halogen 3200, neutral 4500, daylight 6500 (white), shade 9000. 1000 to 40000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kelvin: Option<f64>,
    /// Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<bool>,
    /// Lights these nodes, and all below them, and nothing else: `"car"`, `["hero", "chair_*"]`.
    /// A rim light for one person, a lamp for the eyes only. Name nodes that are there already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Names>,
    /// Lights everything but these nodes and all below them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Names>,
}

/// The sun at a height above the horizon, with the strength and colour it has there on a clear
/// day: white and 100000 lux at noon, orange and weak when low. Makes a directional light;
/// render it with `preset: "sky"` for the sky that goes with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightSun {
    pub id: String,
    /// Height above the horizon in degrees, up to 90, default 40. Sunset is about 3, golden
    /// hour 6 to 12, dusk -4; -18 is night.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elevation_deg: Option<f64>,
    /// Where it stands: 0 is +Z (behind a camera that looks along -Z), 90 is +X, 180 is -Z.
    /// Default 45.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub azimuth_deg: Option<f64>,
    /// Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Names>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Names>,
}

/// The moon: a pale directional light, and with `preset: "sky"` its disc, a deep blue sky around
/// it and stars. Without a `light.sun`, or with one below the horizon, it is night.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightMoon {
    pub id: String,
    /// Height above the horizon in degrees, -18 to 90, default 35. Low it is dim and orange.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elevation_deg: Option<f64>,
    /// Where it stands, as for `light.sun`: 0 is +Z, 90 is +X, 180 is -Z, in front of a camera
    /// that looks along -Z. Default 45.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub azimuth_deg: Option<f64>,
    /// How much of its disc is lit: 1 (default) full, 0.5 half, 0.1 a crescent; negative with the
    /// lit side to the left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lit: Option<f64>,
    /// Its width beside the real one (half a degree), default 2, up to 40.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Light high in the sky. The real full moon gives 0.25 lux, films use more: default 1, less
    /// for a part of the disc. A lamp nearby outshines it; 5 to 20 keeps both visible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lux: Option<f64>,
    /// Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Names>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Names>,
}

/// Point light (a bulb): shines in every direction from `position`, falling off with the
/// square of the distance. Creates or replaces the light.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightPoint {
    pub id: String,
    /// World-space position in metres.
    pub position: Vec3,
    /// Luminous power in lumens, default 800 (a 60 W incandescent bulb). A 100 W bulb is
    /// about 1600; a bright studio lamp 10000 or more.
    /// With an `.ies` file as `profile`: what it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lumens: Option<f64>,
    /// Linear RGB tint, default white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec3>,
    /// Colour by temperature in kelvin instead of, or multiplied with, `color`: candle 1900,
    /// bulb 2700, halogen 3200, neutral 4500, daylight 6500 (white), shade 9000. 1000 to 40000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kelvin: Option<f64>,
    /// A node it goes along with: `position`, `direction` and `target` are then in that node's own
    /// space, as of a child. A headlight of a car, a torch in a hand (`"tom_hand_r"`), a lamp on
    /// a cable. Goes when the node goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Which way how much of its light goes, as with a real lamp instead of a bare bulb:
    /// `downlight`, `narrow` (a beam), `flat` (a panel), `wide` (street, office), `up_down` (on a
    /// wall), `shade` (a table lamp), `torch` (ring and spill), `headlight` (low beam), or the
    /// file of a maker, `"lamp.ies"`. Straight down unless `direction` or `target` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Where a lamp with a `profile` points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Vec3>,
    /// Point that a lamp with a `profile` points at, instead of `direction`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Vec3>,
    /// Turns the `profile` about the way it points, in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_deg: Option<f64>,
    /// Distance in metres beyond which the light has no effect (it fades to zero smoothly
    /// before it). Default: unlimited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<f64>,
    /// Size of the glowing bulb: its radius in metres, default 0.03. A bigger bulb casts
    /// softer shadows (sharp where objects touch, wider further away). Used by
    /// `quality: "high"`; 0 keeps shadow edges hard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Default true. Every point light can cast shadows, each at a small cost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Names>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Names>,
}

/// Spot light: a point light masked to a cone. Aim it with `direction` or `target` (not
/// both; default straight down). Creates or replaces the light.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightSpot {
    pub id: String,
    /// World-space position in metres.
    pub position: Vec3,
    /// Direction the cone points, default `[0,-1,0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Vec3>,
    /// Point to aim at, instead of `direction`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Vec3>,
    /// Luminous power in lumens as for a bare bulb, default 800; the cone masks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lumens: Option<f64>,
    /// Full cone angle in degrees (0 < angle < 180), default 45.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// Softness of the cone's edge, 0 (hard) to 1, default 0.15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f64>,
    /// Linear RGB tint, default white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec3>,
    /// Colour by temperature in kelvin instead of, or multiplied with, `color`: candle 1900,
    /// bulb 2700, halogen 3200, neutral 4500, daylight 6500 (white), shade 9000. 1000 to 40000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kelvin: Option<f64>,
    /// A node it goes along with: `position`, `direction` and `target` are then in that node's own
    /// space, as of a child. A headlight of a car, a torch in a hand (`"tom_hand_r"`), a lamp on
    /// a cable. Goes when the node goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Distance in metres beyond which the light has no effect. Default: unlimited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<f64>,
    /// Size of the glowing bulb: its radius in metres, default 0.03. A bigger bulb casts
    /// softer shadows (sharp where objects touch, wider further away). Used by
    /// `quality: "high"`; 0 keeps shadow edges hard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Default true. Every spot light can cast shadows, each at a small cost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Names>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Names>,
}

/// Area light: a glowing rectangle, such as a window, a softbox or a ceiling panel. It shines
/// from its front only, softly, and shows in reflections as a bright rectangle, but is not
/// itself seen by the camera: for a window that looks bright, put an emissive panel behind
/// it. Aim it with `direction` or `target` (not both; default
/// straight down). Creates or replaces the light.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightArea {
    pub id: String,
    /// World-space centre of the rectangle in metres.
    pub position: Vec3,
    /// Direction its front faces, default `[0,-1,0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Vec3>,
    /// Point to face, instead of `direction`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Vec3>,
    /// Width and height in metres, default `[1,1]`. The width is level; for a light facing
    /// straight up or down it runs along X and the height along Z. Bigger is softer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f64; 2]>,
    /// Turn about the facing direction in degrees, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll_deg: Option<f64>,
    /// Luminous power in lumens, all of it sent forwards; default 800. The size does not
    /// change it: a bigger light is softer, not brighter. Exposure follows the strongest
    /// light, so this sets the balance between lights; `exposure_ev100` sets the brightness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lumens: Option<f64>,
    /// Linear RGB tint, default white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Vec3>,
    /// Colour by temperature in kelvin instead of, or multiplied with, `color`: candle 1900,
    /// bulb 2700, halogen 3200, neutral 4500, daylight 6500 (white), shade 9000. 1000 to 40000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kelvin: Option<f64>,
    /// A node it goes along with: `position`, `direction` and `target` are then in that node's own
    /// space, as of a child. A headlight of a car, a torch in a hand (`"tom_hand_r"`), a lamp on
    /// a cable. Goes when the node goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<bool>,
    /// Whether shiny things show its bright shape. Default true; false for a light that only
    /// brightens, without a white patch in a table top, a screen or glasses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflections: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Names>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Names>,
}

/// Persistent constraint: keep `node` resting on top of `target`. The node's bounding box
/// bottom sits `gap` above the target's top, and its centre follows the target's centre at
/// `offset`, so moving, scaling or animating the target carries the node along. Creates or
/// replaces the constraint (the whole definition: omitted fields reset to defaults).
/// While it holds, the node's translation is driven: edits to it change a stored base
/// value and return a `CONSTRAINT_MASKED` warning. Remove it with `constraint.delete`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintRest {
    pub id: String,
    /// The node that rests (the follower).
    pub node: String,
    /// The node it rests on (the driver).
    pub target: String,
    /// `[x, z]` offset in metres of the node's centre from the target's centre, default
    /// `[0, 0]`. The centre must stay over the target's top. Not allowed with `slide`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// Clearance in metres between the target's top and the node's bottom, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// If true, only the height is driven: the node keeps its own X and Z, so
    /// `node.update` slides it across the top. Default false (it follows in X and Z too).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<bool>,
    /// Which box to use for both nodes: `self` (the node's own mesh), `subtree` (the node
    /// and its descendants, e.g. an imported model whose root has no mesh) or `auto`
    /// (default: own mesh if it has one, else subtree).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundsMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoundsMode {
    #[default]
    Auto,
    #[serde(rename = "self")]
    Own,
    Subtree,
}

/// A face of a bounding box along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Face {
    Min,
    #[default]
    Center,
    Max,
}

/// Persistent constraint: line up one face (or the centre) of `node`'s box with a face of
/// `target`'s box along one world axis. Drives only that axis, so different axes can be
/// aligned by different constraints, e.g. `{"axis":"y","face":"min","to":"max"}` puts the
/// node's bottom on the target's top without touching X and Z. Creates or replaces it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintAlign {
    pub id: String,
    pub node: String,
    pub target: String,
    pub axis: Axis,
    /// The node's face: `min`, `center` (default) or `max`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<Face>,
    /// The target's face it lines up with; default: the same as `face`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Face>,
    /// Metres along the positive world axis, default 0 (also on a `min` face).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// Box of each node, as for `constraint.rest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundsMode>,
}

/// Persistent constraint: `nodes` stand in a row along one world `axis`, in the order given,
/// face to face with `gap` metres between neighbours, the row centred on `target`'s origin.
/// Drives that axis of every member; the other axes stay free (carry them with a parent or
/// another rule). Members are measured with their own (unturned) boxes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintLine {
    pub id: String,
    /// Two or more distinct nodes, first at the low end of the row. None may be an
    /// ancestor of another.
    pub nodes: Vec<String>,
    pub target: String,
    /// Default `x`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Axis>,
    /// Clear space between neighbouring boxes in metres, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// Box of each member, as for `constraint.rest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundsMode>,
}

/// Persistent constraint: the origins of `nodes` sit evenly around `target`'s origin on a
/// horizontal circle of `radius`, the first at `start_deg` (0 is +X; positive turns toward
/// -Z, so 90 is -Z). Drives X and Z; heights and rotations stay the members' own (add
/// `constraint.yaw` to face them inward).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintCircle {
    pub id: String,
    /// Two or more distinct nodes, in order around the circle.
    pub nodes: Vec<String>,
    pub target: String,
    /// Metres, positive.
    pub radius: f64,
    /// Angle of the first member in degrees, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_deg: Option<f64>,
}

/// Persistent constraint: `node`'s origin stays at `target`'s origin plus a fixed world
/// offset (it does not turn with the target; see `constraint.attach` for that).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintOffset {
    pub id: String,
    pub node: String,
    pub target: String,
    /// World offset in metres.
    pub offset: Vec3,
}

/// Persistent constraint: `node`'s origin stays at a point fixed to `target`, given in the
/// target's local space, so it follows the target's moves, turns and scaling (the node's
/// own rotation is unchanged; parent it for full inheritance).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintAttach {
    pub id: String,
    pub node: String,
    pub target: String,
    /// Point in the target's local space, default `[0,0,0]` (its origin).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<Vec3>,
}

/// Persistent constraint: keep `node`'s box inside `target`'s box, `margin` metres from
/// every side. The node stays where it is placed while it fits and is pushed back in when
/// it would leave (so it slides along a wall as the container moves).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintInside {
    pub id: String,
    pub node: String,
    pub target: String,
    /// Clearance in metres from each side, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundsMode>,
}

/// Persistent constraint: `node`'s origin is `target`'s origin mirrored across the world
/// plane `axis = plane` (rotation and scale are not mirrored).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintMirror {
    pub id: String,
    pub node: String,
    pub target: String,
    /// Default `x`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Axis>,
    /// Position of the mirror plane on that axis, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<f64>,
}

/// Aim at `target`'s origin. Give one follower: `node` (forward, local -Z, at the target
/// and top, +Y, leaning toward `up`; drives the whole rotation), `camera` (keeps its eye,
/// drives where it looks) or `light` (the direction of a spot or area light; point and directional
/// lights have no direction to aim).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintLookAt {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<String>,
    pub target: String,
    /// World up direction for the roll, default `[0, 1, 0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Vec3>,
}

/// Tilt `node` so its top (+Y) points along `normal`, given in `target`'s local space
/// (so it follows the target's turns and scale). Drives tilt; heading is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintUpright {
    pub id: String,
    pub node: String,
    pub target: String,
    /// Default `[0, 1, 0]`: the target's own up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<Vec3>,
}

/// Turn `node` about the vertical so its forward (local -Z) faces `target`'s origin.
/// Drives heading only: about world +Y, or about the `constraint.upright` normal when the
/// node also has one. Tilt is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintYaw {
    pub id: String,
    pub node: String,
    pub target: String,
}

/// Inverse kinematics: turn the joints above `node` (a hand, a foot, a tail tip) so that
/// its origin meets `target`'s origin. Bone lengths never change; a target too far away is
/// pointed at with the chain straight, and reported (`CONSTRAINT_OUT_OF_REACH`). Drives
/// the rotation of the chain's joints. The target must not hang from the chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintReach {
    pub id: String,
    /// The end of the chain.
    pub node: String,
    pub target: String,
    /// Bones that bend: this many joints above `node` are turned. Default 2 (an arm or a
    /// leg: shoulder and elbow, hip and knee), at most 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bones: Option<u32>,
    /// Which way the middle of the chain points as the chain was built (knees forward, elbows
    /// back), in the space of the top joint's parent; it swings along as the limb does.
    /// Default: the way the joints are already bent, so a chain built straight needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bend: Option<Vec3>,
    /// Also turn `node` as `target` is turned (a foot flat on the floor, a hand on a
    /// handle). Default false: it keeps its own rotation and follows the last bone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<bool>,
}

/// Keep `target` (and, by `bounds`, its children) in view of `camera` from a fixed
/// direction, as `camera.frame` does once, at every frame. Uses the camera's own field of
/// view and near and far clips; drives its eye and aim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintFrame {
    pub id: String,
    pub camera: String,
    pub target: String,
    /// From the subject toward the camera. Default `[0,0.5,1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Vec3>,
    /// Default `[0,1,0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Vec3>,
    /// Padding fraction 0..=4, default 0.15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
    /// Width / height the fit holds for, default 1. Renders narrower than this warn
    /// `CONSTRAINT_ASPECT` (the sides are cut); wider ones have room to spare.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
    /// Default `auto`: the target's own mesh, else its subtree. Hidden meshes never count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundsMode>,
}

/// Remove a constraint. The node returns to its own (base) translation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintDelete {
    pub id: String,
}

/// Perspective camera placed at `eye` looking at `target`. Creates or replaces the camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraLookAt {
    pub id: String,
    pub eye: Vec3,
    pub target: Vec3,
    /// Default `[0,1,0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Vec3>,
    /// Default 40.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_fov_deg: Option<f64>,
    /// No perspective (orthographic): the picture shows this many metres from bottom to top,
    /// near and far things alike. Instead of `vertical_fov_deg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ortho_height: Option<f64>,
    /// Nothing nearer is seen. Default 0.05 m. Without perspective all is seen by default,
    /// wherever on its line of sight the camera stands; set it to cut things open, such as a
    /// house from above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<f64>,
    /// Default 1000 m, and in pictures as far as there is something to see.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub far: Option<f64>,
    /// The lines of buildings stay upright: the camera stays level, and `target` comes to the middle
    /// of the picture by a shift of the lens, as architects photograph. For towers, rooms and streets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upright: Option<bool>,
    /// Shift of the lens to the right and up in heights of the picture, `[0, 0.25]`: another part
    /// of the view while the camera looks the same way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift: Option<[f64; 2]>,
    /// The heights of `eye` and `target` are above these nodes, such as a terrain: 1.7 is how one
    /// sees it standing there. A target beside them keeps its height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
}

/// One place on a camera's way. What is left out stays as at the key before (at the first: as
/// the camera was made).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraKey {
    pub frame: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eye: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_fov_deg: Option<f64>,
    /// Of a camera without perspective, which has it from the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ortho_height: Option<f64>,
}

/// A turn of the camera round what it looks at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraOrbit {
    /// Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    pub to: i64,
    /// Default 360, once round. Below 0 the other way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub degrees: Option<f64>,
}

/// A camera that goes along with something that moves. First point it with `camera.look_at` at
/// where the node is at frame `from`: it keeps that view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraFollow {
    /// Any node, or a person (`mia`), whose motion is there already.
    pub node: String,
    /// Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Default: as long as anything in the scene moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Goes round with it as it turns, so that it stays behind a runner or a car. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<bool>,
    /// Seconds over which it evens out jolts and steps, 0 to 5. Default 0.5; 0 is fixed to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<f64>,
}

/// Lets a camera move: past `keys`, in an `orbit`, or along with a node (`follow`). Replaces its
/// earlier way; none of them: it stands still again, as after another `camera.look_at` or
/// `camera.frame`. To stay where it is and only turn after a node: `constraint.look_at`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraMove {
    pub camera: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<CameraKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orbit: Option<CameraOrbit>,
    /// Just the name of a node goes along with it as long as it moves.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient::follow"
    )]
    #[schemars(with = "Option<lenient::FollowArg>")]
    pub follow: Option<CameraFollow>,
    /// Straight and even between the keys. Default false: smooth, starting and ending gently.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linear: Option<bool>,
}

/// Four corners of something with right angles whose size is known.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackRect {
    /// Where they are in the picture: the two nearest you first, left then right, then the far
    /// right and the far left one. Of something upright: bottom left, bottom right, top right,
    /// top left. Shares of the picture from its top left corner, as `[0.31, 0.82]`.
    pub corners: [[f64; 2]; 4],
    /// Metres: from left to right, and from near to far (or from bottom to top).
    pub size: [f64; 2],
    /// It stands upright, its lower edge on the floor: a door, a poster, a box's front. Default
    /// false: it lies on the floor, as a tile, a carpet, a sheet of paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upright: Option<bool>,
}

/// A length in the picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackLength {
    pub from: [f64; 2],
    pub to: [f64; 2],
    pub metres: f64,
}

/// Finds how the camera of a real film moved, from its pictures alone, and makes a camera that
/// moves the same way (motion tracking): what is put into the scene then stays in its place when
/// `compose` lays it over the film. The floor of the film becomes y = 0, the camera starts out
/// looking along -Z. With one photo it finds the camera from `rect` or `horizon`.
///
/// The film is a moving picture of `texture.create`: `path: "clip.mp4"`, or `frames:
/// ["clip/*.jpg"]` with its `fps`; one shot without cuts, up to 600 pictures.
/// To aim a camera at something of the scene use `constraint.look_at`.
///
/// All places in the picture are shares of it from its top left corner: `[0.5, 0.5]` is the
/// middle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraTrack {
    /// The camera to make or to replace.
    pub id: String,
    /// The film or photo.
    pub texture: String,
    /// The lens, if it is known. Default: found from the film; 45 for a photo that does not show
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_fov_deg: Option<f64>,
    /// How high above the floor the camera is at first, which gives everything its size:
    /// default 1.5, as held by a standing person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Something right-angled of known size on the floor (or standing on it): gives size, place
    /// and directions exactly. The origin is its middle (its lower edge's), +X goes to its right,
    /// +Z comes towards you.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<TrackRect>,
    /// Two places on the horizon (or that are as high as the camera): says what is up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon: Option<[[f64; 2]; 2]>,
    /// Lines in the picture that are upright in reality, such as edges of walls and doors, two or
    /// more, each `[[x, y], [x, y]]`: says what is up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upright: Vec<[[f64; 2]; 2]>,
    /// A length that is known, instead of `height`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<TrackLength>,
    /// The scene's frame whose picture `rect`, `horizon`, `upright`, `length`, `marks` and
    /// `sun` are about. Default: the film's first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    /// Makes an empty node at each of these places of the picture, on the floor or on what is
    /// seen there: `{"spot": [0.4, 0.8]}`. Put things there with `parent` or `at`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub marks: std::collections::BTreeMap<String, [f64; 2]>,
    /// `floor`: all `marks` are places on the floor, whatever was found near them; `seen`: on what
    /// is seen there. Default: what the points that could be followed near each say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marks_on: Option<MarksOn>,
    /// Finds the sun from something upright and its shadow on the floor, and makes a light like
    /// `light.sun`, so that new things are lit from the same side and throw shadows the same way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun: Option<TrackSun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarksOn {
    Floor,
    Seen,
}

/// Something upright, such as a pole or a person, and its shadow: places in the picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackSun {
    /// The light to make or to replace. Default `sun`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Where it stands on the floor.
    pub foot: [f64; 2],
    /// Its upper end.
    pub top: [f64; 2],
    /// Where the shadow of that end is on the floor.
    pub tip: [f64; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnimalKind {
    Dog,
    Cat,
    Fox,
    Horse,
    Cow,
    Deer,
}

/// A four-legged animal, ready to move: `character.move` makes it walk, trot, gallop, jump, sit
/// and lie with the gaits of its kind. Makes a group `id`, a skeleton (`{id}_hips`, `{id}_chest`,
/// `{id}_head`, `{id}_jaw`, `{id}_tail_1` ...) and skinned meshes `{id}_body` and `{id}_eyes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnimalCreate {
    pub id: String,
    pub kind: AnimalKind,
    /// Where it stands, default the origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Stands it on these nodes, such as a terrain; the y in `at` is then above them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
    /// Which way it faces, in degrees about Y: 0 (default) is +Z, 90 is +X.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing_deg: Option<f64>,
    /// Metres at the shoulder. Default as usual for its kind: dog 0.56, cat 0.26, fox 0.38,
    /// horse 1.6, cow 1.4, deer 1.05.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// -1 (thin) to 1 (heavy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// Linear colour of the coat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Linear colour of belly, throat and paws, and of patches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_color: Option<[f64; 3]>,
    /// How dark the stripes of a tabby are, 0 to 1. Default 0.6 for a cat without a `color` of its
    /// own, else 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stripes: Option<f64>,
    /// How much of it has patches of the second colour, 0 to 1. Default 0.55 for a cow, else 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patches: Option<f64>,
    /// Linear colour of the iris.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eye_color: Option<[f64; 3]>,
    /// Linear colour of a horse's mane and tail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mane_color: Option<[f64; 3]>,
    /// Length of the fur: 1 (default) as usual for its kind, 0 none (a much lighter mesh).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fur: Option<f64>,
    /// Whether a cow has horns and a deer antlers. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horns: Option<bool>,
    /// Where the patches are. Default: from the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// What a creature starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CreatureKind {
    /// Four legs, wings, horns.
    Dragon,
    /// Two legs and wings.
    Wyvern,
    /// Two legs, small arms, a heavy tail and a large head.
    Dinosaur,
    Lizard,
    /// Thin, upright, with a large head and large black eyes.
    Alien,
    /// Broad, with long arms and ears.
    Troll,
    /// Eight legs, eight eyes.
    Spider,
    /// No legs.
    Serpent,
    /// Two legs, a beak, feathers and wings that fold: an eagle. With other colours and lengths
    /// a gull, a parrot, a raven, a stork.
    Bird,
    /// A bird with a large round head.
    Owl,
    /// Four legs; the front of an eagle, the back of a lion.
    Griffin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CreatureSkin {
    Smooth,
    Scales,
    /// Thick and wrinkled.
    Leather,
    /// Short hair.
    Fur,
    /// Feathers that lie over each other, and wings with long ones.
    Feathers,
}

/// What wings are made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WingKind {
    /// Skin between long fingers, as of bats and dragons.
    Skin,
    /// Long feathers, as of birds; they fold flat against the body.
    Feathers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pupil {
    Round,
    /// Upright, as of cats and snakes.
    Slit,
    /// Lying, as of goats.
    Bar,
}

/// A limb of one's own, round and as thick as its points say.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreatureLimb {
    /// Its joints become `{id}_{name}_1`, `{id}_{name}_2` ...; mirrored `{id}_{name}_1_l` and `_r`.
    pub name: String,
    /// The joint it grows on, without the creature's id: `head`, `chest`, `hips`, `spine`,
    /// `tail_3` ... Default `head`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// 2 to 16 points `[x, y, z, radius]` from its root to its end, in metres from that joint: x to
    /// its left, y up, z ahead. The first is best inside the body: near [0, 0, 0].
    pub points: Vec<[f64; 4]>,
    /// Makes the same on the other side. Default false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mirror: bool,
    /// Linear colour. Default that of the skin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
}

/// A creature of one's own in one command: a body with as many legs, arms, wings, eyes, horns as
/// asked for, in one smooth skin over a skeleton, with a mouth that opens. `character.move` makes
/// it walk, run, crawl, slither and fly. Makes a group `id`, joints (`{id}_hips`, `{id}_chest`,
/// `{id}_head`, `{id}_jaw`, `{id}_tail_1` ...) and skinned meshes `{id}_body`, `{id}_eyes`,
/// `{id}_horn` (horns, claws, teeth), `{id}_wings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreatureCreate {
    pub id: String,
    /// What it starts from: every length, colour and extra not given here is as usual for this kind.
    /// Default dragon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<CreatureKind>,
    /// Where it stands, default the origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Stands it on these nodes, such as a terrain; the y in `at` is then above them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
    /// Which way it faces, in degrees about Y: 0 (default) is +Z, 90 is +X.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing_deg: Option<f64>,
    /// Metres from the ground to the highest point of body or head (horns, spikes and wings not
    /// counted). The rest grows with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// 0 (a snake), 2, 4, 6 or 8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legs: Option<u32>,
    /// 0, 2 or 4. Only with two legs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arms: Option<u32>,
    /// With two legs: 0 the back is level like a bird's, 1 upright like a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upright: Option<f64>,
    /// How long the legs are: 1 as usual. The same for the next lengths and sizes, 0.3 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leg_length: Option<f64>,
    /// How long the arms are, 0.3 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arm_length: Option<f64>,
    /// How long the trunk is, 0.3 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_length: Option<f64>,
    /// How thick body and limbs are, 0.3 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bulk: Option<f64>,
    /// How thick it is at the hips against the chest, 0.4 to 3: 2 gives a spider its abdomen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rump: Option<f64>,
    /// Length of the neck, 0 (none) to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neck: Option<f64>,
    /// How steeply the neck rises, 0 (level) to 90 degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neck_deg: Option<f64>,
    /// Length of the tail, 0 (none) to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail: Option<f64>,
    /// Size of the head, 0.4 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<f64>,
    /// Length of the muzzle: 0 a flat face, 1 as a dragon, up to 2.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muzzle: Option<f64>,
    /// Ridges over the eyes that make it look angry, 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brow: Option<f64>,
    /// How many eyes, 0 to 8. An odd one sits in the middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eyes: Option<u32>,
    /// Size of the eyes, 0.3 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eye_size: Option<f64>,
    /// Shape of the pupils.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pupil: Option<Pupil>,
    /// Length of the teeth, 0 (none) to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teeth: Option<f64>,
    /// Size of pointed ears, 0 (none) to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ears: Option<f64>,
    /// How many horns, 0 to 6. An odd one sits in the middle of the forehead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horns: Option<u32>,
    /// Length of the horns, 0.2 to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horn_length: Option<f64>,
    /// Size of the plates down its back, 0 (none) to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spikes: Option<f64>,
    /// Length of the claws, 0 (none) to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claws: Option<f64>,
    /// Size of the wings, 0 (none) to 3. They hang on joints `{id}_wing_l`, `{id}_wing_fore_l`,
    /// `{id}_wing_fan_l` and four fingers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wings: Option<f64>,
    /// How far the wings are open as it stands: 0 folded, 1 spread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wings_open: Option<f64>,
    /// What they are made of. Default `skin`; `feathers` for those with feathers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wing_kind: Option<WingKind>,
    /// Length of a beak in place of muzzle and teeth, 0 (none) to 4: short ones are hooked as an
    /// eagle's, from 2 on they are straight as a stork's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beak: Option<f64>,
    /// Length of a fan of long feathers at the tail, 0 (none) to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_feathers: Option<f64>,
    /// What its skin is like.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin: Option<CreatureSkin>,
    /// Length of hair or feathers with `skin` `fur` or `feathers`: 1 as usual, up to 3; 0 is a
    /// short coat, only a picture, and no feathers on the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fur: Option<f64>,
    /// Linear colour of the skin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Linear colour of belly and throat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub belly_color: Option<[f64; 3]>,
    /// Linear colour of stripes and spots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_color: Option<[f64; 3]>,
    /// How strong stripes across its back are, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stripes: Option<f64>,
    /// How much of it is covered with spots, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spots: Option<f64>,
    /// Linear colour of the iris; black gives the eyes of a shark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eye_color: Option<[f64; 3]>,
    /// Linear colour of horns, claws and spikes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horn_color: Option<[f64; 3]>,
    /// Linear colour of the skin or the feathers of the wings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wing_color: Option<[f64; 3]>,
    /// Linear colour of head and neck.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_color: Option<[f64; 3]>,
    /// Linear colour of the beak.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beak_color: Option<[f64; 3]>,
    /// Linear colour of the long feathers of the tail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_color: Option<[f64; 3]>,
    /// Linear colour of the lower legs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leg_color: Option<[f64; 3]>,
    /// Linear colour of a suit it wears all over but for head, hands and feet. An alien has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suit_color: Option<[f64; 3]>,
    /// Limbs of one's own that grow smoothly out of it: a trunk, feelers, tentacles, a hump, a crest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limbs: Option<Vec<CreatureLimb>>,
    /// Where the spots and stripes are. Default: from the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    Chair,
    Armchair,
    Sofa,
    Stool,
    Bench,
    Table,
    RoundTable,
    Desk,
    Bed,
    Bookcase,
    Cabinet,
    Wardrobe,
    TableLamp,
    FloorLamp,
    StreetLamp,
    Car,
    Van,
    Truck,
    Bus,
    Sailboat,
    House,
    Apartments,
    Office,
    Shop,
    Barn,
    Room,
    #[serde(alias = "bar")]
    Counter,
    Kitchen,
    #[serde(alias = "refrigerator")]
    Fridge,
    #[serde(alias = "oven")]
    Stove,
    WashingMachine,
    #[serde(alias = "basin")]
    Washbasin,
    Toilet,
    #[serde(alias = "bath")]
    Bathtub,
    #[serde(alias = "tv")]
    Television,
    Laptop,
    #[serde(alias = "smartphone")]
    Phone,
    #[serde(alias = "mug")]
    Cup,
    #[serde(alias = "tumbler")]
    Glass,
    Bottle,
    Plate,
    Bowl,
    Tray,
    #[serde(alias = "flowers")]
    Vase,
    #[serde(alias = "plant")]
    PottedPlant,
    Book,
    #[serde(alias = "picture_frame")]
    Picture,
    Clock,
    #[serde(alias = "carpet")]
    Rug,
    #[serde(alias = "cushion")]
    Pillow,
    #[serde(alias = "ceiling_lamp")]
    PendantLamp,
    #[serde(alias = "trash_can")]
    Bin,
    Fence,
    TrafficLight,
    #[serde(alias = "umbrella")]
    Parasol,
    #[serde(alias = "curtain")]
    Curtains,
    #[serde(alias = "throw")]
    Blanket,
    Basket,
    /// A studio's paper sweep: floor that curves up into a wall behind, for product pictures.
    /// Open to +Z, 4 x 2.5 x 4 m; wider than the picture, so that no edge shows.
    #[serde(alias = "cove", alias = "cyclorama", alias = "backdrop_paper")]
    Backdrop,
    #[serde(alias = "bike")]
    Bicycle,
    /// An airliner, 37 m long.
    #[serde(
        alias = "aeroplane",
        alias = "airliner",
        alias = "plane",
        alias = "jet"
    )]
    Airplane,
    /// A light aeroplane with a propeller and high wings.
    #[serde(alias = "propeller_plane", alias = "cessna")]
    SmallPlane,
    #[serde(alias = "chopper")]
    Helicopter,
    #[serde(alias = "air_balloon")]
    HotAirBalloon,
    #[serde(alias = "spaceship")]
    Rocket,
    Tent,
    /// Seven party balloons on strings.
    #[serde(alias = "balloon")]
    Balloons,
    #[serde(alias = "present", alias = "gift_box")]
    Gift,
    #[serde(alias = "birthday_cake")]
    Cake,
    Guitar,
    #[serde(alias = "shelf")]
    WallShelf,
    #[serde(alias = "coats")]
    CoatRack,
    #[serde(alias = "shoes")]
    Boots,
    #[serde(alias = "teddy_bear")]
    Teddy,
    #[serde(alias = "toys")]
    ToyBlocks,
    Fireplace,
    #[serde(alias = "computer_screen")]
    Monitor,
    Candle,
    #[serde(alias = "box")]
    Crate,
    Barrel,
    #[serde(alias = "treasure_chest")]
    Chest,
    #[serde(alias = "cone")]
    TrafficCone,
    Ladder,
}

/// Where a decal is seen from, in the node's own axes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SeenFrom {
    Side(SideName),
    /// The way from the thing to the viewer, such as `[0, 1, 1]`.
    Way(Vec3),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SideName {
    /// Seen from +Z.
    Front,
    Back,
    /// Seen from -X: a character's right, the viewer's left.
    Left,
    /// Seen from +X.
    Right,
    Top,
    Bottom,
}

/// A picture stuck onto a thing, following its shape: labels, logos, number plates, prints on
/// clothes, eyes, stains, road marks. Makes a node `id` below the one it sticks to (it moves and
/// bends along), with mesh `{id}_mesh` and material `{id}_mat`. Give one of `path`, `svg`,
/// `texture`, `material`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeDecal {
    pub id: String,
    /// What it sticks to: a node with a mesh, or a group (`model.create`, a character): then the
    /// part of it that is met first.
    pub node: String,
    /// Asset path of a PNG or SVG. Its alpha shows the thing below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The picture as a drawing: `<svg ...>...</svg>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    /// A texture that exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// A material that exists, such as a glowing one; its pictures fill the decal once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Metres. With one of `width` and `height` the other follows from the picture; default:
    /// half as wide as the thing is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// `front` (default), `back`, `left`, `right`, `top`, `bottom`, or the way to the viewer; in
    /// the axes of `node`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<SeenFrom>,
    /// A place in the world on the line of sight through its middle, default the middle of `node`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Metres `[right, up]` from there, as the viewer sees it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift: Option<[f64; 2]>,
    /// Turned against the clock, as the viewer sees it, in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_deg: Option<f64>,
    /// Wound round the node's upright middle line, not thrown on from one side: labels on
    /// bottles, cans, cups. A `width` of the whole way round closes. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    /// How far behind the first place it meets it still sticks, in metres. Default half its
    /// longer side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<f64>,
    /// Frame at whose pose it is put on, default none: at rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
}

/// Paints over a finished thing and all below it: worn edges, rust, dirt in the corners, mud from
/// below, dust, moss or snow on top, stripes, brush strokes. What was there stays below, bumps and
/// pictures too. Used again it adds on top. Each part gets a material `{part}_paint` with pictures
/// `{part}_paint_color`, `_surface`, `_normal`, `_glow`, so it shows in every file format. Glass,
/// hair and see-through things are left as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodePaint {
    /// A node with a mesh, or a group: `model.create`, a character, an import.
    #[serde(alias = "id")]
    pub node: String,
    /// From the lowest to the topmost, 1 to 12.
    pub layers: Vec<PaintLayer>,
    /// Only these parts, by the names of nodes or materials, `*` at the end for all that start so;
    /// each layer can have an `only` of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Names>,
    /// Named steps for the formulas of all layers, as in `material.nodes`.
    #[serde(
        default,
        rename = "let",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub lets: std::collections::BTreeMap<String, Formula>,
    /// Side of the pictures of the largest part in pixels, 64 to 2048; smaller parts get smaller
    /// ones. Default 1024.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// Frame at whose pose it is painted, default none: at rest. The paint moves along after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
}

/// One coat of paint. Colours, roughness and so on have fitting values for each kind; each can be
/// a number, `"#rrggbb"` or a formula of `p` (place in the world, metres), `n` (normal, `n.y` is 1
/// on top), `old` (the colour below), `edge(metres)`, `cavity(metres)`, `noise(p / size)`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaintLayer {
    /// Default `fill`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PaintKind>,
    /// How much of the surface it takes, 0 to 1, default 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
    /// How well it hides what is below, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Formula>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<Formula>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<Formula>,
    /// Glow, any brightness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive: Option<Formula>,
    /// How far it stands out, in metres; below 0 it is cut in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<Formula>,
    /// Size of its patches in metres. Default a twentieth of the whole thing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Another number, another pattern. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    /// Only these parts, by the names of nodes or materials, `*` at the end for all that start so.
    /// Default all; `wear` and `rust` leave out what is called glass, window, tyre or light.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Names>,
    /// Only where this formula is 1, not where it is 0: `"p.y < 0.6"`, `"n.z > 0.5"`.
    #[serde(default, rename = "where", skip_serializing_if = "Option::is_none")]
    pub only_where: Option<Formula>,
    /// A band: it lies between the planes through these two points of the world, square to the
    /// line from one to the other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec3>,
    /// A stroke: points of the world on or near the surface, 1 to 65. One point makes a dot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<Vec3>>,
    /// Width of the stroke in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// How soft the border of a stroke or band is: 0 (default) a brush or tape, 1 a spray can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft: Option<f64>,
    /// A stroke only: the way the painter looks. The stroke lands on all that faces them there,
    /// however far; the points may then float before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toward: Option<Vec3>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaintKind {
    /// Everywhere, or where `where` says.
    #[default]
    Fill,
    /// Paint rubbed off at the edges: bare metal, or give the `color` of bare wood and `metallic` 0.
    Wear,
    Scratches,
    Rust,
    /// Dark in the corners.
    Dirt,
    /// On all that faces up.
    Dust,
    /// Thick at the foot, thrown up in drops above.
    Mud,
    Moss,
    Snow,
    /// Run down by the rain.
    Streaks,
    /// Drops of paint.
    Splatter,
    /// Between two planes: a stripe right round.
    Band,
    /// Along points, with a brush or a spray can.
    Stroke,
}

/// Many parts and materials become one light mesh with one material, as games and the web want
/// them: far fewer triangles, and pictures that keep colour, bumps, shine, glow and the shade of
/// nooks. Joints, turning wheels, faces that smile and talk go on working. Makes a node `id` below
/// `node`, with `{id}_mesh`, `{id}_mat` and pictures `{id}_color`, `{id}_normal`, `{id}_surface`
/// (red shade, green roughness, blue metal) and, if it glows, `{id}_glow`. It takes the place of
/// the parts, unless `keep`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeBake {
    pub id: String,
    /// A node with a mesh, or a group: `model.create`, a character, an animal, an import. All
    /// that is visible below it goes in.
    pub node: String,
    /// Triangles to end up with, about. Default an eighth of what there is, 1000 to 15000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triangles: Option<u32>,
    /// Side of the pictures in pixels, 64 to 2048. Default 1024.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// Shade in nooks where little light gets in. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occlusion: Option<bool>,
    /// Leaves the parts as they are, beside the new node. Default false: they go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<bool>,
    /// Frame at whose pose it is made, default none: at rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
}

/// A logo, icon or drawing (SVG) as solids in its own colours, centred on `at`, readable from +Z.
/// Makes a group `id` with, for each colour, a node such as `{id}_ff8800`, its mesh
/// `{id}_ff8800_mesh` and material `{id}_ff8800_mat`. Fills, strokes, holes, clips and text are
/// taken; a gradient becomes its mean colour. What lies over something else is let into it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelSvg {
    pub id: String,
    /// Asset path of the file. Give this or `svg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The drawing itself: `<svg ...>...</svg>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    /// Width of what is drawn in metres. Give this or `height`; default: the longer side is 1 m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Thickness in metres, default a twentieth of the longer side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
    /// Metres that each layer of the drawing stands out over the one it lies on, default 0: all
    /// flush.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raise: Option<f64>,
    /// Round the edges by this many metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bevel: Option<f64>,
    /// What to leave out: `"background"` (a rectangle behind everything else) or colours such as
    /// `"#ffffff"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub without: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Which way it faces, in degrees about Y: 0 (default) is +Z, 90 is +X.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing_deg: Option<f64>,
}

/// What a drawing is made with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DrawPen {
    /// Even, full lines with round ends.
    #[default]
    Marker,
    /// Thin ink lines, a little thinner at their ends.
    Pen,
    /// Grey and grainy.
    Pencil,
    /// Wide, white and rough, for blackboards.
    Chalk,
    /// Wide in the middle and thin at the ends, with streaks.
    Brush,
}

/// One thing that is drawn: give one of `points`, `text`, `circle` or `box`. Metres from the
/// middle of the drawing, x to the right, y up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawStroke {
    /// A line through `[x, y]` points, smooth where there are more than two, or through `[x, y, z]`,
    /// z towards the viewer: a round line in space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<Vec<f64>>>,
    /// Handwriting, line by line; `\n` starts a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// `[x, y, r]`, or `[x, y, rx, ry]` for an ellipse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle: Option<Vec<f64>>,
    /// `[x, y, width, height]`, x and y its middle.
    #[serde(default, rename = "box", skip_serializing_if = "Option::is_none")]
    pub rect: Option<[f64; 4]>,
    /// Where text is written: the middle of its first line, or its left end with `align` left.
    /// Default the middle of the drawing. Anything else is moved by this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    /// Height of a capital letter, default 0.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Default `center`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    /// A smooth line, default true; false joins the points straight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    /// Joins the last point to the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<bool>,
    /// An arrowhead at the end of the line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrow: Option<bool>,
    /// Colour of the line, default that of the drawing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Width of the line in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Colour inside the line. Pencil and chalk shade it with strokes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<[f64; 3]>,
    /// Shades the inside with slanting lines of this colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hatch: Option<[f64; 3]>,
    /// Frame at which this one is begun, in place of its turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Frame at which it is done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Frame from which it is wiped away, from its start to its end: it takes 12 frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub erase: Option<i64>,
}

/// A drawing by hand, in lines of a pen, pencil, marker, chalk or brush, upright and readable
/// from +Z: sketches, handwriting, arrows, diagrams. With `from` and `to` it draws itself, one
/// stroke after the other in the order given. Makes a node `id`, its mesh `{id}_mesh`, material
/// `{id}_mat`, and with `to` an empty node `{id}_tip` that goes where the pen is: parent a pen or
/// a hand's goal to it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingCreate {
    pub id: String,
    /// What is drawn, first to last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strokes: Option<Vec<DrawStroke>>,
    /// A drawing file (SVG) under the asset root: its outlines are drawn, then filled. It comes
    /// before `strokes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The same written here: `<svg ...>...</svg>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    /// Width in metres of the SVG. Give this or `height`; default: the longer side is 1 m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Default marker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pen: Option<DrawPen>,
    /// Colour of the lines. Default nearly black, grey for pencil, white for chalk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Width of the lines in metres. Default marker and chalk 0.012, brush 0.025, pencil 0.006, pen
    /// 0.004, and thinner for small text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_width: Option<f64>,
    /// How unsteady the hand is: 0 (ruled) to 3, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shake: Option<f64>,
    /// Glows in the dark, like neon or light painting: how bright, 1 as a white wall in daylight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow: Option<f64>,
    /// The middle of the drawing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Which way it faces, in degrees about Y: 0 (default) is +Z, 90 is +X.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing_deg: Option<f64>,
    /// Leans back by so many degrees: 90 lies on a table and is read from above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tilt_deg: Option<f64>,
    /// Frame at which the pen begins, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Frame at which all is drawn. Without it the drawing is there from the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Draws all lines anew so many times a second, as in animated films by hand: 8 is lively.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redraw: Option<f64>,
    /// Last frame of the redrawing, default `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redraw_to: Option<i64>,
}

/// Who flies or swims.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlockKind {
    /// Small and dark, like starlings: 0.36 m across the wings.
    Bird,
    /// 0.66 m, grey, some white.
    Pigeon,
    /// 0.95 m, black.
    Crow,
    /// 1.35 m, white and grey; glides much.
    Gull,
    /// 1.6 m, brown; flies in a V.
    Goose,
    /// 0.3 m.
    Bat,
    /// 0.09 m, in four colours.
    Butterfly,
    /// 0.22 m long.
    Fish,
}

/// How a flock keeps together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlockOrder {
    /// A cloud that turns as one.
    Loose,
    /// The first ahead, the others behind it on two sides.
    V,
    /// One behind the other.
    Line,
}

/// Where and when a flock sits. Who comes near one of them (`flee`) makes them all fly up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlockRest {
    /// Nodes they sit on, as these are at the flock's `from`. Default: the ground at y = 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Vec<String>>,
    /// About where. Default: below where the flock is then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// How far from there at most, metres. Default: as much room as they need.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<f64>,
    /// The frame they begin to come down. Left out: they sit there from the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// The frame they fly up again. Left out: they stay, unless something they `flee` comes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// How near something they `flee` may come before they fly up, metres. Default: six times
    /// their size, 4 m for pigeons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shy: Option<f64>,
}

/// A flock of birds, a school of fish, butterflies, bats: each keeps its distance from the next,
/// goes the way the others go and stays with them, turns away before it meets something, leans
/// into turns, beats its wings or its tail and glides. What Blender calls boids. They become
/// nodes with keys, so every file format has them.
///
/// Where they go: along `path`, with the node `follow`, or about `at`, in a box `within` if you
/// give one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlockCreate {
    pub id: String,
    /// Ready-made ones. Or give `node`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<FlockKind>,
    /// A thing of your own, facing +Z, that is copied with all its parts and their motion: a
    /// drone, a paper plane, a bee. It stays where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// How many, 1 to 600. Default 40.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// Metres across the wings, or from nose to tail. Default: as in life.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Linear colours, up to 8, of which each has one. Default: as in life.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors: Option<Vec<[f64; 3]>>,
    /// The middle of where they go about. Default 8 m up, fish at 0. With `follow`: where beside
    /// the node, default 4 m above it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// Size of the box about `at` that they stay in, such as an aquarium. Default: as much as
    /// they need.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<[f64; 3]>,
    /// Places they go along, as a smooth line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<[f64; 3]>>,
    /// A node they stay with: gulls and a boat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<String>,
    /// Nodes they keep away from, also while these move: a shark, a hawk, a child that runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flee: Option<Vec<String>>,
    /// They sit for a while: on a roof, on wires, on a square. Birds and butterflies, and
    /// things of your own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest: Option<FlockRest>,
    /// Nodes they go round, as these are at `from`. Default: everything that is there. `[]`:
    /// nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avoid: Option<Vec<String>>,
    /// Default: geese `v`, others `loose`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<FlockOrder>,
    /// Distance to the next, in sizes of one. Default 1.3 (fish) to 5 (butterflies).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// Metres a second. Default: as in life, or with `path` and `to` as it takes to arrive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// First frame, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame. Default: at the end of the path, or 150 after `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Another number, another flock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// What the ground is, or what is left on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Snow,
    Sand,
    Mud,
    /// Wet prints on a dry floor.
    Wet,
    /// Coloured prints on a floor: paint, mud carried indoors.
    Paint,
}

/// Ground that remembers what went over it: footprints, paw prints, tyre tracks, the furrow of
/// a ball, the hole where something fell. Have everything move first, then this.
///
/// `snow`, `sand` and `mud` lie `depth` thick on the node `on`: whatever walks or rolls on it
/// sinks in down to the firm ground, and what it presses away comes up beside. The node gets
/// the new mesh `id`, finer where something goes, which changes as it does. `wet` and `paint`
/// leave the ground as it is and make a node `id` with the prints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroundTracks {
    pub id: String,
    /// The node that is the ground: a plane, a floor, a `mesh.terrain`.
    pub on: String,
    /// What leaves tracks: people, animals, cars, balls, with all that belongs to them.
    pub by: Names,
    pub kind: TrackKind,
    /// First frame. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame. Default: when everything has stopped moving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// How thick it lies, metres. Default: snow 0.07, sand 0.035, mud 0.05. In
    /// deep snow (0.2) feet plough furrows. Not for `wet`, `paint`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
    /// How much of what is pressed away comes up at the edges, 0 to 1. Default: snow 0.3,
    /// sand 0.7, mud 0.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rim: Option<f64>,
    /// Size of the finest triangles, metres. Default 0.015, larger for long tracks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine: Option<f64>,
    /// For the prints of `wet` and `paint`, or for ground that has none yet. Default: one of its
    /// own, `{id}_mat`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Linear colour of the material made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
}

/// A meadow: grass and flowers on the ground, thick near a camera and ever thinner, with wider
/// blades, away from it, so that all of it looks full. Makes a node `id`, its mesh `{id}_mesh` and
/// material `{id}_mat`. It takes the colour of the ground and grows only where that is green, not
/// on the road or water of a `mesh.terrain`, nor where it is steep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrassCreate {
    pub id: String,
    /// The nodes it grows on.
    pub on: Names,
    /// The camera that looks at it: grass is made only where that sees it, along its whole way if
    /// it moves. Default the only camera there is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// Instead of `view`: `[x, z]` of its middle, about as thick everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    /// How far from the camera or the middle it reaches, metres. Default 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Metres. Default 0.15; a lawn 0.05, a wild meadow 0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Blades, 1..=300000. Default 80000. Fewer are wider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// Flowers in a square metre close by, in patches. Default 0; a few 5, many 40.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flowers: Option<f64>,
    /// Linear colours. Default white, yellow and violet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flower_colors: Option<Vec<[f64; 3]>>,
    /// Linear colour of the grass instead of that of the ground; then it grows on ground of any
    /// colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Not on, over or under these nodes: houses, paths, a pond.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<String>,
    /// How many metres it keeps from them. Default 0.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<f64>,
    /// Sways in this wind (m/s) from frame `from` to `to`. A breeze is 2, strong wind 8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// Ready-made furniture, vehicles and buildings, on the ground and facing +Z. Makes a group
/// `id` with parts `{id}_wood`, `{id}_cloth` ... and materials `{id}_wood_mat` ... that
/// `material.update` changes. What moves is a node of its own: wheels (`{id}_wheel_fl`, for
/// `node.move`), doors and drawers (`track.set`). The answer's note names them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelCreate {
    pub id: String,
    pub kind: ModelKind,
    /// Where its middle stands on the ground, default the origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Stands it on these nodes, such as a terrain or a table; the y in `at` is then above them.
    /// Vehicles tilt with the slope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
    /// Which way it faces, in degrees about Y: 0 (default) is +Z, 90 is +X.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing_deg: Option<f64>,
    /// `[width, height, depth]` in metres. Default as usual for its kind; the note tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec3>,
    /// Linear colour of the main thing: wood of a table, cloth of a sofa, a car's paint, walls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Linear colour of the other thing: a chair's seat, handles, a bed's cover, a roof.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_color: Option<[f64; 3]>,
    /// Storeys of a building, 1 to 60.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floors: Option<u32>,
    /// Switched on: a lamp shines (adds the light `{id}_light`), a car has its lights on, some
    /// windows of a house are lit. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lit: Option<bool>,
    /// Takes the place of the model with this ID, to switch a lamp on or change a colour, size or
    /// kind: say all that is wanted anew. It stands where that stood unless `at` or `facing_deg`
    /// say otherwise, and keeps its movement, its parent and what hangs on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace: Option<bool>,
    /// A room only: true closes it above. The ceiling is a node of its own, `{id}_ceiling`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling: Option<bool>,
    /// A room only: true gives it its fourth wall, at +Z: `{id}_front`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_wall: Option<bool>,
    /// Which books stand on a shelf, which windows are lit. Default: from the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// A house from its floor plan, to walk through and to furnish: walls painted room by room,
/// floors, ceilings, windows with glass, doors that open, stairs, a roof. Rooms are rectangles
/// `[x, z]` in metres that touch where they share a wall; the walls, 0.12 m inside and 0.3 m
/// outside, come by themselves. `{"id":"home","rooms":[{"name":"hall","from":[0,0],"to":[2,6]},
/// {"name":"living","from":[2,0],"to":[7,6]}]}` is enough: doors and windows that are not given
/// are placed as usual. All places are in the plan, before `at` and `facing_deg`; +Z is the front.
/// The floor of storey 0 is y = 0, of the next 2.85 (`room_height` + 0.25).
///
/// Makes the group `id` with `{id}_floor_0`, `{id}_ceiling_0`, `{id}_floor_1` ... `{id}_roof`,
/// each to be hidden to look in, `{id}_ROOM_wall` and `{id}_ROOM_floor` with materials of these
/// names and `_mat`, and a node for each door. The note tells free floor, doors and stairs.
/// `model.create kind:"house"` is only a house to see from outside.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HouseCreate {
    pub id: String,
    /// Where the plan's origin stands, with the floor of storey 0 at this height; 0.15 m of
    /// foundation are below that. Default the origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Which way the front (+Z) looks, degrees about Y.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing_deg: Option<f64>,
    pub rooms: Vec<HouseRoom>,
    /// Left out: a front door and one into every room. `[]`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doors: Option<Vec<HouseDoor>>,
    /// Left out: in all outer walls. `[]`: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<Vec<HouseWindow>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stairs: Vec<HouseStair>,
    /// From floor to ceiling, default 2.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_height: Option<f64>,
    /// Linear colour of walls whose room has none of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_color: Option<[f64; 3]>,
    /// Default `wood`; a room can have its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<FloorKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_color: Option<[f64; 3]>,
    /// Default `plaster`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<OutsideKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_color: Option<[f64; 3]>,
    /// Window frames, casings, skirting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_color: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_color: Option<[f64; 3]>,
    /// Default `gable`; pitched ones need walls along x and z.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof: Option<RoofKind>,
    /// Slope, default 36, of a hip roof 28.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_color: Option<[f64; 3]>,
    /// A lamp at the ceiling of every room, with a light `{id}_ROOM_light`. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lamps: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// A part of a city, alive: streets with pavements, markings, crossings, lamps and trees, blocks
/// full of buildings, parks, parked cars, cars that keep to their lanes, keep their distance and
/// wait at the lights, people on the pavements. `{"id":"town"}` is enough. The roads lie at the
/// height of `at`, its middle; the ground beyond is yours to make.
///
/// Makes the group `id` with `{id}_asphalt`, `_paving`, `_line` ..., `{id}_building_1` on,
/// `{id}_car_1` on (driving, along +Z of their own), `{id}_parked_1`, `{id}_tree_1`,
/// `{id}_lamp_1`, `{id}_person_1`: each can be moved, deleted or replaced. The note tells where
/// the streets run and good places for a camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CityCreate {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing_deg: Option<f64>,
    /// How many blocks along x and along z, 1 to 8. Default `[3, 3]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocks: Option<[u32; 2]>,
    /// Width and depth of a block between its pavements, in metres, 40 to 200. Default as usual
    /// for the style, about `[90, 60]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_size: Option<[f64; 2]>,
    /// Default `downtown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<CityStyle>,
    /// Storeys of the tallest building, 1 to 60. Default 38 downtown, 6 in a town, 2 in a suburb.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floors: Option<u32>,
    /// How many of the blocks are parks, the first in the middle. Default 1 from six blocks on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parks: Option<u32>,
    /// Trees along the streets and in gardens. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trees: Option<bool>,
    /// Cars that drive, 0 to 200. Default 5 for every block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cars: Option<u32>,
    /// Cars along the kerbs. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked: Option<bool>,
    /// People who walk round the blocks, 0 to 60. Default 0: each takes some time and memory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub people: Option<u32>,
    /// Evening: lamps, headlights and many windows are lit. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lit: Option<bool>,
    /// Which side they drive on. Default `right`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drive_on: Option<RoadSide>,
    /// The last frame cars and people move, from frame 0 on. Default 240; 0: all stand still.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Another number, another city.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CityStyle {
    /// Towers in the middle, offices and flats around.
    Downtown,
    /// Shops and flats of a few storeys.
    Town,
    /// Houses with gardens and drives.
    Suburb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoadSide {
    Left,
    Right,
}

/// `from` one corner `to` the opposite one, or `corners` for other shapes. Up to the middle of
/// the walls: 0.06 m on every side go to them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HouseRoom {
    /// Such as `kitchen`. Rooms called bath or wc get small high windows, doors start from halls.
    pub name: String,
    /// `[x, z]`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<[f64; 2]>,
    /// `[x, z]`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<[f64; 2]>,
    /// `[[x, z], ...]` all the way round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<Vec<[f64; 2]>>,
    /// 0 (default) is the ground floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storey: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_color: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<FloorKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_color: Option<[f64; 3]>,
}

/// Between two rooms, or a room and `outside`, or at a point of a wall.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HouseDoor {
    /// Its node is `{id}_NAME`; default `door_1`, `door_2` ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `["kitchen", "hall"]`: it opens into the first. `["hall", "outside"]` leads out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub between: Option<[String; 2]>,
    /// `[x, z]` of its middle, moved onto the nearest wall. Default: the middle of the wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    /// For `at` without `between`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storey: Option<u32>,
    /// Which outer wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<HouseSide>,
    /// Default 0.9, a double door 1.6.
    #[serde(default, alias = "width", skip_serializing_if = "Option::is_none")]
    pub wide: Option<f64>,
    /// Default 2.05.
    #[serde(default, alias = "height", skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
    /// Default `panels`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<DoorKind>,
    /// How far it stands open, default 0, 90 at right angles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_deg: Option<f64>,
}

/// In the outer wall of a room, or at a point of one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HouseWindow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    /// Which of its outer walls; default the longest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<HouseSide>,
    /// So many side by side, evenly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// `[x, z]` of its middle, instead of `room`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    /// For `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storey: Option<u32>,
    /// Default 1.3.
    #[serde(default, alias = "width", skip_serializing_if = "Option::is_none")]
    pub wide: Option<f64>,
    /// Default up to 2.1 m above the floor.
    #[serde(default, alias = "height", skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
    /// Its lower edge above the floor, default 0.9; 0 for one down to the floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sill: Option<f64>,
}

/// One storey up, with an opening in the floor above and railings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HouseStair {
    /// `[[x, z], ...]` along its middle, from the first step to where one steps onto the floor
    /// above; it turns at points between, by 90 degrees. To turn back: two points as far apart as
    /// it is wide. A straight one takes about 4 m.
    pub path: Vec<[f64; 2]>,
    /// Where it starts, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storey: Option<u32>,
    /// Default 0.9.
    #[serde(default, alias = "width", skip_serializing_if = "Option::is_none")]
    pub wide: Option<f64>,
}

/// Seen from the front: `right` is +X.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HouseSide {
    /// +Z
    Front,
    /// +X
    Right,
    /// -Z
    Back,
    /// -X
    Left,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DoorKind {
    #[default]
    Panels,
    Glass,
    /// Two leaves; one that leads outside has glass in them.
    Double,
    /// Just the way through.
    Open,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FloorKind {
    #[default]
    Wood,
    Tiles,
    Stone,
    Concrete,
    Carpet,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutsideKind {
    #[default]
    Plaster,
    Bricks,
    Boards,
    Concrete,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoofKind {
    #[default]
    Gable,
    Hip,
    Flat,
    /// Open above but for the ceilings.
    None,
}

/// A person, dressed and ready to move: `character.move` walks them, `shape.set` moves the face.
/// Everything but `id` may be left out and then differs from person to person. Makes a group
/// `id`, a skeleton of 52 joints (`{id}_hips`, `{id}_head`, `{id}_hand_l` ...) and skinned meshes
/// `{id}_face`, `_skin`, `_eyes`, `_mouth`, `_brows`, `_hair`, `_top`, `_bottom`, `_shoes`, each
/// with a material of that name and `_mat`. Things to wear or hold: give them a joint as parent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CharacterCreate {
    pub id: String,
    /// Where the feet stand, default the origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Stands them on these nodes, such as a terrain; the y in `at` is then above them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
    /// Which way they face, in degrees about Y: 0 (default) is +Z, 90 is +X.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing_deg: Option<f64>,
    /// `female`, `male`, or a number between 0 (female) and 1 (male).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sex: Option<Sex>,
    /// Years, 3 to 95.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age: Option<f64>,
    /// Metres, 0.7 to 2.4. Default: what fits the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// -1 (thin) to 1 (heavy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// -1 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muscle: Option<f64>,
    /// Shape of the face and body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<Features>,
    /// From 0 (very light) to 1 (very dark), or a linear colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin: Option<SkinTone>,
    /// Linear colour of the iris.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eye_color: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hair: Option<HairKind>,
    /// Linear colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hair_color: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beard: Option<BeardKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<TopKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_color: Option<[f64; 3]>,
    /// A `dress` brings its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<BottomKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_color: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoes: Option<ShoeKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoe_color: Option<[f64; 3]>,
    /// Face shapes to start with, 0 to 1: `smile`, `open`, `oo`, `press`, `frown`, `sneer`,
    /// `blink_l`, `blink_r`, `wide`, `brows_up`, `brows_down`, `brows_worry`. Later: `shape.set`
    /// with this character as the node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<std::collections::BTreeMap<String, f64>>,
    /// Arms held away from the body, as made, rather than hanging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arms_out: Option<bool>,
    /// Another number, another person. Default: from the ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Sex {
    Named(NamedSex),
    Between(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NamedSex {
    Female,
    Male,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Features {
    African,
    Asian,
    European,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SkinTone {
    Tone(f64),
    Color([f64; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HairKind {
    Bald,
    /// Very short all over.
    Buzz,
    Short,
    /// To the chin.
    Bob,
    /// To the chest.
    Long,
    Ponytail,
    Bun,
    Curly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BeardKind {
    None,
    Stubble,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TopKind {
    Tshirt,
    /// Long sleeves and a collar.
    Shirt,
    Sweater,
    Jacket,
    Dress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BottomKind {
    Trousers,
    Shorts,
    Skirt,
    LongSkirt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShoeKind {
    Sneakers,
    Boots,
    /// Leather lace-ups with a low heel.
    Formal,
    /// Straps over bare feet.
    Sandals,
    Barefoot,
}

/// Make a character, an animal or a creature walk, run, jump, sit, stand, fly ...: whole-body
/// keyframes from a list of steps. Feet do not slide. The skeleton is found by itself; sizes and speeds follow
/// from its legs. It goes on from where the character is at `from`. The response `notes` tell
/// the frames of each step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CharacterMove {
    /// The skinned mesh node, its hips joint, or a group that holds either.
    #[serde(alias = "id")]
    pub character: String,
    /// One after the other.
    pub steps: Vec<MoveStep>,
    /// Frame it begins at, default 0. What the character does later than that is replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Nodes to walk on, with what is below them: stairs, hills. Default: the height of the
    /// points in `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Names>,
    /// Walks on the spot, as games want it: the hips do not travel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_place: Option<bool>,
    /// Which joints are the feet and hands, where that is not found by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joints: Option<CharacterJoints>,
}

/// Put a recorded movement (motion capture) on a character of any size: from a BVH file, or a
/// GLB, FBX, USD or .blend file with a moving skeleton, or from another skeleton in the scene. Both
/// skeletons are found by themselves, whatever their joints are called and however they were
/// built. It begins where the character is at `from`, looking the way it looks there; steps are
/// as long as its legs make them, and feet do not slide. Give one of `path`, `data_base64` or
/// `source`. The response `notes` tell the frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CharacterPlay {
    /// The skinned mesh node, its hips joint, or a group that holds either.
    #[serde(alias = "id")]
    pub character: String,
    /// File under the asset root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<String>,
    /// `bvh`, `glb`, `gltf`, `fbx`, `usd` or `blend`. Default: from the path's extension, else `bvh`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// A node of the scene that holds another, moving skeleton.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Frame it begins at, default 0. What the character does later than that is replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Only this part of the recording: from and to, in seconds from its beginning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<[f64; 2]>,
    /// Default 1; 0.5 is half as fast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// How often, one after the other, each going on from where the last ended. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub times: Option<u32>,
    /// On the spot: the hips do not travel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_place: Option<bool>,
    /// Which joints are the feet and hands, where that is not found by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joints: Option<CharacterJoints>,
    /// The same for the skeleton of the recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_joints: Option<CharacterJoints>,
}

/// Have a character say something: its lips form the words, it blinks, raises its brows and nods.
/// Give `text`, a recording (`path`), or both. From a recording alone the lips follow its sound,
/// in any language; with the text as well they form each word where it is said. Works on people of
/// `character.create`, on animals (their jaw moves), and on imported faces with shapes such as
/// `jawOpen` or `viseme_aa`. What the face and head did before stays under it. Call it after
/// `character.move`. The notes tell at which frame each word begins (for subtitles) and what to
/// put into a film's `sound` to hear it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CharacterSpeak {
    #[serde(alias = "id")]
    pub character: String,
    /// The words, in English or Hindi (Devanagari). Other languages: as they sound, in Latin
    /// letters, or only the recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The recorded voice: a .wav, .mp3 or .ogg under the asset root, at most 2 minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Frame it begins at, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// How long the text takes. Default an easy pace, about 2.5 words a second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// How far the mouth goes: 1 (default) talks, 0.5 mumbles, 1.6 shouts; 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// Only the lips move: no blinks, brows and nods. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still: Option<bool>,
    /// Which nods and blinks. Default: from the words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// Chains of joints or nodes that lag behind what carries them, swing on and come to rest: a
/// tail, ears, an antenna, a chain, an earring, a lamp on its cable. Call it last, after
/// everything that moves what carries them; it writes their rotations. The hair and
/// skirts of people do this by themselves after `character.move`, `.play` and `.hold`; call this
/// for wind, for another stiffness, or after moving the joints yourself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JointsSwing {
    /// A character: its hair, skirt, tail and ears, found by the names of the joints. Or give `nodes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character: Option<String>,
    /// The first of each chain; all below it swing too. What they are attached to must be their
    /// parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<String>>,
    /// Default: the first frame of what carries them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Default: the last frame of what carries them. Give a later one to see it come to rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// 0 (a rope) to 1 (barely bends): how strongly it goes back to its shape. Default 0.25, with
    /// `character` 0.35.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stiffness: Option<f64>,
    /// 0 (swings long) to 1 (no swinging after). Default 0.35, with `character` 0.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damping: Option<f64>,
    /// Default: the shape it has is how it hangs. A number pulls it down from that shape, 1 as on
    /// earth: for a chain that was built sticking out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gravity: Option<f64>,
    /// Metres per second, with gusts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<[f64; 3]>,
    /// Most degrees each joint may turn away from the shape. Default 80, with `character` 35.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_deg: Option<f64>,
    /// Default true: it slides over the body of the skeleton that carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collide: Option<bool>,
}

/// Sit a person on an animal, a creature, a bicycle or any other node and have them go along with
/// it: astride, feet in stirrups or on pedals that turn with the way, hands at reins or
/// handlebar, the back steadier than the mount and bowed when it is fast. Animals and creatures
/// get a saddle, bridle and reins. Call it after the mount's own `character.move` or
/// `node.move`; the person needs not stand near it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CharacterRide {
    /// The rider: the skinned mesh node, its hips joint, or a group that holds either.
    #[serde(alias = "id", alias = "rider")]
    pub character: String,
    /// What is ridden: an animal, a creature, `model.create` bicycle, or any node.
    #[serde(alias = "mount", alias = "node")]
    pub on: String,
    /// First frame in the saddle, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame that goes along, default: as long as the mount moves. After it the rider stays
    /// where they are then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Climb on from the ground in the 2.4 s (72 frames) before `from`: a foot in the stirrup,
    /// the other leg over the back. The rider must stand beside the mount then, and the mount
    /// wait until `from`. Default no: in the saddle from `from` on.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "mount_up")]
    pub get_on: Option<bool>,
    /// Climb down again in the 2.4 s after `to`, and stand beside it.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "dismount")]
    pub get_off: Option<bool>,
    /// Where one sits, in the mount's own coordinates. Default: behind the shoulders, before
    /// wings, on a part named `.._saddle`, or the middle of its top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<[f64; 3]>,
    /// Which hands hold on, default `both`. The others lie on the thighs, free for
    /// `character.hold` (a lance, a flag).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hands: Option<RideHands>,
    /// Left and right handle, in the mount's own coordinates. Default: the ends of a part named
    /// `.._steering`, else reins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grips: Option<[[f64; 3]; 2]>,
    /// Left and right foot rest, in the mount's own coordinates: below the balls of the feet.
    /// Default: a part named `.._pedals`, else down the flanks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feet: Option<[[f64; 3]; 2]>,
    /// How far the back bends forward; default by the kind of mount and its speed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lean_deg: Option<f64>,
    /// Saddle, bridle and reins, default yes for animals and creatures unless they have them or
    /// `seat` is given: `<on>_saddle`, `<on>_bridle`, `<on>_reins`.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "saddle")]
    pub tack: Option<bool>,
    /// Colour of its leather, default brown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tack_color: Option<[f64; 3]>,
    /// Colour of the cloth under the saddle, default red.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_color: Option<[f64; 3]>,
    /// Which joints are the feet and hands, where that is not found by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joints: Option<CharacterJoints>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RideHands {
    Both,
    Left,
    Right,
    None,
}

/// Have a character take a thing in its hand, carry it and put it down. The arm reaches out in
/// the 0.8 s before `from`; back and knees bend as far as is needed; the fingers close until
/// they touch. Then the thing goes along with the character, upright. Call it after the
/// `character.move` and `character.play` that cover these frames. If the thing is out of reach
/// at `from`, it is in the hand from then on (with a warning): so a character can just be given
/// something to hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CharacterHold {
    /// The skinned mesh node, its hips joint, or a group that holds either.
    #[serde(alias = "id")]
    pub character: String,
    /// The thing: a node, with all below it.
    pub node: String,
    /// Default `right`. `both` for boxes and trays: a hand on either side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand: Option<HoldHand>,
    /// Frame the hand closes around it, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Frame it is put down at, with `put`: 45 or more after `from`, as lifting and putting down
    /// take time. Default: it is held to the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Where it then stands: the point under its middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub put: Option<[f64; 3]>,
    /// Where it is carried, default `front`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carry: Option<HoldCarry>,
    /// On the way it goes to the mouth or ear and back: sips from a cup, bites, a phone call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bring: Option<Vec<HoldBring>>,
    /// The point to hold it at, in the node's own coordinates: the hilt of a sword. Default: its
    /// middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grip: Option<[f64; 3]>,
    /// Which joints are the feet and hands, where that is not found by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joints: Option<CharacterJoints>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HoldHand {
    Left,
    Right,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HoldCarry {
    /// Before the body, the elbow bent.
    Front,
    /// The arm hangs and swings: a bag, a stick.
    Side,
    /// Overhead: a torch, a trophy.
    Up,
    /// All the time at the mouth: a flute, a whistle. For sips see `bring`.
    Mouth,
    /// All the time at the ear: a phone.
    Ear,
}

/// The thing is at the mouth or ear from one frame to another; it gets there in the 0.7 s before
/// and leaves in the 0.7 s after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HoldBring {
    pub at: HoldAt,
    pub from: i64,
    pub to: i64,
    /// How far a cup or bottle is tipped, 0 to 120, default 30; the head goes back with it. 0 for
    /// something to bite: it is level then, its side at the lips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tilt_deg: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HoldAt {
    Mouth,
    Ear,
}

/// The ends of the limbs. The two joints above each are its knee and hip, or elbow and shoulder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CharacterJoints {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_foot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_foot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_hand: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_hand: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MoveKind {
    /// For `seconds` (default 1), breathing.
    Stand,
    /// To a point or through several, or straight ahead for `seconds`.
    Walk,
    /// Animals only: between walking and running.
    Trot,
    /// An animal gallops, once it is quick enough.
    #[serde(alias = "gallop")]
    Run,
    /// To a point, or on the spot, `height` high.
    Jump,
    /// On a `seat` for `seconds` (default 2), and up again for the next step. A dog, cat or fox
    /// sits on the ground.
    Sit,
    /// Animals only: on the ground for `seconds` (default 2).
    Lie,
    /// With wings only (a dragon of creature.create): to a point in the air or on the ground, or
    /// through several, or straight ahead for `seconds`; with speed 0 it hovers. It takes off
    /// from the ground, and lands where the way ends on it. With `on`, heights in `to` count from
    /// the ground there: 0 lands.
    Fly,
    /// With wings only: flies to a `seat` (a branch, a roof, a fence, a shoulder: its name) or a
    /// point `to`, lands on top of it, folds the wings and stays for `seconds` (default 2),
    /// looking about. A bird's toes close round what is thin. With both, `to` tells which spot
    /// of the seat. `speed` 0: it is there from the start, with no flight; then it goes along
    /// with a seat that moves. The next `fly` takes off.
    #[serde(alias = "land")]
    Perch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MoveArms {
    Swing,
    /// With the right hand.
    Wave,
    /// Both up in the air.
    Cheer,
    /// Both held in front, as with a box or a tray.
    Carry,
}

/// A point, or several to go through.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Places {
    One(Vec3),
    Many(Vec<Vec3>),
    /// Up to a thing: the name of its node.
    Of(String),
}

/// A point `[x,y,z]`, or the name of a node: where that is when the steps begin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Spot {
    At(Vec3),
    Of(String),
}

impl Spot {
    /// `None` for a name.
    pub fn point(&self) -> Option<Vec3> {
        match self {
            Spot::At(q) => Some(*q),
            Spot::Of(_) => None,
        }
    }
}

/// One thing a character does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveStep {
    pub kind: MoveKind,
    /// Walk, run, jump: a point on the ground `[x,y,z]`, or a list of them to go through in a
    /// smooth curve. Or the name of a node to go up to: `"to":"table"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Places>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// Metres per second. Default for a grown-up: 1.35 walking, 3.5 running; less for small ones.
    /// A horse of 1.6 m: 1.6 walking, 3.9 trotting, 7.1 galloping; a dog of 0.56 m: 0.9, 2.3, 4.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// Of a jump, in metres. Default a third of the leg, more for a long one. Of a flight: how
    /// far above the straight way it rises in between; without `to`, how far up it ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Stand, jump, sit: turn towards this point or node first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<Spot>,
    /// Point or node the head looks at; of a person the face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Spot>,
    /// Default `swing`: as they go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arms: Option<MoveArms>,
    /// What it sits on. The name of a chair, bench or sofa: `"seat":"chair"`; it walks there by
    /// itself, round to the front (+Z of the node). Or the middle of the top as a point: walk to
    /// just in front of that first; it turns its back to it. Default: right behind it, at the
    /// height of a chair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<Spot>,
}

/// Perspective camera aimed at the centre of some nodes and pulled back until every
/// one of them is in view: no need to guess an eye position or render to check.
/// Creates or replaces the camera; the result is an ordinary look-at camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraFrame {
    pub id: String,
    /// Nodes to fit, with their descendants. Default: every visible mesh node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<String>>,
    /// Direction from the subject towards the camera. Default `[0,0.5,1]`: in front
    /// (+Z) and a little above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Vec3>,
    /// A usual view in place of `direction`, without perspective unless `ortho` is false or
    /// `vertical_fov_deg` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<CameraView>,
    /// No perspective (orthographic): near and far things come out in the same size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ortho: Option<bool>,
    /// Opens things up for a floor plan or a section: a straight `view` shows only what lies
    /// beyond this height (top, bottom), x (left, right) or z (front, back), in metres.
    /// `"view":"top","cut":1.4` looks into the rooms of a house.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<f64>,
    /// Default `[0,1,0]`; for `view` top and bottom -Z and +Z.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Vec3>,
    /// Default 40.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_fov_deg: Option<f64>,
    /// Width / height of the renders the fit must hold for. Default 1; wider renders
    /// then have extra room at the sides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
    /// Padding around the subject as a fraction of its size in view: 0 touches the
    /// frame edge, 0.15 (default) leaves 15% room. Range 0..=4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
    /// Fit the pose at this frame. Default: the rest pose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    /// Which meshes each listed node contributes: `subtree` (default here: the node and
    /// its descendants), `self`, or `auto` (its own mesh if it has one, else its subtree).
    /// Hidden meshes never count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundsMode>,
    /// Fixed near clip distance; give `near` and `far` together. The camera then backs
    /// off until `near` clears the subject, and fails if the subject reaches past `far`.
    /// Default: both picked from the fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<f64>,
    /// Fixed far clip distance (with `near`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub far: Option<f64>,
}

/// Where a camera stands: `isometric` at the corner +X +Y +Z; `front` at +Z, `back` at -Z,
/// `right` at +X, `left` at -X, like the face tags of a box; `top` with +X to the right and -Z
/// up (a floor plan).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CameraView {
    Isometric,
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
}

/// Animated node property.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TrackPath {
    Translation,
    /// Keys are XYZW quaternions.
    Rotation,
    /// Keys are XYZ Euler degrees; stored as a quaternion rotation track, with extra keys
    /// inserted so no span turns more than 90 degrees (a full turn keeps its direction).
    RotationEulerDeg,
    /// Keys are `[axis_x, axis_y, axis_z, degrees]`; stored as a quaternion rotation track.
    /// Between keys with the same axis the angle is interpolated, split so no span turns
    /// more than 90 degrees (720 about Y spins twice); between different axes, slerp.
    RotationAxisAngleDeg,
    Scale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    Step,
    Linear,
    /// Shortest-path quaternion interpolation (rotation only).
    Slerp,
}

/// How something gets from key to key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// Jumps at each key.
    #[serde(alias = "constant", alias = "hold")]
    Step,
    /// Straight and even.
    Linear,
    /// Rotation only: the shortest way round.
    Slerp,
    /// One flowing curve through all the keys: starts and ends gently, does not stop at the keys
    /// between and never swings beyond them. The usual choice for things that move.
    #[serde(alias = "bezier", alias = "cubic", alias = "spline")]
    Smooth,
    /// From each key slowly, then faster and faster: something that falls.
    EaseIn,
    /// Fast, then slowing down into each key: something that rolls to a stop.
    EaseOut,
    /// Slow at both ends: stops at every key.
    #[serde(alias = "ease")]
    EaseInOut,
    /// Drops onto the next key and bounces there, lower each time.
    Bounce,
    /// Shoots past the next key and springs back and forth about it.
    #[serde(alias = "spring")]
    Elastic,
    /// Goes a tenth too far, then back.
    #[serde(alias = "back")]
    Overshoot,
}

/// Copy a mesh and give the copy named shapes it can take (Blender's shape keys, glTF's
/// morph targets): a smile, a blink, a flexed muscle. `shape.set` turns them on by a
/// weight, alone or together, per node and over time. Make shapes last, after subdividing
/// or cutting, and before `skin.create`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshShapes {
    pub id: String,
    pub source: String,
    /// Shape name to how the mesh looks with it fully on. At most 256.
    pub shapes: std::collections::BTreeMap<String, ShapeDef>,
}

/// Soft pulls on the mesh, or the ID of a mesh with the same points in other places.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ShapeDef {
    Pulls(Vec<ShapePull>),
    Mesh(String),
}

/// Moves the points near `at` (mesh space): all the way at `at`, fading smoothly to nothing
/// at `radius`. Pulls of one shape add up, each measured on the mesh at rest. A `move` over
/// two thirds of `radius`, or a `scale` over 2.4, folds the surface over itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapePull {
    pub at: Vec3,
    /// A number, or `[x, y, z]` half extents.
    pub radius: PartRadius,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#move: Option<Vec3>,
    /// Factors about `at`: under 1 draws together, over 1 swells. `[1,0.1,1]` flattens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Vec3>,
    /// Turn about `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_euler_deg: Option<Vec3>,
    /// Do the same on the other side of the plane through the origin across this axis
    /// (`"x"` for the other corner of a mouth).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<Axis>,
}

/// Fade a node and everything below it in or out, or make it see-through: 0 is gone, 1 as
/// solid as its material. Its shadow fades along. For a switch without a fade: `step`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeFade {
    pub node: String,
    /// The same all the time, 0..1. Replaces earlier keys. 1 takes the fade away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// `[frame, opacity]`, rising. They replace earlier keys; an empty list takes them away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<(i64, f64)>>,
    /// Between the keys: `linear` (default), `step`, `smooth`, `ease_in`, `bounce` ....
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "ease",
        alias = "easing"
    )]
    pub interpolation: Option<Ease>,
    /// How many times the keys are played, one round after the other. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
}

/// Turn shapes of a node's mesh (`mesh.shapes`) on: 0 is off, 1 fully on; -2 to 2 allowed.
/// For a group (a `character.create`), those of every mesh below it that has them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeSet {
    pub node: String,
    /// Shape name to weight. Shapes not named keep theirs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weights: Option<std::collections::BTreeMap<String, f64>>,
    /// Shape name to `[frame, weight]` keys, rising; they replace earlier keys and take over
    /// from the weight. An empty list deletes the keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<std::collections::BTreeMap<String, Vec<(i64, f64)>>>,
    /// Between these keys: `linear` (default), `step`, `smooth`, `ease_in`, `bounce` ....
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "ease",
        alias = "easing"
    )]
    pub interpolation: Option<Ease>,
    /// How many times the keys are played, one round after the other. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
}

/// Bind a node's mesh to a skeleton. The joints are existing nodes; their current rest pose
/// becomes the bind pose (inverse bind matrices are computed so the mesh does not move at
/// rest), and `node` gets the skin. Animate the joints with `track.set`.
///
/// As in glTF, a skinned mesh follows its joints only: moving the skinned node itself
/// afterwards does not move the mesh. Joint nodes cannot be deleted while a skin uses them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkinCreate {
    pub id: String,
    /// The node whose mesh is bound; it gets `skin` set to this skin.
    pub node: String,
    /// Joint node IDs, 1..=256. A joint's index in this list is its index in explicit weights.
    pub joints: Vec<String>,
    /// Default `"envelope"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weights: Option<SkinWeights>,
}

/// Remove a skin; nodes that used it draw their mesh undeformed again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkinDelete {
    pub id: String,
}

/// Per-vertex joint influences.
///
/// - `"envelope"`: automatic. Each joint's bone runs from the joint to its child joint (a
///   joint without one continues its parent's bone direction and length, as far as the mesh
///   goes). A vertex is
///   weighted by inverse distance to the bones (power 4), keeping the 4 nearest. Bones that it
///   only sees through the air and another part of the mesh do not count, so a hand held before
///   the belly does not pull it along.
/// - an array with one entry per mesh vertex, each a list of `[joint_index, weight]`
///   pairs (at most 4 non-zero; normalised to sum 1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SkinWeights {
    Mode(String),
    Explicit(Vec<Vec<(u32, f64)>>),
}

/// Create or replace a keyframe track. Keys are `[frame, value]` pairs with integer
/// frames at the scene frame rate (30 fps by default).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackSet {
    pub node: String,
    pub path: TrackPath,
    /// Default `linear` (translation/scale) or `slerp` (rotation). `smooth` for a natural move;
    /// `ease_in`, `ease_out`, `ease_in_out`, `bounce`, `elastic`, `overshoot`, `step`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "ease",
        alias = "easing"
    )]
    pub interpolation: Option<Ease>,
    /// How many times the keys are played, one round after the other. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
    /// `[[frame, [value...]], ...]`; `{"frame": f, "value": [...]}` objects are accepted too.
    #[serde(deserialize_with = "lenient::keys")]
    #[schemars(with = "Vec<lenient::KeyArg>")]
    pub keys: Vec<(i64, Vec<f64>)>,
}

/// A number, or a list of them for a colour, a place or a direction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Level {
    One(f64),
    Some(Vec<f64>),
}

/// An unsteady flame or a bad tube: the brightness wavers about what it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Flicker {
    /// Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    pub to: i64,
    /// How far it strays, 0 to 1 of the brightness. Default 0.3, a candle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
    /// Changes per second, default 8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// Another number, another flicker. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// Things that move by formula: a wheel that turns as far as its car has gone, a piston that follows
/// its crank, a needle, a flock, lamps that pulse. What Blender does with drivers.
///
/// Formulas are those of `material.nodes` (numbers, + - * / % ^, `a ? b : c`, sin cos sqrt atan2
/// mix clamp smoothstep noise random `deg(radians)` ...). They know `t` (seconds since `from`), `f`
/// (the frame), `i` (0, 1, 2 ... for each thing named), `count` (how many), `start` (where the node
/// stands at `from`), and for every name in `see`, here `car`: `car` (its place, a point),
/// `car_turn` (degrees it has turned about its own x, y and z since `from`, past 360 too) and
/// `car_gone` (metres it has gone, backwards counts down). Angles in sin and cos are radians.
///
/// It is worked out here and kept as keys, so files have it too. When what it sees changes
/// later, send it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MotionFormula {
    /// A node, light or material, or a list of one kind. `"lamp_*"` is all nodes that start so.
    #[serde(alias = "node", alias = "nodes", alias = "ids")]
    pub id: Names,
    /// Nodes the formulas look at, each under a short name: `{"crank": "crank_wheel"}`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub see: std::collections::BTreeMap<String, String>,
    /// Where it is, as its parent sees it, like `translation`: `"start + vec3(0, 0.1*sin(t*3), 0)"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Formula>,
    /// Degrees about its own x, y and z, on top of how it stands at `from`:
    /// `"vec3(0, 0, -driver_turn.z*20/45)"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<Formula>,
    /// A place its `forward` side points at, as its parent sees it: a rod at its piston, an eye at a
    /// ball. `turn` comes on top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toward: Option<Formula>,
    /// The side that points there, default `+z`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward: Option<Side>,
    /// Times its size at `from`: a number or a `vec3`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Formula>,
    /// 0 (gone) to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<Formula>,
    /// Shapes of `mesh.shapes`, by name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub weights: std::collections::BTreeMap<String, Formula>,
    /// What changes of a light or material, named as in `value.animate`:
    /// `{"lumens": "400 + 300*sin(t*9)"}`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub values: std::collections::BTreeMap<String, Formula>,
    /// Named steps the others use.
    #[serde(
        default,
        rename = "let",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub lets: std::collections::BTreeMap<String, Formula>,
    /// First frame, default 0. Keys before it stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame, default 120 after `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Another number, other noise. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GearKind {
    Wheel,
    /// Teeth on the inside, for a smaller wheel to run in.
    Ring,
    /// A straight row of teeth.
    Rack,
}

/// A gear with real teeth (involutes), so that gears run in each other without cutting in. All that
/// meet need the same `module`. Two wheels meet where their middles are both radii apart, a wheel in a
/// ring at the difference; a radius is `teeth * module / 2`. Then `gears.turn` turns them all.
///
/// Its middle is the origin and its first tooth points to +x (axis y: +x, axis x: +z). A rack runs
/// along +x from its first tooth at the origin, teeth up (+y; axis y: +z), and a wheel stands on it
/// with its middle a radius above the origin's height.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshGear {
    pub id: String,
    /// Default `wheel`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<GearKind>,
    /// Wheel 6 to 400, ring 12 to 400, rack 2 to 400.
    pub teeth: u32,
    /// Size of the teeth: metres of the wheel's width for each tooth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<f64>,
    /// In place of `module`: from the middle to where the teeth meet those of others. The teeth
    /// reach a module further.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Thickness along `axis`, default 5 modules.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "thickness",
        alias = "width"
    )]
    pub depth: Option<f64>,
    /// What it turns about, default `z`: it faces the front. `y` lies flat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Axis>,
    /// Radius of the hole for the axle. Default a quarter of the wheel; 0 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bore: Option<f64>,
    /// Openings between this many spokes, 3 to 24. Default none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spokes: Option<u32>,
    /// Material behind the teeth of a ring, a rack or a wheel with spokes, default 2 modules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rim: Option<f64>,
    /// Teeth that wind round like a screw, -45 to 45. Two wheels that meet need opposite signs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helix_deg: Option<f64>,
    /// Steepness of the teeth, 14 to 30, default 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_deg: Option<f64>,
    /// Room between teeth that meet, in modules, default 0.06. For 3D printing 0.2 or more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play: Option<f64>,
    /// Width of the slanted edges, default 0.08 modules, less where it does not fit. Winding teeth
    /// have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bevel: Option<f64>,
}

/// Turns one gear of `mesh.gear` and every gear that runs in it, on and on: wheels, rings and racks,
/// each as fast and in the direction its teeth ask for. At `from` the driven ones are turned by
/// less than a tooth so that teeth meet gaps. Gears that are children of a gear are on its axle and
/// turn with it. A warning says which gears are too close, too far apart or have other teeth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GearsTurn {
    /// The node of the gear that drives.
    #[serde(alias = "node")]
    pub id: String,
    /// Turns a minute; positive goes round counter-clockwise seen from the end of its axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpm: Option<f64>,
    /// In place of `rpm`: degrees it has turned, a formula of `t` (seconds since `from`) and `f` (the
    /// frame): `"40*sin(t*2)"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<Formula>,
    /// First frame, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Last frame, default 120 after `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

/// Change a light or a material over time: lamps that light up, a sun that sets, colours that
/// turn, things that begin to glow. Nodes move with `track.set`, cameras with `camera.move`.
///
/// Lights: `lumens` (sun and other directional ones: `lux`), `color`, `position`, `direction`,
/// `range`, `radius`, `angle_deg`, `blend`, `size`, `roll_deg`; a sun also `elevation_deg` (-18
/// to 198: past 90 it goes down on the other side) and `azimuth_deg`, with the light and colour it
/// has there. Materials: `base_color`, `opacity`, `metallic`, `roughness`, `emissive`,
/// `transmission`, `ior`, `coat`, `coat_roughness`, `sheen`, `sheen_roughness`, `texture_offset` (scrolls), `texture_scale`,
/// `texture_turn_deg`.
///
/// The exposure stays the same meanwhile, so that lamps are seen to go on and off; it follows
/// the height of the sun in part, as an eye does. `exposure_ev100` sets it. A light made anew
/// under the same ID stands still again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValueAnimate {
    /// A light or a material.
    pub id: String,
    /// What changes, to `[frame, value]` keys, rising. They replace its earlier keys; an empty
    /// list deletes them.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub keys: std::collections::BTreeMap<String, Vec<(i64, Level)>>,
    /// Between these keys: `linear` (default), `smooth`, `step`, `ease_in`, `bounce` ...
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "ease",
        alias = "easing"
    )]
    pub interpolation: Option<Ease>,
    /// How many times the keys are played, one round after the other. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
    /// Wavering brightness of a light, or of the glow of a material, in place of keys for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flicker: Option<Flicker>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackDelete {
    pub node: String,
    pub path: TrackPath,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryStep {}

/// Shorthands agents commonly write, accepted alongside the canonical forms. Requests
/// still serialise to the canonical form, so logs and replays stay uniform.
mod lenient {
    use super::{CameraFollow, Operand};
    use schemars::JsonSchema;
    use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
    use serde::Deserialize;
    use std::fmt;

    /// Schema only: a bare mesh ID or a full operand object.
    #[allow(dead_code, clippy::large_enum_variant)]
    #[derive(JsonSchema)]
    #[serde(untagged)]
    pub enum OperandArg {
        Mesh(String),
        Placed(Operand),
    }

    /// Schema only: `[frame, [value...]]` or `{"frame": f, "value": [...]}`.
    #[allow(dead_code)]
    #[derive(JsonSchema)]
    #[serde(untagged)]
    pub enum KeyArg {
        Pair(i64, Vec<f64>),
        Object { frame: i64, value: Vec<f64> },
    }

    /// Schema only: the name of a node or the full object.
    #[allow(dead_code)]
    #[derive(JsonSchema)]
    #[serde(untagged)]
    pub enum FollowArg {
        Node(String),
        Full(CameraFollow),
    }

    pub fn follow<'de, D: Deserializer<'de>>(d: D) -> Result<Option<CameraFollow>, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Option<CameraFollow>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("the ID of a node or {\"node\": ID, \"to\": frame, ...}")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Some(CameraFollow {
                    node: v.to_owned(),
                    from: None,
                    to: None,
                    turn: None,
                    smooth: None,
                }))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                CameraFollow::deserialize(de::value::MapAccessDeserializer::new(map)).map(Some)
            }
        }
        d.deserialize_any(V)
    }

    struct OperandVisitor;
    impl<'de> Visitor<'de> for OperandVisitor {
        type Value = Operand;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a mesh ID string or an operand object {\"mesh\": ID, ...}")
        }
        fn visit_str<E: de::Error>(self, v: &str) -> Result<Operand, E> {
            Ok(Operand {
                mesh: v.to_owned(),
                translation: None,
                rotation: None,
                rotation_euler_deg: None,
                rotation_axis_angle_deg: None,
                scale: None,
                pattern: None,
                tag: None,
            })
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Operand, A::Error> {
            Operand::deserialize(de::value::MapAccessDeserializer::new(map))
        }
    }

    struct LenientOperand(Operand);
    impl<'de> Deserialize<'de> for LenientOperand {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            d.deserialize_any(OperandVisitor).map(LenientOperand)
        }
    }

    pub fn operand<'de, D: Deserializer<'de>>(d: D) -> Result<Operand, D::Error> {
        d.deserialize_any(OperandVisitor)
    }

    pub fn operands<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Operand>, D::Error> {
        let v: Vec<LenientOperand> = Deserialize::deserialize(d)?;
        Ok(v.into_iter().map(|o| o.0).collect())
    }

    struct LenientKey(i64, Vec<f64>);
    impl<'de> Deserialize<'de> for LenientKey {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = LenientKey;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("a key [frame, [value...]] or {\"frame\": f, \"value\": [...]}")
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<LenientKey, A::Error> {
                    let frame = s
                        .next_element()?
                        .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                    let value = s
                        .next_element()?
                        .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                    if s.next_element::<de::IgnoredAny>()?.is_some() {
                        return Err(de::Error::invalid_length(3, &self));
                    }
                    Ok(LenientKey(frame, value))
                }
                fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<LenientKey, A::Error> {
                    let (mut frame, mut value) = (None, None);
                    while let Some(k) = m.next_key::<String>()? {
                        match k.as_str() {
                            "frame" => frame = Some(m.next_value()?),
                            "value" => value = Some(m.next_value()?),
                            other => {
                                return Err(de::Error::unknown_field(other, &["frame", "value"]))
                            }
                        }
                    }
                    Ok(LenientKey(
                        frame.ok_or_else(|| de::Error::missing_field("frame"))?,
                        value.ok_or_else(|| de::Error::missing_field("value"))?,
                    ))
                }
            }
            d.deserialize_any(V)
        }
    }

    pub fn keys<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(i64, Vec<f64>)>, D::Error> {
        let v: Vec<LenientKey> = Deserialize::deserialize(d)?;
        Ok(v.into_iter().map(|k| (k.0, k.1)).collect())
    }
}

// ---------------------------------------------------------------------------
// Outputs
// ---------------------------------------------------------------------------

/// Work to run against the committed revision. Outputs fail independently and never
/// roll back the edit.
#[allow(clippy::large_enum_variant)] // a handful per request
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutputRequest {
    Inspect(InspectRequest),
    Render(RenderRequest),
    Export(ExportRequest),
    Check(CheckRequest),
    Film(FilmRequest),
    Compose(ComposeRequest),
}

impl OutputRequest {
    pub fn kind(&self) -> &'static str {
        match self {
            OutputRequest::Inspect(_) => "inspect",
            OutputRequest::Render(_) => "render",
            OutputRequest::Export(_) => "export",
            OutputRequest::Check(_) => "check",
            OutputRequest::Film(_) => "film",
            OutputRequest::Compose(_) => "compose",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectRequest {
    /// Nodes to report, such as `["table", "chair_*"]`; default all nodes. Cameras and lights can
    /// be named too: with `frame`, where they are then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<String>>,
    /// Evaluate animation at this frame; default: rest pose (no tracks applied).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    /// How high some nodes are at places. Without `nodes` nothing else is reported then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heights: Option<HeightsAt>,
}

/// Places to measure from above.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HeightsAt {
    /// These nodes, with what is below them.
    pub on: Names,
    /// Up to 10000 places `[x, z]` in the world.
    pub at: Vec<[f64; 2]>,
}

/// Review the scene for problems that are hard to see: objects floating above or sunk
/// into the floor (y = 0), objects passing through each other, duplicates on top of each
/// other, invisible or open meshes, default materials. Each issue names its nodes and,
/// where the remedy is unambiguous, carries the ops that fix it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRequest {
    /// Nodes to check (with their descendants); default all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<String>>,
    /// Check the pose at this frame; default the rest pose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    /// Height of the floor, default 0; `false` where there is none, as for things in the air.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<Floor>,
}

/// A height, or `false` for none.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Floor {
    At(f64),
    Is(bool),
}

/// Labels on a picture: a list, or an object with their look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Labels {
    List(Vec<Label>),
    Sheet(LabelSheet),
}

/// Words on a card beside the things, with a line to what they name. In moving pictures the
/// words stand still and the line follows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Label {
    /// `\n` starts a new line; long lines are broken by themselves.
    pub text: String,
    /// The node it points at: at the middle of what the camera sees of it and what is below it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// The exact place: in the node's own axes, or in the world without `node`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// `left`, `right`, `top` or `bottom` of the things; default `auto`: the nearer of left and
    /// right, or above and below things that stand in a line. `on`: right there, without a line,
    /// and moving along: names of rooms on a plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    /// First and last frame at which it is seen; it fades in and out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LabelSheet {
    pub items: Vec<Label>,
    /// Height of a capital letter as a share of the picture's height, default 0.026, more in
    /// small pictures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Of the words, linear RGB 0..1; default black on a light card, else white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Colour of the lines, default that of the words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<[f64; 3]>,
    /// Colour of the cards, default white; `false` for words without a card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Card>,
}

/// A colour, or `false` for none.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Card {
    Color([f64; 3]),
    Is(bool),
}

/// What is sharp, and how much the rest is blurred. Blur grows with nearness: on a real 50 mm
/// lens too, a cup half a metre away blurs its background, a house does not.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Focus {
    /// The middle of this node (with its children), wherever it is at the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// A point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Vec3>,
    /// Metres in front of the camera.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance: Option<f64>,
    /// Smaller blurs more, as on a full-frame camera: default 2.8, a portrait 1.4. Large scenes
    /// need less than any real lens has: 0.2 makes a street look like a toy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub f_stop: Option<f64>,
    /// Blurred lamps become shapes with this many corners, 3 to 12: 6 is a hexagon. Left out:
    /// round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blades: Option<u32>,
    /// Turns those shapes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_deg: Option<f64>,
    /// How much higher than wide they are, 0.25 to 4: 2 makes the tall ovals of wide-screen
    /// films. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub squeeze: Option<f64>,
}

/// Clouds: how much of the sky they cover, or an object.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Clouds {
    /// 0 to 1: 0.2 a few, 0.5 half the sky, 1 all grey.
    Cover(f64),
    /// `true`: 0.4 of the sky; `false`: none, whatever `render.settings` says.
    Any(bool),
    With(CloudLook),
}

impl Clouds {
    pub fn look(&self) -> CloudLook {
        match self {
            Clouds::Cover(c) => CloudLook {
                cover: Some(*c),
                ..Default::default()
            },
            Clouds::Any(c) => CloudLook {
                cover: Some(if *c { 0.4 } else { 0.0 }),
                ..Default::default()
            },
            Clouds::With(l) => *l,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CloudLook {
    /// `heaps` (default): white heaps with flat bottoms, as on a summer's day; closed and grey
    /// towards `cover` 1. `wisps`: thin veils and streaks high up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<CloudKind>,
    /// Share of the sky, 0 to 1. Default 0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<f64>,
    /// Metres above the ground, 200 to 15000; also makes them larger. Default 1400, `wisps` 8000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Another number, another sky.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// `heaps` throw shadows on the land: patches of light and shade hundreds of metres wide.
    /// For landscapes; a small scene may lie in the shade as a whole. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<bool>,
    /// Metres a second they drift along x and z, up to 1000: `[10, 0]` a breeze, `[150, 40]` as in
    /// a clip that runs fast. Default they stand still.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<[f64; 2]>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CloudKind {
    #[default]
    Heaps,
    Wisps,
}

/// A picture in depth: how it is put together, or an object.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Stereo {
    Mode(StereoMode),
    Look(StereoLook),
}

impl Stereo {
    pub fn look(&self) -> StereoLook {
        match self {
            Stereo::Mode(mode) => StereoLook {
                mode: Some(*mode),
                ..Default::default()
            },
            Stereo::Look(l) => *l,
        }
    }
}

/// How the pictures of the two eyes are put together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StereoMode {
    /// One picture for glasses with a red glass on the left and a cyan one on the right.
    #[default]
    RedCyan,
    /// The left eye's picture on the left, as headsets, 3D televisions and phone viewers take
    /// it. Twice as wide as `size`.
    SideBySide,
    /// The left eye's picture on the right: seen in depth without anything by squinting.
    CrossEyed,
    /// The left eye's picture on top. Twice as high as `size`.
    TopBottom,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StereoLook {
    /// `red_cyan` (default), `side_by_side`, `cross_eyed` or `top_bottom`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<StereoMode>,
    /// Metres between the eyes: more is deeper. Default: a thirtieth of `distance`, which is
    /// pleasant at any size. 0.064 is that of people, so that things have their true size in a
    /// headset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eyes: Option<f64>,
    /// Metres ahead at which things seem to be at the screen; nearer ones stand in front of it.
    /// Default: to the camera's `target`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance: Option<f64>,
}

/// Hazy air: how far one sees in metres, or an object.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Haze {
    /// Metres at which a dark hill can just be told from the sky: 300 fog, 2000 mist, 10000 a
    /// summer's day.
    Visibility(f64),
    With(HazeLook),
}

impl Haze {
    pub fn look(&self) -> HazeLook {
        match self {
            Haze::Visibility(v) => HazeLook {
                visibility: *v,
                top: None,
                color: None,
            },
            Haze::With(l) => *l,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HazeLook {
    /// Metres at which a dark hill can just be told from the sky (at y = 0 with `top`).
    pub visibility: f64,
    /// Ground fog: metres above y = 0 at which it has thinned to a third, so that hills stand
    /// out of it. Left out: as thick everywhere, and the sky stays as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<f64>,
    /// Linear RGB 0..1, as bright as the horizon: dust, smoke, murky water. Left out: the colour
    /// of the horizon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
}

/// A picture that looks drawn: a style, or `{"style", "lines", "line_color", "bands"}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Drawn {
    /// `cartoon`, `ink` or `pencil`.
    Style(String),
    With(DrawnLook),
}

impl Drawn {
    pub fn look(&self) -> DrawnLook {
        match self {
            Drawn::Style(s) => DrawnLook {
                style: Some(s.clone()),
                ..Default::default()
            },
            Drawn::With(l) => l.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawnLook {
    /// `cartoon` (default): plain colours, light in a few bands, outlines. `ink`: black strokes
    /// on white paper, closer and crossed in the dark. `pencil`: the same in grey, by an
    /// unsteady hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Width of the outlines in pixels, 0 to 32; 0 for none. Default: height of the picture /
    /// 320.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<f64>,
    /// Colour of the lines and strokes, linear RGB 0..1. Default nearly black, grey for
    /// `pencil`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_color: Option<[f64; 3]>,
    /// `cartoon`: how many steps of brightness, 1 to 8. Default 3; 1 leaves the light out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bands: Option<u32>,
}

/// What very bright things do in a lens: a style, or an object with a `style` and changes to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Glare {
    /// `star`, `flare` or `anamorphic`.
    Style(String),
    With(GlareLook),
}

/// Every field left out is as the style has it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GlareLook {
    /// `star` (default): rays round the sun, lamps and glowing things. `flare`: fewer rays, and
    /// coloured spots in a line through the middle of the picture. `anamorphic`: one long blue
    /// streak from side to side, as in science fiction films.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// How many rays, 0 to 16. `star` has 6, `flare` 8, `anamorphic` 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rays: Option<u32>,
    /// How long they are, as a share of the picture's height, 0.01 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    /// Turns them anticlockwise; at 0 the first points to the right for `anamorphic`, else
    /// upwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_deg: Option<f64>,
    /// How strong the coloured spots are, 0 to 4. 0 for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spots: Option<f64>,
    /// Tints all of it, linear RGB 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// 1 is as the style has it, 0 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
}

impl Glare {
    /// All that is set, the style's fields included. `None`: there is no such style.
    pub fn look(&self) -> Option<GlareLook> {
        let own = match self {
            Glare::Style(s) => GlareLook {
                style: Some(s.clone()),
                ..Default::default()
            },
            Glare::With(l) => l.clone(),
        };
        let (rays, length, turn, spots, color) = match own.style.as_deref() {
            None | Some("star") => (6, 0.28, 0.0, 0.0, [1.0; 3]),
            Some("flare") => (8, 0.16, 12.0, 1.0, [1.0; 3]),
            Some("anamorphic") => (2, 1.2, 0.0, 0.0, [0.25, 0.5, 1.0]),
            Some(_) => return None,
        };
        Some(GlareLook {
            style: own.style.or(Some("star".into())),
            rays: own.rays.or(Some(rays)),
            length: own.length.or(Some(length)),
            turn_deg: own.turn_deg.or(Some(turn)),
            spots: own.spots.or(Some(spots)),
            color: own.color.or(Some(color)),
            strength: own.strength.or(Some(1.0)),
        })
    }
}

/// Colours of the finished picture: a style, or an object with a `style` and changes to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Grade {
    /// `film`, `warm`, `cold`, `vintage`, `noir`, `dream` or `blockbuster`.
    Style(String),
    With(Box<GradeLook>),
}

/// Every field left out is as the style has it; without a style nothing changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GradeLook {
    /// `film`: a little contrast, warm lights, cool shadows, fine grain. `warm`: evening sun.
    /// `cold`: winter, hospitals. `vintage`: faded, yellowish, grainy, dark corners. `noir`:
    /// black and white, hard. `dream`: soft and pale. `blockbuster`: orange lights on teal
    /// shadows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Stops brighter (1: twice the light) or darker, -8 to 8. Bright parts still roll off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure: Option<f64>,
    /// 1 leaves it, 0.2 to 4. Black and white stay black and white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f64>,
    /// 1 leaves it, 0 is black and white, at most 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    /// -1 (blue) to 1 (orange).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warmth: Option<f64>,
    /// -1 (green) to 1 (magenta).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<f64>,
    /// Colour that the dark parts lean to, RGB 0..1: `[0, 0.4, 0.5]` is teal. Grey does
    /// nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<[f64; 3]>,
    /// Colour that the bright parts lean to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlights: Option<[f64; 3]>,
    /// Darker corners, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vignette: Option<f64>,
    /// Grain of film, 0 to 1; new in every frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain: Option<f64>,
    /// Crisper detail, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpen: Option<f64>,
    /// Coloured seams towards the edges, as from a cheap lens, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fringe: Option<f64>,
}

impl Grade {
    /// All that is set, the style's fields included. `None`: there is no such style.
    pub fn look(&self) -> Option<GradeLook> {
        let own = match self {
            Grade::Style(s) => GradeLook {
                style: Some(s.clone()),
                ..Default::default()
            },
            Grade::With(l) => (**l).clone(),
        };
        let plain = GradeLook::default();
        let base = match own.style.as_deref() {
            None => plain,
            Some("film") => GradeLook {
                contrast: Some(1.15),
                warmth: Some(0.08),
                shadows: Some([0.25, 0.42, 0.5]),
                highlights: Some([0.6, 0.5, 0.38]),
                vignette: Some(0.25),
                grain: Some(0.25),
                ..plain
            },
            Some("warm") => GradeLook {
                warmth: Some(0.45),
                contrast: Some(1.08),
                saturation: Some(1.1),
                ..plain
            },
            Some("cold") => GradeLook {
                warmth: Some(-0.4),
                saturation: Some(0.8),
                contrast: Some(1.1),
                ..plain
            },
            Some("vintage") => GradeLook {
                contrast: Some(0.82),
                saturation: Some(0.65),
                warmth: Some(0.3),
                shadows: Some([0.5, 0.35, 0.3]),
                highlights: Some([0.6, 0.55, 0.3]),
                vignette: Some(0.55),
                grain: Some(0.5),
                fringe: Some(0.3),
                ..plain
            },
            Some("noir") => GradeLook {
                saturation: Some(0.0),
                contrast: Some(1.6),
                vignette: Some(0.6),
                grain: Some(0.45),
                ..plain
            },
            Some("dream") => GradeLook {
                exposure: Some(0.5),
                contrast: Some(0.75),
                saturation: Some(0.85),
                highlights: Some([0.6, 0.45, 0.55]),
                ..plain
            },
            Some("blockbuster") => GradeLook {
                contrast: Some(1.25),
                saturation: Some(1.1),
                shadows: Some([0.0, 0.5, 0.65]),
                highlights: Some([0.85, 0.5, 0.2]),
                vignette: Some(0.3),
                ..plain
            },
            Some(_) => return None,
        };
        Some(GradeLook {
            style: own.style,
            exposure: own.exposure.or(base.exposure),
            contrast: own.contrast.or(base.contrast),
            saturation: own.saturation.or(base.saturation),
            warmth: own.warmth.or(base.warmth),
            tint: own.tint.or(base.tint),
            shadows: own.shadows.or(base.shadows),
            highlights: own.highlights.or(base.highlights),
            vignette: own.vignette.or(base.vignette),
            grain: own.grain.or(base.grain),
            sharpen: own.sharpen.or(base.sharpen),
            fringe: own.fringe.or(base.fringe),
        })
    }
}

/// The look every render of this scene has unless the request says otherwise: fields left out
/// of a `render` output come from here. Kept with the scene, so undo and replay know it.
/// Sending it again replaces all of it; without any field it is cleared. Fields mean what
/// they do in a render.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderSettings {
    /// Used by renders that name no camera.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// `studio`, `sky`, `flat` or `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// A photo of real surroundings (HDRI): lights the scene, shows behind it and in
    /// reflections. Replaces `preset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdri: Option<Hdri>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_ev100: Option<Exposure>,
    /// `draft`, `standard`, `high` or `final`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Light paths for each pixel with `final`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples: Option<u32>,
    /// `aces`, `neutral` or `agx`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tonemap: Option<String>,
    /// Linear RGB 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<bool>,
    /// Of the floor, and of the earth under the sky.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_color: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ao: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflections: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounce: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow: Option<bool>,
    /// `star`, `flare`, `anamorphic`, or an object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glare: Option<Glare>,
    /// Depth of field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<Focus>,
    /// 0 to 4; 0.5 is a film camera's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_blur: Option<f64>,
    /// Share of the sky, or an object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clouds: Option<Clouds>,
    /// Metres one can see, or an object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haze: Option<Haze>,
    /// `cartoon`, `ink` or `pencil`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<Drawn>,
    /// `film`, `noir`, `vintage`, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// Words that point at things: `[{"text": "Piston", "node": "piston"}]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Labels>,
}

impl RenderSettings {
    /// A render that asks for just this.
    pub fn request(&self) -> RenderRequest {
        self.fill(&RenderRequest::default())
    }

    /// `r` with the fields it leaves out filled in from here.
    pub fn fill(&self, r: &RenderRequest) -> RenderRequest {
        let mut r = r.clone();
        if r.camera.is_none() && r.cameras.is_none() {
            r.camera.clone_from(&self.camera);
        }
        // The scene's shape is not that of a picture all around.
        r.size = r.size.or(self.size.filter(|_| !r.panorama));
        // Whichever of the two the request names wins over the scene's.
        let own = r.preset.is_some() || r.hdri.is_some();
        if !own {
            r.preset.clone_from(&self.preset);
            r.hdri.clone_from(&self.hdri);
        }
        // The scene's clouds are those of its own sky.
        let sky = r.hdri.is_none() && r.preset.as_deref().is_none_or(|p| p == "sky");
        r.clouds = r.clouds.or(self.clouds.filter(|_| sky));
        r.clouds = r.clouds.filter(|c| *c != Clouds::Any(false));
        r.haze = r.haze.or(self.haze);
        r.exposure_ev100 = r.exposure_ev100.or(self.exposure_ev100.clone());
        r.quality = r.quality.or_else(|| self.quality.clone());
        let whole = r.quality.as_deref() == Some("final");
        r.samples = r.samples.or(self.samples.filter(|_| whole));
        r.tonemap = r.tonemap.or_else(|| self.tonemap.clone());
        r.background = r.background.or(self.background.filter(|_| !r.transparent));
        r.ground = r.ground.or(self.ground);
        r.ground_color = r.ground_color.or(self.ground_color);
        r.ao = r.ao.or(self.ao);
        r.reflections = r.reflections.or(self.reflections);
        r.bounce = r.bounce.or(self.bounce);
        r.glow = r.glow.or(self.glow);
        r.glare = r
            .glare
            .or_else(|| self.glare.clone().filter(|_| !r.panorama));
        r.focus = r
            .focus
            .or_else(|| self.focus.clone().filter(|_| !r.panorama));
        r.motion_blur = r.motion_blur.or(self.motion_blur);
        r.drawn = r
            .drawn
            .or_else(|| self.drawn.clone().filter(|_| !r.panorama));
        r.grade = r.grade.or_else(|| self.grade.clone());
        r.labels = r.labels.or_else(|| {
            self.labels
                .clone()
                .filter(|_| !r.panorama && r.stereo.is_none())
        });
        r
    }
}

impl RenderRequest {
    /// Check the values that need no scene. The error's path starts at the request.
    pub fn check_look(&self) -> Result<(), ErrorInfo> {
        let bad =
            |path: &str, m: String| ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(path);
        if self.size.is_some_and(|s| s.contains(&0)) {
            return Err(bad("/size", "size must be at least 1 per side".into()));
        }
        if let Some(n) = self.samples {
            if !(4..=4096).contains(&n) {
                return Err(bad("/samples", "samples must be 4 to 4096".into()));
            }
        }
        let whole = self.quality.as_deref() == Some("final");
        if self.samples.is_some() && !whole {
            let m = "samples are the light paths of quality 'final'".to_owned();
            return Err(bad("/samples", m).with_hint("Add \"quality\": \"final\"."));
        }
        if self.drawn.is_some() && whole {
            let m = "a drawn look has no light paths: quality 'final' is for real ones".to_owned();
            return Err(bad("/quality", m).with_hint("Use \"quality\": \"high\" with drawn."));
        }
        let other = self.passes.iter().flatten().position(|p| p != "color");
        if let (Some("draft"), Some(i)) = (self.quality.as_deref(), other) {
            let m = "a draft shows colours only".to_owned();
            return Err(bad(&format!("/passes/{i}"), m)
                .with_hint("Leave `quality` out for the other passes."));
        }
        type Choice<'a> = (&'a str, &'a Option<String>, &'a [&'a str], &'a str);
        let choices: [Choice; 3] = [
            (
                "preset",
                &self.preset,
                &["studio", "sky", "flat", "none"],
                "Presets are studio, sky, flat and none.",
            ),
            (
                "quality",
                &self.quality,
                &["draft", "standard", "high", "final"],
                "Qualities are draft, standard, high and final.",
            ),
            (
                "tonemap",
                &self.tonemap,
                &["aces", "neutral", "agx", "standard"],
                "Tone mappers are aces, neutral, agx and standard.",
            ),
        ];
        for (field, value, known, hint) in choices {
            if let Some(v) = value.as_ref().filter(|v| !known.contains(&v.as_str())) {
                let m = format!("unknown {field} '{v}'");
                return Err(bad(&format!("/{field}"), m).with_hint(hint));
            }
        }
        if self.motion_blur.is_some_and(|v| !(0.0..=4.0).contains(&v)) {
            return Err(
                bad("/motion_blur", "must be 0 to 4".into()).with_hint("0.5 is a film camera's.")
            );
        }
        if let Some(c) = &self.clouds {
            let own = |field: &str| match c {
                Clouds::Cover(_) | Clouds::Any(_) => "/clouds".to_owned(),
                Clouds::With(_) => format!("/clouds/{field}"),
            };
            if self.hdri.is_some() || self.preset.as_deref().is_some_and(|p| p != "sky") {
                return Err(bad("/clouds", "clouds need the sky behind them".into())
                    .with_hint("Use preset \"sky\", with light.sun for the sun."));
            }
            let l = c.look();
            if l.cover.is_some_and(|v| !(0.0..=1.0).contains(&v)) {
                return Err(bad(&own("cover"), "must be 0 to 1".into())
                    .with_hint("0.2 a few clouds, 0.5 half the sky, 1 all grey."));
            }
            if l.height.is_some_and(|v| !(200.0..=15000.0).contains(&v)) {
                return Err(bad(&own("height"), "must be 200 to 15000 metres".into()));
            }
            if (l.wind).is_some_and(|w| !w.iter().all(|v| v.abs() <= 1000.0)) {
                return Err(
                    bad(&own("wind"), "must be -1000 to 1000 metres a second".into())
                        .with_hint("[10, 0] is a breeze, [150, 40] a sky that rushes by."),
                );
            }
        }
        if let Some(h) = &self.haze {
            let own = |field: &str| match h {
                Haze::Visibility(_) => "/haze".to_owned(),
                Haze::With(_) => format!("/haze/{field}"),
            };
            let l = h.look();
            if !(0.1..=1e7).contains(&l.visibility) {
                return Err(bad(&own("visibility"), "must be 0.1 to 1e7 metres".into())
                    .with_hint("How far one sees: 300 fog, 2000 mist, 10000 a summer's day."));
            }
            if l.top.is_some_and(|v| !(0.01..=1e5).contains(&v)) {
                return Err(bad("/haze/top", "must be 0.01 to 100000 metres".into()));
            }
            if (l.color).is_some_and(|c| c.iter().any(|v| !(0.0..=1.0).contains(v))) {
                return Err(bad("/haze/color", "must be 0 to 1 per colour".into()));
            }
        }
        if let Some(g) = &self.grade {
            let Some(l) = g.look() else {
                let at = match g {
                    Grade::Style(_) => "/grade",
                    Grade::With(_) => "/grade/style",
                };
                return Err(bad(at, "unknown grade style".into()).with_hint(
                    "Styles are film, warm, cold, vintage, noir, dream and blockbuster.",
                ));
            };
            for (field, v, low, high) in [
                ("exposure", l.exposure, -8.0, 8.0),
                ("contrast", l.contrast, 0.2, 4.0),
                ("saturation", l.saturation, 0.0, 4.0),
                ("warmth", l.warmth, -1.0, 1.0),
                ("tint", l.tint, -1.0, 1.0),
                ("vignette", l.vignette, 0.0, 1.0),
                ("grain", l.grain, 0.0, 1.0),
                ("sharpen", l.sharpen, 0.0, 1.0),
                ("fringe", l.fringe, 0.0, 1.0),
            ] {
                if v.is_some_and(|v| !(low..=high).contains(&v)) {
                    let m = format!("must be {low} to {high}");
                    return Err(bad(&format!("/grade/{field}"), m));
                }
            }
            for (field, c) in [("shadows", l.shadows), ("highlights", l.highlights)] {
                if c.is_some_and(|c| c.iter().any(|v| !(0.0..=1.0).contains(v))) {
                    let m = "must be 0 to 1 per colour".into();
                    return Err(bad(&format!("/grade/{field}"), m));
                }
            }
        }
        if let Some(g) = &self.glare {
            let Some(l) = g.look() else {
                let at = match g {
                    Glare::Style(_) => "/glare",
                    Glare::With(_) => "/glare/style",
                };
                return Err(bad(at, "unknown glare style".into())
                    .with_hint("Styles are star, flare and anamorphic."));
            };
            if l.rays.is_some_and(|v| v > 16) {
                return Err(bad("/glare/rays", "must be 0 to 16".into()));
            }
            for (field, v, low, high) in [
                ("length", l.length, 0.01, 3.0),
                ("turn_deg", l.turn_deg, -1e6, 1e6),
                ("spots", l.spots, 0.0, 4.0),
                ("strength", l.strength, 0.0, 10.0),
            ] {
                if v.is_some_and(|v| !(low..=high).contains(&v)) {
                    let m = format!("must be {low} to {high}");
                    return Err(bad(&format!("/glare/{field}"), m));
                }
            }
            if (l.color).is_some_and(|c| c.iter().any(|v| !(0.0..=1.0).contains(v))) {
                return Err(bad("/glare/color", "must be 0 to 1 per colour".into()));
            }
        }
        if let Some(d) = &self.drawn {
            let l = d.look();
            let own = |field: &str| match d {
                Drawn::Style(_) => "/drawn".to_owned(),
                Drawn::With(_) => format!("/drawn/{field}"),
            };
            if let Some(s) = l.style.as_deref() {
                if !["cartoon", "ink", "pencil"].contains(&s) {
                    let m = format!("unknown drawn style '{s}'");
                    return Err(
                        bad(&own("style"), m).with_hint("Styles are cartoon, ink and pencil.")
                    );
                }
            }
            if l.lines.is_some_and(|v| !(0.0..=32.0).contains(&v)) {
                return Err(bad("/drawn/lines", "must be 0 to 32 pixels".into()));
            }
            if (l.line_color).is_some_and(|c| c.iter().any(|v| !(0.0..=1.0).contains(v))) {
                return Err(bad("/drawn/line_color", "must be 0 to 1 per colour".into()));
            }
            if l.bands.is_some_and(|v| !(1..=8).contains(&v)) {
                return Err(bad("/drawn/bands", "must be 1 to 8".into()));
            }
        }
        if let Some(f) = &self.focus {
            let named = [f.node.is_some(), f.at.is_some(), f.distance.is_some()];
            if named.iter().filter(|n| **n).count() > 1 {
                let m = "node, at and distance all say what is sharp; send one".to_owned();
                return Err(bad("/focus", m));
            }
            if f.f_stop.is_some_and(|v| !(0.05..=128.0).contains(&v)) {
                let m = "must be 0.05 to 128".to_owned();
                return Err(bad("/focus/f_stop", m)
                    .with_hint("Small blurs more: 1.4 strong, 2.8, 8 little."));
            }
            if f.blades.is_some_and(|v| !(3..=12).contains(&v)) {
                return Err(bad("/focus/blades", "must be 3 to 12".into())
                    .with_hint("Leave blades out for round shapes."));
            }
            if f.turn_deg.is_some_and(|v| !v.is_finite() || v.abs() > 1e6) {
                return Err(bad("/focus/turn_deg", "must be a number of degrees".into()));
            }
            if f.squeeze.is_some_and(|v| !(0.25..=4.0).contains(&v)) {
                return Err(bad("/focus/squeeze", "must be 0.25 to 4".into()));
            }
            if f.distance.is_some_and(|v| !(1e-4..=1e9).contains(&v)) {
                return Err(bad("/focus/distance", "must be more than 0 metres".into()));
            }
            if f.at
                .is_some_and(|p| p.iter().any(|v| !v.is_finite() || v.abs() > 1e9))
            {
                return Err(bad("/focus/at", "must be a place within 1e9 m".into()));
            }
        }
        if let Some(h) = &self.hdri {
            if self.preset.is_some() {
                let m = "hdri and preset both say what surrounds the scene; send one".to_owned();
                return Err(bad("/hdri", m));
            }
            if h.path.is_empty() == h.color.is_none() {
                let m = "surroundings are a photo or one colour: give either path or color";
                return Err(bad("/hdri", m.to_owned()));
            }
            if let Some(c) = h.color {
                if c.iter().any(|c| !(0.0..=1000.0).contains(c)) || c == [0.0; 3] {
                    let m = "color must be 0 to 1000 for each part, and not black".to_owned();
                    let hint = "For no light from around use preset \"none\".";
                    return Err(bad("/hdri/color", m).with_hint(hint));
                }
            }
            if h.turn_deg.is_some_and(|v| !(-3600.0..=3600.0).contains(&v)) {
                let m = "turn_deg must be between -3600 and 3600".to_owned();
                return Err(bad("/hdri/turn_deg", m));
            }
            if h.lux.is_some_and(|v| !(0.01..=1e6).contains(&v)) {
                let m = "lux must be between 0.01 and 1000000".to_owned();
                return Err(bad("/hdri/lux", m));
            }
        }
        if let Some(e) = &self.exposure_ev100 {
            let keys = e.keys();
            if keys.is_empty() || keys.iter().any(|k| !(-10.0..=30.0).contains(&k.1)) {
                let m = "exposure_ev100 must be between -10 and 30, or keys [[frame, value], ...]";
                return Err(bad("/exposure_ev100", m.to_owned()));
            }
            if keys.len() > 1000 || keys.windows(2).any(|k| k[0].0 >= k[1].0) {
                let m = "the frames of exposure_ev100 must rise from key to key (up to 1000)";
                return Err(bad("/exposure_ev100", m.to_owned()));
            }
        }
        let outside = |b: [f64; 3]| b.iter().position(|c| !(0.0..=1.0).contains(c));
        if let Some(i) = self.background.and_then(outside) {
            let m = "background must be linear RGB with values from 0 to 1".to_owned();
            return Err(bad(&format!("/background/{i}"), m));
        }
        if let Some(i) = self.ground_color.and_then(outside) {
            let m = "ground_color must be linear RGB with values from 0 to 1".to_owned();
            return Err(bad(&format!("/ground_color/{i}"), m));
        }
        if let Some(s) = self.stereo {
            for (wrong, name, why) in [
                (self.panorama, "stereo", "does not go with panorama"),
                (
                    self.passes.is_some(),
                    "passes",
                    "do not go with stereo, which shows colours only",
                ),
                (self.labels.is_some(), "labels", "do not go with stereo"),
            ] {
                if wrong {
                    return Err(bad(&format!("/{name}"), format!("{name} {why}")));
                }
            }
            let s = s.look();
            for (v, name) in [(s.eyes, "eyes"), (s.distance, "distance")] {
                if v.is_some_and(|v| !(1e-6..=1e6).contains(&v)) {
                    let m = format!("{name} must be metres above 0");
                    return Err(bad(&format!("/stereo/{name}"), m));
                }
            }
        }
        if self.panorama {
            for (wrong, name, why) in [
                (
                    self.size.is_some_and(|[w, h]| h.checked_mul(2) != Some(w)),
                    "size",
                    "of a panorama is twice as wide as high, such as [2048,1024]",
                ),
                (
                    self.passes.is_some(),
                    "passes",
                    "do not go with panorama, which shows colours only",
                ),
                (self.focus.is_some(), "focus", "does not go with panorama"),
                (self.glare.is_some(), "glare", "does not go with panorama"),
                (self.drawn.is_some(), "drawn", "does not go with panorama"),
                (self.labels.is_some(), "labels", "do not go with panorama"),
            ] {
                if wrong {
                    return Err(bad(&format!("/{name}"), format!("{name} {why}")));
                }
            }
        }
        if self.transparent {
            let paper = self.drawn.as_ref().map(|d| d.look().style);
            let paper = paper.is_some_and(|s| matches!(s.as_deref(), Some("ink" | "pencil")));
            for (wrong, name, why) in [
                (
                    self.background.is_some(),
                    "background",
                    "is a colour behind everything",
                ),
                (
                    self.video.is_some(),
                    "video",
                    "cannot be see-through; use apng or gif",
                ),
                (paper, "drawn", "is on paper; with transparent use cartoon"),
            ] {
                if wrong {
                    return Err(bad(&format!("/{name}"), format!("{name} {why}")));
                }
            }
        }
        Ok(())
    }
}

/// A photo of real surroundings, all around (HDRI), or one even colour. Give `path` or `color`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Hdri {
    /// Panorama (.hdr or .exr, twice as wide as high) under the asset root. Free ones (CC0):
    /// polyhaven.com/hdris; 1k or 2k is enough.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// Instead of a photo: even light of this colour from everywhere, also seen behind everything
    /// and in reflections. Linear RGB, may be above 1; the same as colour times strength of the
    /// world in Blender (with `exposure_ev100` 9.15 it is as bright as there).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Turns the photo: 0 (default) has its middle straight ahead of a camera that looks along
    /// -Z, 90 to the right of it (+X).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_deg: Option<f64>,
    /// Light on level ground from all of the photo, in lux. Default 50000 if there is a sun in
    /// it, else 1000; for a `color` what it is in Blender. Exposure follows, so it only matters next to lamps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lux: Option<f64>,
    /// Default true: a sun (or one strong lamp) in the photo casts sharp shadows, as a
    /// directional light. False leaves it in the photo, which gives only soft light.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun: Option<bool>,
}

/// Frames of a moving picture, which plays at the scene's speed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GifRange {
    /// First frame, default 0.
    #[serde(default)]
    pub from: i64,
    /// Last frame. For a loop, stop one step before the frame that looks like the first.
    pub to: i64,
    /// Take every n-th frame: default 3 for a GIF or an animated PNG (10 pictures a second), 1 for a video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderRequest {
    /// One camera ID. Left out: the scene's only camera; in a scene without any, one that sees
    /// everything from the front, right and above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// Several camera IDs; each produces its own image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cameras: Option<Vec<String>>,
    /// Frames to render, default `[0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<Vec<i64>>,
    /// Make one moving picture (GIF) per camera instead of PNGs; replaces `frames`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gif: Option<GifRange>,
    /// Make one animated PNG per camera; replaces `frames`. In full colour and, with
    /// `transparent`, with soft edges: for stickers, web pages and slides. Larger than a video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apng: Option<GifRange>,
    /// Make one video (.mp4, AV1) per camera; replaces `frames`. Full colour and far smaller
    /// than a GIF. Sides are at least 16 pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<GifRange>,
    /// Everything around the camera in one picture (360 degrees, equirectangular), for viewers
    /// that let you look around and for VR: twice as
    /// wide as high, default `[2048,1024]`. The way the camera looks, at eye level, is in the
    /// middle. Also as `gif`, `apng` or `video`. Takes six renders; shows colours only, and has
    /// no `focus`, `drawn` or vignette.
    #[serde(default)]
    pub panorama: bool,
    /// A picture in depth for both eyes: `"red_cyan"` for coloured glasses, `"side_by_side"` for
    /// headsets and phone viewers, or an object with `mode`, `eyes` and `distance`. `size` is that
    /// of one eye. Also as `gif`, `apng` or `video`. Takes two renders; shows colours only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stereo: Option<Stereo>,
    /// Width and height in pixels, default `[512,512]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// Lighting preset: `studio` (default; built-in environment with soft boxes), `sky` (a
    /// clear sky around the scene's sun: blue by day, orange when the sun is low; seen behind
    /// everything, in reflections and as light; see `light.sun`),
    /// `flat` (uniform grey surround) or `none` (scene lights only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// A photo of real surroundings (HDRI): lights the scene, shows behind it and in
    /// reflections. Replaces `preset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdri: Option<Hdri>,
    /// Clouds in the sky (`preset: "sky"`, taken when no preset is named): `0.4`, or an object with
    /// `kind` (`heaps`, `wisps`), `cover`, `height` and `seed`. Seen behind everything, in
    /// reflections and as light. With `cover` near 1 they hide the sun, and there are hardly any
    /// shadows; with less they leave it free, unless `shadows` has them shade the land. `wind`
    /// lets them drift.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clouds: Option<Clouds>,
    /// Air that is not quite clear, so that far things pale and turn blue, and pictures get
    /// depth: metres one can see (`3000`), or an object with `visibility`, `top` (ground fog)
    /// and `color`. For mountains, streets in the morning, fog, water that is not clear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haze: Option<Haze>,
    /// Camera exposure as EV100. Default: chosen from the strongest light so a white
    /// surface facing it is near full brightness; indoors by day it is measured, and follows a
    /// camera that moves. The value used is reported in `render.exposure_ev100`; pass it back to
    /// match exposure across requests, or keys to change it in a clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_ev100: Option<Exposure>,
    /// `standard` (default): 4x MSAA, 3x3 shadow filter; the speed the benchmarks report.
    /// `high`: also 2x2 supersampling (16 samples per pixel on edges) and a soft 16-tap
    /// shadow filter, for final images; costs about 4x the pixel work. Stats
    /// (`projected_bounds`, `visible_pixels`) are identical at either quality.
    /// `final`: every pixel made of whole light paths, as Blender's Cycles does, for the last
    /// picture of a scene: true soft shadows, reflections in reflections, light through rooms
    /// and a real lens for `focus`. Tens of seconds to minutes a picture without a fast
    /// processor; see `samples`.
    /// `draft`: a quick look at shapes, colours and textures with one soft shadow, made without
    /// a graphics driver in hundredths of a second, also with `--no-gpu`. It follows the
    /// strongest sun only, not lamps, exposure, photos around or mirrors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Light paths for each pixel with `quality: "final"`, 4 to 4096, default 64: more takes
    /// longer and shows finer shadows and reflections. What noise is left is taken out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples: Option<u32>,
    /// `aces` (default): filmic, rolls off and desaturates bright colours. `neutral`
    /// (Khronos PBR Neutral): keeps base colours as set, for product and colour-critical images.
    /// `agx`: Blender's default view transform since 4.0, photographic; matches Blender renders.
    /// `standard`: no curve; colours exactly as they are, cut off at white (Blender's Standard).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tonemap: Option<String>,
    /// Colour behind everything, linear RGB 0..1, shown as set whatever the exposure and tone
    /// mapper; `ground` fades into it. Default dark grey `[0.045, 0.05, 0.06]`, or the sky with `preset: "sky"`. It gives no
    /// light and is not seen in reflections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<[f64; 3]>,
    /// Nothing behind the objects: a PNG with alpha, to lay over web pages, slides or other
    /// pictures. Soft edges, glass, smoke and glow are as see-through as they should be; with
    /// `ground: true` only the shadows of the floor are left. The sky or photo still gives light.
    /// Renders everything twice.
    #[serde(default)]
    pub transparent: bool,
    /// Draw a matte floor at y = 0 (or under the lowest object) that receives shadows and
    /// fades into the background, so objects read as standing on something. Not counted
    /// as an object. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<bool>,
    /// Colour of that floor, and of the earth below the horizon of `preset: "sky"`, linear RGB
    /// 0..1: grass `[0.1, 0.16, 0.05]`, sea `[0.02, 0.08, 0.12]`, a pale blue
    /// `[0.6, 0.75, 0.9]` for things that float in the sky. Default grey.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_color: Option<[f64; 3]>,
    /// Ambient occlusion: darkens creases, inside corners and the floor where objects touch
    /// it (contact shadows). A cheap stand-in for `bounce`, which does this by itself: default
    /// on with `quality: "high"` and `bounce: false`, off otherwise. Changes only the colour
    /// pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ao: Option<bool>,
    /// Scene reflections: metal and glossy objects reflect the other objects and the floor,
    /// not just the studio environment, found by tracing rays from every pixel. Default on
    /// with `quality: "high"`, off otherwise. Glass (`transmission`) is always traced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflections: Option<bool>,
    /// Bounced light: rays through the whole scene find the light that reaches surfaces by way
    /// of others (a red wall tints a white floor; one lamp fills a room), with shadows, from
    /// on and off screen. Emissive materials light the scene too, and the environment only
    /// lights what it can reach, so rooms need no fill lamps. Default on with `quality: "high"`, off otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounce: Option<bool>,
    /// Glow: a soft halo around bright emissive materials (flames, bulbs, neon, screens), as
    /// a camera or the eye sees them. Default on with `quality: "high"`, off otherwise.
    /// Changes only the colour pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow: Option<bool>,
    /// What very bright things (the sun in the sky, lamps, neon, flames; with `quality: "final"`
    /// glints too) do in a lens: `"star"` rays, a `"flare"` of coloured spots, a long
    /// `"anamorphic"` streak, or an object with `style`, `rays`, `length`, `turn_deg`, `spots`,
    /// `color` and `strength`. Changes only the colour pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glare: Option<Glare>,
    /// Depth of field: what is nearer or farther than the focus is blurred, as through a real
    /// lens. `{"node":"cup"}`, `{"at":[0,1,0]}`, `{"distance":2}` or `{}` (what the camera
    /// aims at), with `f_stop`, and `blades` for the shape of blurred lamps. Changes only the
    /// colour pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<Focus>,
    /// Motion blur: what moves smears over this share of a frame, as on film: 0.5 is a film
    /// camera's, 1 twice as much, at most 4. Default 0, none. Changes only the colour pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_blur: Option<f64>,
    /// Looks drawn instead of photographed: `"cartoon"`, `"ink"`, `"pencil"`, or an object with
    /// `style`, `lines` (width in pixels), `line_color` and `bands`. Changes only the colour
    /// pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<Drawn>,
    /// Colours of the finished picture: `"film"`, `"warm"`, `"cold"`, `"vintage"`, `"noir"`,
    /// `"dream"`, `"blockbuster"`, or an object with `style`, `exposure`, `contrast`,
    /// `saturation`, `warmth`, `tint`, `shadows`, `highlights`, `vignette`, `grain`, `sharpen`
    /// and `fringe`. Changes only the colour pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// Words on cards that point at things, for diagrams and lessons:
    /// `[{"text": "Piston", "node": "piston"}, {"text": "Spark plug", "node": "head", "at": [0, 0.2, 0]}]`,
    /// or `{"items": [...], "size": 0.03, "card": [0.02, 0.05, 0.1]}`. They find their own places
    /// beside the things. Only on the colour pass, and in no exported file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Labels>,
    /// `color`, `object_id`, `depth`, and what the surfaces are like without light: `base_color`,
    /// `normal` (which way they face, along the world's axes: 0.5 is 0, 1 is +) and `surface` (red
    /// occlusion, green roughness, blue metalness). With `quality: "final"` also `exr`: one OpenEXR
    /// file for film programs (Nuke, Fusion, Blender) with the light as it is, before tone mapping,
    /// layers `albedo`, `normal`, `depth` and `noisy`, and Cryptomatte masks of every object, whole
    /// thing and material. Default `["color"]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<Vec<String>>,
    /// Include the PNG bytes as base64 in the response (small previews only).
    #[serde(default)]
    pub inline: bool,
    /// Optional file name prefix under the output root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Several shots, one after the other, as one video (.mp4) with sound. Every shot looks through
/// a camera at a range of the scene's frames; shots may show the same frames from different
/// sides, or jump in time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FilmRequest {
    /// In the order they are seen; together at most 5 minutes.
    pub shots: Vec<Shot>,
    /// Noises, music and sound files. Without any the film is silent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sound: Vec<Sound>,
    /// Width and height in pixels, default the scene's, else `[640,360]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// How every shot looks (`preset`, `quality`, `tonemap`, `motion_blur`...), as in
    /// `render.settings`, which fills in the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<RenderSettings>,
    /// A quick look before the real one: half the size, every third picture held for three, and
    /// `quality: "standard"` without bounced light or motion blur, whatever the looks say.
    /// Lengths, cuts, titles and sound are the real ones.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
    /// Also give the sound by itself, as a `.wav`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wav: bool,
    /// Include the bytes as base64 in the response.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inline: bool,
    /// File name under the output root, e.g. `story` or `story.mp4`. One picture of every shot,
    /// side by side, is written next to it as `story_shots.png`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// One piece of a film without a cut in it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    /// Default the scene's camera (`render.settings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// First frame of the scene, default 0.
    #[serde(default)]
    pub from: i64,
    /// Last frame, shown too. Left out: a still picture of `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// How long it lasts. Default as long as its frames take; more is slow motion, less is
    /// time lapse. Stills last 3 seconds unless told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// Instead of the scene, this colour all over (linear RGB 0..1), for a title or the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Seconds in which the shot before melts into this one; the two overlap. Default 0, a cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dissolve: Option<f64>,
    /// Seconds in which it comes out of black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<f64>,
    /// Seconds in which it goes to black at its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<f64>,
    /// Words over the picture: titles, names, subtitles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub titles: Vec<FilmTitle>,
    /// Laid over the picture, under the titles: a logo, a picture in the picture, a person cut out
    /// of a green screen; as in `compose`. Their `from`, `to` and `keys` count the frames of the
    /// film from the start of the shot; layers with a `camera` show the scene as the shot does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
    /// How this shot looks, where it differs from the film's `look`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<RenderSettings>,
}

/// Pictures laid over one another as one picture, GIF or video: views of the scene, picture
/// files, words, colours. For posters, covers, thumbnails, slides, things put into a photo,
/// words behind someone, one thing in colour in a grey picture, green screens.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ComposeRequest {
    /// Width and height in pixels. Default the scene's, else `[1280,720]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// From the back to the front, at most 64. What none of them covers is see-through (black in a
    /// video).
    pub layers: Vec<Layer>,
    /// Frames to make, default `[0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<Vec<i64>>,
    /// One moving picture (GIF) instead; replaces `frames`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gif: Option<GifRange>,
    /// One animated PNG instead, in full colour and with soft edges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apng: Option<GifRange>,
    /// One video (.mp4) instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<GifRange>,
    /// Colours of the whole, as in `render`: `"film"`, `{"vignette": 0.4}`...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// Include the bytes as base64 in the response.
    #[serde(default)]
    pub inline: bool,
    /// File name prefix under the output root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// One layer. It shows one of: the scene (`camera`), a picture (`picture`, `texture`), words
/// (`text`), a `gradient`, a plain `color`.
///
/// Places and sizes are shares of the whole picture: `at: [0.5, 0.5]` is its middle, `[0, 0]` its
/// top left corner, `wide: 1` its whole width.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    /// The scene through this camera, rendered in just the size of the layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// How the scene looks here (`preset`, `quality`, `grade`, `drawn`...), as in
    /// `render.settings`, which fills in the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<RenderSettings>,
    /// With `camera`: nothing behind the objects; with `ground` in the look, their shadows on
    /// what is below. To put things into a photo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transparent: bool,
    /// With `transparent` and `ground`: how the shadows on the ground look, to match those that
    /// are in the photo or film already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_shadow: Option<GroundShadow>,
    /// With `camera`: these nodes and what is below them, cut out of the picture:
    /// `["car", "wheel_*"]`. Once more over words, they stand in front of the words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Names>,
    /// With `camera`: the picture without the places where these nodes are seen. With
    /// `transparent` they hide what is behind them without being seen: a box that stands where a
    /// wall or a lamp post is in the photo or film. On new things their shadows fall, on the
    /// ground they do not: there the photo has them already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub without: Option<Names>,
    /// With `camera`: always this frame of the scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    /// A file under the asset root: PNG, JPEG, TGA, BMP, SVG. GIFs and animated PNGs move, and so
    /// do videos (.mp4, .mov, .webm, .mkv, .avi; the program `ffmpeg` reads them), which play from
    /// the layer's `from` on and stay at their last picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// With a video as `picture`: the second in it at which to start, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// A texture of the scene, by its ID; moving ones move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// Words; `\n` starts a new line, long lines are broken to fit `wide` (default 0.9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Height of a capital letter as a share of the picture's height, default 0.1. Words that
    /// do not fit get smaller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letters: Option<f64>,
    /// `left`, `center` (default) or `right`: how lines of text line up, and which part of the
    /// words is at `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    /// A TrueType or OpenType font file under the asset root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Lines of `text` are never broken: words too long for `wide` get smaller instead.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub one_line: bool,
    /// Distance of the lines of `text`, 1 (default) as the font has it: 0.7 is close.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
    /// `at` is then on the line on which the first line of `text` stands, not in the middle of the
    /// words: so words beside each other stand on one line, and do not jump when they change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub baseline: bool,
    /// Several layers as one, to move, fade, mask or turn them together: a picture of its own
    /// (all of it, or as large as `wide` and `high` say) in which their shares count, so that what
    /// sticks out of it is cut off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
    /// Colour of the words (default white), or of the whole layer: linear RGB 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Colours that run into one another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient: Option<Gradient>,
    /// Where the middle of the layer is, default `[0.5,0.5]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    /// Width as a share of the picture's. With `wide` or `high` alone the other follows from the
    /// layer's own shape; without both it covers everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wide: Option<f64>,
    /// Height as a share of the picture's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
    /// How a picture of another shape fills `wide` and `high`: `cover` (default; what sticks out
    /// is cut off), `contain` (all of it is seen) or `stretch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
    /// Shares cut off its left, top, right and bottom, before it is placed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f64; 4]>,
    /// Times its size, about its middle. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Degrees, clockwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<f64>,
    /// Left and right swapped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mirror: bool,
    /// 0 to 1, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// How it mixes with what is below, default `normal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<Blend>,
    /// Takes one colour out, as of a green screen or a white background: `true` (the colour at
    /// the picture's rim), or an object with `color`, `strength` and `spill`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Key>,
    /// Round corners: this share of its shorter side, 0 to 0.5 (a square becomes a circle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<f64>,
    /// Shows only a part, with soft or hard edges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<Mask>,
    /// Out of focus: a share of the picture's height, 0 to 0.2. 0.01 is a little. The edges of
    /// photos and views without holes stay sharp; `mask: {"soft": 0.2}` softens them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur: Option<f64>,
    /// Colours of this layer, as in `render`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// A line around it, following its shape, as on stickers and thumbnails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<Outline>,
    /// A soft shadow on what is below: `true`, or an object with `by`, `blur`, `color` and
    /// `opacity`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<LayerShadow>,
    /// First and last frame at which it is seen. Default always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// Frames in which it fades in after `from` and out before `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<i64>,
    /// Lets it move: `[{"frame": 0, "at": [-0.2, 0.5]}, {"frame": 20, "at": [0.3, 0.5]}]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<LayerKey>,
    /// How it gets from key to key, default `ease_in_out`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
}

/// Shadows that things put into a photo throw on its ground.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroundShadow {
    /// 0 is none, 1 (default) as computed, 2 much darker, up to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// Linear RGB 0..1, default black: shadows under a blue sky are a little blue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
}

/// Where a layer is at a frame. What a key leaves out goes on from the keys that have it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerKey {
    pub frame: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// How it gets here from the key before, instead of the layer's `ease`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Cover,
    Contain,
    Stretch,
}

/// As in other picture programs: `multiply` and `darken` make darker, `screen`, `add` and
/// `lighten` brighter (fire, light and smoke on black), `overlay`, `soft_light` and `hard_light`
/// add contrast (textures), `color` keeps only the light and dark of what is below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    Normal,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
    HardLight,
    Darken,
    Lighten,
    Add,
    Difference,
    Color,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Gradient {
    /// 2 to 8 colours at even distances: linear RGB 0..1, or RGBA to fade out: `[0,0,0,0]`.
    pub colors: Vec<Vec<f64>>,
    /// Degrees: 0 (default) runs from top to bottom, 90 from left to right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// From the middle outwards instead.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub round: bool,
}

/// The colour that is taken out of a picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Key {
    On(bool),
    With(KeyLook),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyLook {
    /// Linear RGB 0..1. Default: the colour at the picture's rim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// 0 to 1, default 0.5. More takes shades of it out too, less keeps more of the subject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// Takes the light that a coloured screen throws on the subject off again, 0 to 1 (default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spill: Option<f64>,
}

/// Which part of a layer is seen: one of `picture`, `texture`, `layers`, `gradient` and `oval`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Mask {
    /// A file under the asset root, stretched over the layer: seen where it is white (or, if parts
    /// of it are see-through, where it is not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// The same with a texture of the scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// Seen where these layers are, in shares of this one: `[{"text": "SEA", "letters": 0.7}]`
    /// over a film shows it inside the letters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
    /// Seen where it is white: `{"colors": [[0,0,0],[1,1,1]]}` fades it in downwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient: Option<Gradient>,
    /// The oval that just fits into the layer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oval: bool,
    /// Softer edges: a share of the layer's shorter side, 0 to 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft: Option<f64>,
    /// Shows the other part.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Outline {
    /// A share of the picture's height, up to 0.1. Default 0.008.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Linear RGB 0..1, default white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum LayerShadow {
    On(bool),
    With(ShadowLook),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShadowLook {
    /// To the right and down, as shares of the picture's height. Default `[0.006,0.012]`; `[0,0]`
    /// with a bright colour is a glow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<[f64; 2]>,
    /// How soft, as a share of the picture's height, 0 to 0.2. Default 0.02.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur: Option<f64>,
    /// Linear RGB 0..1, default black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// 0 to 1, default 0.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
}

/// Words over a shot, with a soft shadow so that they can be read on anything.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FilmTitle {
    /// `\n` starts a new line; long lines are broken by themselves.
    pub text: String,
    /// `middle` (default), `top` or `bottom` (subtitles).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// Anywhere instead: shares of the picture from its left and top edge, `[0.07, 0.8]`. The
    /// words begin there with `align: "left"`, are around it with `center` and end there with
    /// `right`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    /// `left`, `center` (default) or `right`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    /// Height of a capital letter as a share of the picture's height: default 0.1, at the top or
    /// bottom 0.045.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Linear RGB 0..1, default white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Seconds into the shot at which it appears, default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<f64>,
    /// Seconds into the shot at which it is gone, default the shot's end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<f64>,
    /// Seconds it takes to come and to go, default 0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<f64>,
}

/// One sound of a film. What is heard: one of `make`, `tune`, `say` and `file`. When: `at`, `frame`,
/// or `hits` (each time something lands); by default from the start.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Sound {
    /// A noise made from scratch. Once: `step`, `thud`, `knock` (wood), `clang` (metal), `glass`,
    /// `crash` (stones, bricks), `pop`, `click`, `beep`, `bell`, `whoosh`, `splash`, `boom`. Going
    /// on: `wind`, `rain`, `fire`, `water`, `engine`, `night` (crickets), `birds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub make: Option<String>,
    /// Music as notes: `"C4 E4 G4:2 - A3+C4+E4:4"`: note and octave (C4 is middle C, `F#3`,
    /// `Bb4`), beats after a colon (default 1), `-` a rest, `+` a chord, `|` ignored; drums:
    /// `kick snare hat tom clap`. Several voices are several sounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tune: Option<String>,
    /// For a tune: `piano` (default), `guitar`, `strings`, `pad`, `flute`, `organ`, `bass`,
    /// `bells`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument: Option<String>,
    /// For a tune: beats a minute, default 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    /// Words said by a made voice, in time with `character.speak` of the same text. It sounds like
    /// a machine from the 1980s: good for robots and to try things out; for people give a
    /// recording as `file`. `seconds` sets its pace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub say: Option<String>,
    /// For `say`: `man` (default), `woman`, `child`, `deep` or `robot`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// A sound file (.wav, .mp3 or .ogg) under the asset root, or a video, whose sound it is
    /// (.mp4, .mov...; the program `ffmpeg` reads it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Seconds of the file to leave out at its start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<f64>,
    /// Plays a tune or file over and over.
    #[serde(default, rename = "loop", skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
    /// Start in seconds: of the film, or with `shot` of that shot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    /// Belongs to this shot (0 is the first): starts with it, and a sound that goes on ends with
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot: Option<usize>,
    /// Starts when this frame of the scene is seen (in the first shot that shows it, or in
    /// `shot`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    /// Plays each time one of these nodes lands or hits something in a shot, found from how it
    /// moves; harder hits are louder. `brick*` stands for all that start so. For footsteps name
    /// the foot joints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hits: Vec<String>,
    /// Longest it lasts. A sound that goes on and has none lasts to the end of the film (or of
    /// its `shot`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// 1 (default) is as made; 0.5 half as loud; at most 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    /// Seconds in which it comes up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<f64>,
    /// Seconds in which it dies away at its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<f64>,
    /// -1 left to 1 right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    /// Plays faster and higher (2 is an octave up) or slower and lower (0.5), 0.25 to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f64>,
    /// Comes from this node: from its side of the picture, and quieter the farther it is from
    /// the camera (as loud as given up to 4 m, half at 8 m). Sounds of `hits` do so by
    /// themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
}

/// What a film turned out to be.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FilmReport {
    pub seconds: f64,
    pub pictures: usize,
    pub shots: Vec<FilmShot>,
    /// Seconds at which the sounds start, in the order they were given; for `hits` every one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sounds: Vec<Vec<f64>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FilmShot {
    /// Seconds into the film.
    pub start: f64,
    pub seconds: f64,
    /// How loud it is: about -20 is normal, below -50 hardly heard. Left out if silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_db: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Glb,
    /// Binary FBX 7.4, in centimetres.
    Fbx,
    /// Blender's own file: opens there by a double click, with materials as nodes, rigs, lights,
    /// cameras and everything that moves.
    Blend,
    /// USD in one file with its textures.
    Usdz,
    /// USD as text; textures are written beside it.
    Usda,
    /// For 3D printers: shape only, in millimetres, Z up, standing on the plate.
    Stl,
    /// For 3D printers, with the colours of the materials; otherwise as `stl`.
    #[serde(rename = "3mf")]
    ThreeMf,
    /// Shape, materials (`.mtl` beside it) and pictures of one moment, in metres, Y up.
    Obj,
    /// Shape and point colours of one moment, in metres, Y up.
    Ply,
    /// For engineers' programs (CAD) and machine shops: solids in millimetres, Z up, each where it
    /// stands, with its name and colour. Round parts are true cylinders, cones, balls and rings.
    #[serde(alias = "stp")]
    Step,
    /// A measured drawing for a workshop, as an SVG: views from the front, above, the right and
    /// aslant with hidden lines dashed, all sizes in millimetres, holes and roundings named.
    #[serde(alias = "blueprint")]
    Drawing,
    /// The same as DXF in life size, with true circles: for laser cutters, routers and CAD.
    Dxf,
    /// How a mesh's textures lie on it, as a drawing to paint over, or to print, cut out and
    /// fold: a 1000 x 1000 picture with one named group for each part, dashed where it folds.
    Svg,
    /// One web page with everything in it: anyone opens it in a browser, also on a phone and
    /// without a network, turns it, comes closer, plays the movement and picks a camera.
    #[serde(alias = "web", alias = "webpage")]
    Html,
}

/// A 3D printer by its name, or what it is like.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Printer {
    /// `bambu_a1_mini`, `bambu_a1`, `bambu_p1s`, `bambu_x1c`, `prusa_mini`, `prusa_mk4s`,
    /// `prusa_core_one`, `prusa_xl`, `ender_3`, `creality_k1`, `creality_k2_plus`, `voron_350`,
    /// `elegoo_mars_5_ultra`, `elegoo_saturn_4_ultra`, `formlabs_form_4` or `formlabs_fuse_1`.
    Name(String),
    Of(PrinterOptions),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrinterOptions {
    /// One of the known ones; what else is said here goes before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Default `plastic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<PrintProcess>,
    /// Width, depth and height it can print. Default 220 x 220 x 250.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_mm: Option<[f64; 3]>,
    /// Plastic: default 0.4. Walls need two lines of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nozzle_mm: Option<f64>,
    /// The thinnest wall that is good enough. Default: twice the nozzle; resin 0.5, powder 0.7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_mm: Option<f64>,
    /// Lay it on the plate so that the least hangs over, where that helps.
    #[serde(default)]
    pub turn: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrintProcess {
    /// Melted thread, layer on layer (FDM).
    Plastic,
    /// Liquid hardened by light (SLA, MSLA).
    Resin,
    /// Powder melted by a laser (SLS): needs no supports.
    Powder,
}

/// What a measured drawing shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingOptions {
    /// Default: all four. One alone, `["top"]`, for a flat part to be cut by a laser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub views: Option<Vec<DrawingView>>,
    /// Dashed lines for what is behind. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// Sizes, and names of holes and roundings. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizes: Option<bool>,
    /// Default a3, lying. The scale is the largest usual one that fits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper: Option<Paper>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrawingView {
    /// From +Z.
    Front,
    /// From above.
    Top,
    /// From +X.
    Right,
    /// Aslant from the front, right and above, without hidden lines.
    Iso,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Paper {
    A4,
    A3,
    A2,
    A1,
}

/// How a web page looks and starts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebPage {
    /// What the browser's tab says. Default: the file's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The camera it starts from. Default: that of `render.settings`, or the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// `studio` or `sky`: the light all around. Default: that of `render.settings`, or `sky`
    /// where the sun shines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// One colour behind everything, linear RGB 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<[f64; 3]>,
    /// Shadows on the ground under everything. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<bool>,
    /// Turn slowly until someone touches it, to show one thing from all sides.
    #[serde(default)]
    pub spin: bool,
}

/// A stretch of the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Clip {
    /// First and last frame.
    Frames([f64; 2]),
    Of(ClipOf),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipOf {
    pub from: f64,
    pub to: f64,
    /// Only the motion of these nodes and those below them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportRequest {
    pub format: ExportFormat,
    /// Include the animation. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation: Option<bool>,
    /// glb, html: animations with names, for games that start each by itself:
    /// `{"idle": [0, 120], "open": {"from": 130, "to": 160, "nodes": ["chest"]}}`, in frames.
    /// Without it there is one, `default`, with everything.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub clips: std::collections::BTreeMap<String, Clip>,
    /// File path relative to the output root; a name without an ending gets that of its format.
    /// Without it the artifact is kept in memory only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Include the bytes as base64 in the response.
    #[serde(default)]
    pub inline: bool,
    /// stl, 3mf, step, drawing, dxf, obj, ply: the moment to write. Default: the pose without keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<f64>,
    /// Only these nodes and what is below them, without lights and cameras.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<String>>,
    /// svg: the mesh to draw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<String>,
    /// stl, 3mf, step, drawing, dxf, obj, ply: the longest side in millimetres; svg: how wide the drawing is.
    /// Default: life size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_mm: Option<f64>,
    /// stl, 3mf, step, drawing, dxf, obj, ply: join everything into one closed body that can be printed: overlaps
    /// go, sheets (cloth, hair, leaves) become thin walls, hollows are filled. Parts that are
    /// closed already keep their exact shape and size.
    #[serde(default)]
    pub solid: bool,
    /// With `solid`: build it anew of cells, so many along the longest side, 16 to 500. Default
    /// 200 where some part is not closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
    /// GLB only: also produce the bridge sidecar (JSON) as a second artifact, written next to
    /// `path` as `<stem>.sidecar.json`.
    #[serde(default)]
    pub sidecar: bool,
    /// stl, 3mf: look whether this printer can make it. The answer's `shape.print` has what will
    /// go wrong: too big, thin walls, overhangs, parts that begin in the air, a small foot,
    /// closed hollows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer: Option<Printer>,
    /// drawing, dxf: which views, and on what paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing: Option<DrawingOptions>,
    /// html: how the page looks and starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<WebPage>,
    /// glb, fbx, blend, usd: ready for a game engine, with lighter copies for far away and simple
    /// shapes to collide with, named as it expects: `"unity"`, `"unreal"`, `"godot"`, `"other"`, or an
    /// object with `engine`, `lods` and `collision`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<Game>,
    /// glb, html: find the light on everything that stands still (sun, sky, lamps and light that
    /// bounces, as at `quality: "final"`) and keep it in pictures on the surfaces. The file then
    /// looks lit like that in any viewer and on any phone. `true`, or an object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baked_light: Option<BakedLight>,
}

/// Whether light is baked, or how.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum BakedLight {
    On(bool),
    How(BakeLight),
}

impl BakedLight {
    pub fn how(&self) -> Option<BakeLight> {
        match self {
            BakedLight::On(on) => on.then(BakeLight::default),
            BakedLight::How(h) => Some(h.clone()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BakeLight {
    /// Texels along each side of a picture, 256 to 4096. Default 2048.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// How many pictures at most, 1 to 8. Default 4; small scenes need only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maps: Option<u32>,
    /// Light paths for each place, 4 to 1024. Default 24; more make it cleaner and take longer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples: Option<u32>,
    /// The moment whose light it is. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<f64>,
    /// The light all around, as in a render: `sky`, `studio` or `none`. Default: that of
    /// `render.settings` or of `page`, or `sky` where the sun shines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
}

/// The game engine a file is for, or an object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Game {
    Engine(GameEngine),
    Files(GameFiles),
}

impl Game {
    pub fn files(&self) -> GameFiles {
        match self {
            Game::Engine(engine) => GameFiles {
                engine: *engine,
                ..Default::default()
            },
            Game::Files(f) => f.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GameEngine {
    /// Copies `door_LOD0`, `door_LOD1`, which Unity makes an LOD Group of; shapes `door_collider0`.
    Unity,
    /// Shapes `UCX_door_00`, which Unreal takes as the collision of `door`.
    Unreal,
    /// Shapes `door_solid0-convcolonly`, which Godot makes into static bodies.
    Godot,
    /// As for Unity.
    #[default]
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GameFiles {
    #[serde(default)]
    pub engine: GameEngine,
    /// Lighter copies as shares of the triangles, falling. Default `[0.5, 0.2, 0.07]`; none for
    /// Unreal and Godot, which make their own. `[]` for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lods: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision: Option<Collision>,
    /// Another kind for some nodes and all below them: `{"floor":"mesh","leaf*":"none"}`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub collision_of: std::collections::BTreeMap<String, Collision>,
}

/// What things collide with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Collision {
    /// Up to 16 rounded-out pieces a mesh: one passes between the legs of a table. Land stays as
    /// it lies, lighter. The default.
    #[default]
    Pieces,
    /// One shape around each mesh.
    Hull,
    /// One box around each mesh.
    Box,
    /// The mesh itself, with at most 1000 triangles: for ground, rooms and roads that stand still.
    Mesh,
    None,
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Response {
    pub ok: bool,
    pub scene: String,
    /// Current revision after this request.
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Hash of the authoring state (excludes the revision number).
    pub scene_hash: String,
    #[serde(default)]
    pub created: Vec<String>,
    #[serde(default)]
    pub updated: Vec<String>,
    #[serde(default)]
    pub deleted: Vec<String>,
    #[serde(default)]
    pub outputs: Vec<OutputResult>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Facts to go on with, such as the frames of each step of a `character.move`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
    /// Server-side wall time for this request in milliseconds.
    pub elapsed_ms: f64,
}

/// Structured error. `code` is stable and machine-readable; `hint` says how to fix it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorInfo {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_index: Option<usize>,
    /// JSON pointer into the request, e.g. `/ops/2/mesh`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Close matches for an unknown ID.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<String>,
    /// For `REVISION_CONFLICT`: the revision the request must be based on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_revision: Option<u64>,
    /// Constraint IDs involved in the error, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<String>,
    /// For `CONSTRAINT_CYCLE`: the closed loop of IDs, e.g. `["a","b","a"]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cycle: Vec<String>,
    /// The frame that failed, for errors while evaluating an animated pose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<f64>,
    /// World axes involved, lowercase in xyz order, e.g. `"xz"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidJson,
    InvalidRequest,
    UnsupportedVersion,
    InvalidOp,
    DuplicateId,
    UnknownId,
    UnknownMesh,
    UnknownMaterial,
    UnknownNode,
    UnknownCamera,
    UnknownTexture,
    /// A selector names a face tag the mesh does not have.
    UnknownTag,
    /// A selector matched nothing.
    EmptySelection,
    /// The geometry is outside what the operation supports (e.g. an open mesh in a boolean).
    UnsupportedGeometry,
    /// The operation would produce an empty mesh.
    EmptyResult,
    WrongKind,
    ParentCycle,
    HasChildren,
    InvalidValue,
    InvalidDimension,
    RevisionConflict,
    RequestIdReused,
    NothingToUndo,
    NothingToRedo,
    HistoryNotAlone,
    PathNotAllowed,
    GpuUnavailable,
    NotImplemented,
    /// The object is used by another (e.g. a joint of a skin, or a node a constraint
    /// names) and cannot be removed.
    InUse,
    /// `constraint.delete` names no constraint.
    UnknownConstraint,
    /// Two constraints drive the same axis of the same node.
    ConstraintConflict,
    /// Constraints (with parenting) form a loop of dependencies.
    ConstraintCycle,
    /// A constraint needs a bounding box and the node has no mesh to measure.
    ConstraintBounds,
    /// A case constraints do not support yet (e.g. a skinned node).
    ConstraintUnsupported,
    /// The constraint cannot be met (e.g. the node would not be over the target).
    ConstraintUnreachable,
    /// A parent transform cannot be inverted (zero or degenerate scale).
    ConstraintSingular,
    /// The solve produced non-finite values or failed its own verification.
    ConstraintResidual,
    /// Baking constrained motion into an export would exceed its sample budget.
    ConstraintBakeLimit,
    Io,
    Internal,
}

impl ErrorInfo {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            op_index: None,
            path: None,
            id: None,
            hint: None,
            candidates: Vec::new(),
            current_revision: None,
            constraints: Vec::new(),
            cycle: Vec::new(),
            frame: None,
            axes: None,
        }
    }

    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

/// Result of one output. Exactly one of the payload fields is set when `ok`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OutputResult {
    pub ok: bool,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspect: Option<InspectReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckReport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<ArtifactRef>,
    /// For renders: what the renderer did and reused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<RenderStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film: Option<FilmReport>,
    /// For stl, 3mf, step, drawing, dxf, obj and ply files: what is in them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<ShapeReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShapeReport {
    /// Width, height and depth as the scene stands, in millimetres.
    pub size_mm: [f64; 3],
    pub triangles: usize,
    /// Every mesh is closed, as slicers want it.
    pub closed: bool,
    /// How much a closed body holds; several bodies are added up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_cm3: Option<f64>,
    /// step, drawing, dxf: how many faces of each kind there are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surfaces: Option<SurfaceCount>,
    /// step, drawing, dxf: round holes, those alike together.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Hole>,
    /// drawing, dxf: how large it is on paper, as `1:2`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<String>,
    /// With `printer`: what will go wrong.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print: Option<PrintReport>,
}

/// How a print will go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PrintReport {
    /// Nothing was found.
    pub ok: bool,
    pub printer: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<PrintIssue>,
    /// Part of the surface that looks down too steeply, short bridges included.
    pub overhang_percent: f64,
    /// The thinnest wall found at some 20,000 places.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinnest_mm: Option<f64>,
    /// How much of it lies on the plate.
    pub on_plate_mm2: f64,
    /// What it weighs if it is filled: PLA, usual resin or nylon.
    pub solid_g: f64,
    /// With `turn`: the direction of the scene that is up in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turned: Option<[f64; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PrintIssue {
    pub code: PrintIssueCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Where it is worst, in the scene, in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PrintIssueCode {
    TooBig,
    ThinWall,
    Overhang,
    StartsInAir,
    SmallFoot,
    Trapped,
}

/// Round holes of one kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hole {
    pub diameter_mm: f64,
    /// Left out where they go through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_mm: Option<f64>,
    /// Width of the cone at the top, for sunk screws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sink_mm: Option<f64>,
    /// The way out of them.
    pub out: [f64; 3],
    /// The middle of each opening in the scene, in metres.
    pub at: Vec<[f64; 3]>,
}

/// Faces of solids.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SurfaceCount {
    pub flat: usize,
    pub cylinders: usize,
    pub cones: usize,
    pub balls: usize,
    /// Parts of a ring (torus), as rounded edges of round things are.
    pub rings: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CheckReport {
    /// Mesh nodes looked at.
    pub nodes_checked: usize,
    /// Most severe first. Empty when nothing was found.
    pub issues: Vec<Issue>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Almost certainly wrong (e.g. two objects in the same place).
    Error,
    /// Probably wrong (e.g. an object floating or sunk into the floor).
    Warning,
    /// Worth knowing, often intended (e.g. parts that overlap a little).
    Info,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Issue {
    /// `FLOATING`, `BELOW_FLOOR`, `INTERSECTING`, `COINCIDENT`, `TINY`, `OPEN_MESH` or
    /// `DEFAULT_MATERIAL`.
    pub code: String,
    pub severity: Severity,
    pub nodes: Vec<String>,
    pub message: String,
    /// Ops that fix it, ready to send to `apply` (only when the fix is unambiguous).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fix: Vec<Op>,
}

/// A produced file (image, export). `id` is content-addressed and immutable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactRef {
    pub id: String,
    pub mime: String,
    pub bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Base64 contents when `inline` was requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<String>,
    /// For renders: camera, frame and pass that produced the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass: Option<String>,
    /// For renders: per-object visibility statistics.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<VisibleObject>,
}

/// Renderer work for one render output. Cache counters show reuse across requests: a
/// material or camera edit uploads no geometry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderStats {
    /// Adapter name, e.g. a GPU model or `llvmpipe` (software).
    pub adapter: String,
    /// Images rendered (views x passes).
    pub images: usize,
    /// Distinct (camera, frame) views drawn.
    pub views: usize,
    pub mesh_uploads: usize,
    pub mesh_cache_hits: usize,
    pub texture_uploads: usize,
    pub texture_cache_hits: usize,
    /// Instanced draw calls in one colour pass of one view.
    pub draw_calls: usize,
    /// Drawn node instances per view.
    pub instances: usize,
    pub shadow_maps_rendered: usize,
    pub shadow_maps_reused: usize,
    /// Shiny and glass objects drawn with traced rays, most in any frame.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub traced_objects: usize,
    /// Light paths followed for `quality: "final"`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub traced_paths: usize,
    /// Exposure actually used.
    pub exposure_ev100: f64,
    /// Views in flight at once.
    pub slots: usize,
    /// Wall time inside the renderer, milliseconds.
    pub ms: f64,
}

/// What a render shows of one node: how many pixels, where, and whether it is clipped.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VisibleObject {
    pub node: String,
    /// Value of this node in the `object_id` pass.
    pub object_id: u32,
    /// Pixels where it is in front.
    pub visible_pixels: u64,
    /// Pixels where it shows through the glass of another object in front of it. Glass in
    /// glass, as a drink in its tumbler, counts too. Left out when 0.
    #[serde(default, skip_serializing_if = "is_none_seen")]
    pub pixels_through_glass: u64,
    /// Its bounding box projected to pixels, `[xmin, ymin, xmax, ymax]`; may extend past the
    /// image, and past a round object itself.
    pub projected_bounds: [f64; 4],
    /// True if `projected_bounds` cross an image edge or the near plane.
    pub clipped: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InspectReport {
    pub revision: u64,
    pub scene_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    pub counts: SceneCounts,
    pub nodes: Vec<NodeReport>,
    /// World bounds of all visible mesh nodes reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world_bounds: Option<Bounds>,
    /// Every camera, or with a `nodes` filter those named in it (as solved at this pose).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cameras: Vec<CameraReport>,
    /// Every light, or with a `nodes` filter those named in it (as solved at this pose).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lights: Vec<LightReport>,
    /// Every volume, when no `nodes` filter was given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<VolumeReport>,
    /// Constraints sorted by ID; with a `nodes` filter, those naming a reported node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<ConstraintReport>,
    /// What `render.settings` set, when no `nodes` filter was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<RenderSettings>,
    /// What `value.animate` changes, by light or material and field, as it is at `frame`;
    /// left out at rest and with a `nodes` filter.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub values: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Vec<f64>>>,
    /// The height at every place asked for, `null` where nothing is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heights: Vec<Option<f64>>,
}

/// One constraint and how well the reported pose meets it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConstraintReport {
    /// The definition as an op you can resend (defaults left out).
    pub op: serde_json::Value,
    /// What it drives: world axes (`"y"`, `"xz"`, `"xyz"`), a rotation part
    /// (`"rotation"`, `"tilt"`, `"yaw"`), a camera's `"aim"` or `"eye+aim"`, or a spot
    /// light's `"direction"`.
    pub writes: String,
    pub satisfied: bool,
    /// Largest position error in metres (0 for rotation rules).
    pub error_m: f64,
    /// Largest angle error in radians, for rotation rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_rad: Option<f64>,
    /// Measured clearance in metres (for `rest`: node bottom minus target top).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_m: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LightReport {
    pub id: String,
    /// `directional`, `point`, `spot` or `area`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<Vec3>,
    /// Unit direction the light travels (directional and spot) or faces (area).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Vec3>,
    /// Width and height in metres (area).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f64; 2]>,
    /// The node it goes along with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraReport {
    pub id: String,
    pub eye: Vec3,
    pub target: Vec3,
    /// Solved up vector (unit, at right angles to the view direction).
    pub up: Vec3,
    pub vertical_fov_deg: f64,
    /// Metres from bottom to top of a camera without perspective, whose angle does not count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ortho_height: Option<f64>,
    /// Shift of the lens to the right and up in heights of the picture, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift: Option<[f64; 2]>,
    /// The eye, target and up the agent authored, present only when a constraint
    /// drives this camera (then `eye`, `target` and `up` are the solved values).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<CameraBase>,
}

/// A constrained camera's authored placement, before constraints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraBase {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct SceneCounts {
    pub nodes: usize,
    pub meshes: usize,
    pub materials: usize,
    pub lights: usize,
    pub cameras: usize,
    pub tracks: usize,
    #[serde(default)]
    pub skins: usize,
    #[serde(default, skip_serializing_if = "is_none")]
    pub volumes: usize,
    /// Of all visible nodes together: how heavy pictures and files get. Above a few million
    /// both take long.
    #[serde(default)]
    pub triangles: usize,
}

fn is_none(n: &usize) -> bool {
    *n == 0
}

/// Smoke, fire, a cloud or fog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VolumeReport {
    pub id: String,
    /// Around what there is of it at this frame, or without one over all frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    /// First and last frame, if it moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<[i64; 2]>,
    /// It has flames, which light the scene.
    pub fire: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeReport {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Those of faces with these tags.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub materials: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin: Option<String>,
    pub visible: bool,
    /// Weights of the mesh's shapes at this frame, those that are not 0.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub shapes: std::collections::BTreeMap<String, f64>,
    pub world_translation: Vec3,
    pub world_rotation: Quat,
    pub world_scale: Vec3,
    /// Exact world-space bounds of the node's own mesh (not its children); for a skinned
    /// node, of the deformed mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world_bounds: Option<Bounds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology: Option<Topology>,
    /// For a node a constraint drives: its own authored (base) local translation, which
    /// edits change and which comes back when the constraint is deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_translation: Option<Vec3>,
    /// For a node a constraint drives: the solved local translation at this pose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_translation: Option<Vec3>,
    /// For a node whose rotation a constraint drives: its authored local rotation (XYZW).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_rotation: Option<Quat>,
    /// For a node whose rotation a constraint drives: the solved local rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_rotation: Option<Quat>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Topology {
    pub vertices: usize,
    pub faces: usize,
    pub triangles: usize,
    /// Edges used by exactly two faces in opposite directions everywhere.
    pub closed_manifold: bool,
    /// Edges used by only one face (0 for a closed mesh).
    pub boundary_edges: usize,
    /// Number of through-holes (handles), for closed meshes; e.g. 20 for a 20-hole plate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genus: Option<i64>,
    /// Enclosed volume in m³ (mesh units, before node scale), for closed meshes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    /// Distinct face tags, sorted (what selectors can name).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// First and last frame between which it changes shape (cloth in motion, liquid).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves: Option<[i64; 2]>,
    /// Names of the shapes the mesh can take.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<String>,
}

// ---------------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------------

/// JSON Schema of [`Request`], as committed in `schemas/request.v1.json`.
pub fn request_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Request)).unwrap_or_default()
}

/// `(op name, "name(required, optional?)")` for every op, from the request schema.
pub fn op_signatures() -> Vec<(String, String)> {
    let schema = request_schema();
    let mut out = Vec::new();
    for v in schema["$defs"]["Op"]["oneOf"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(name) = v["properties"]["op"]["const"].as_str() else {
            continue;
        };
        let required: Vec<&str> = v["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str())
            .collect();
        let fields: Vec<String> = v["properties"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| *k != "op")
            .map(|(k, _)| {
                if required.contains(&k.as_str()) {
                    k.clone()
                } else {
                    format!("{k}?")
                }
            })
            .collect();
        out.push((name.to_owned(), format!("{name}({})", fields.join(", "))));
    }
    out
}

/// A minimal valid example for ops whose nested shapes are easy to get wrong.
pub fn op_example(name: &str) -> Option<&'static str> {
    Some(match name {
        "light.spot" => {
            r#"{"op":"light.spot","id":"key","position":[2,3,2],"target":[0,0.5,0],"angle_deg":40,"lumens":3000}"#
        }
        "light.area" => {
            r#"{"op":"light.area","id":"window","position":[-2,1.5,0],"target":[0,0.5,0],"size":[1.2,1.5],"lumens":4000}"#
        }
        "light.point" => r#"{"op":"light.point","id":"lamp","position":[0,2.5,0],"lumens":1600}"#,
        "track.set" => {
            r#"{"op":"track.set","node":"n","path":"translation","keys":[[0,[0,0,0]],[30,[0,1,0]]]}"#
        }
        "mesh.boolean" => {
            r#"{"op":"mesh.boolean","id":"r","operation":"difference","base":"plate","tools":[{"mesh":"drill","translation":[0.1,0,0]}]}"#
        }
        "node.create" => {
            r#"{"op":"node.create","id":"n","mesh":"box","material":"red","translation":[0,0.5,0]}"#
        }
        "material.create" => r#"{"op":"material.create","id":"red","base_color":[1,0,0,1]}"#,
        "camera.look_at" => {
            r#"{"op":"camera.look_at","id":"cam","eye":[0,2,5],"target":[0,0.5,0]}"#
        }
        "camera.frame" => r#"{"op":"camera.frame","id":"cam"}"#,
        "constraint.rest" => {
            r#"{"op":"constraint.rest","id":"lamp_on_table","node":"lamp","target":"table"}"#
        }
        "constraint.align" => {
            r#"{"op":"constraint.align","id":"sill","node":"pot","target":"ledge","axis":"y","face":"min","to":"max"}"#
        }
        "constraint.attach" => {
            r#"{"op":"constraint.attach","id":"badge_on_door","node":"badge","target":"door","point":[0.4,0,0]}"#
        }
        "constraint.frame" => {
            r#"{"op":"constraint.frame","id":"shot","camera":"cam","target":"group"}"#
        }
        "mesh.cushion" => r#"{"op":"mesh.cushion","id":"pillow","size":[0.5,0.15,0.5]}"#,
        "mesh.lathe" => {
            r#"{"op":"mesh.lathe","id":"vase","profile":[[0,0],[0.05,0],[0.05,0],[0.09,0.1],[0.03,0.22],[0.05,0.27]],"wall":0.004}"#
        }
        "mesh.tube" => {
            r#"{"op":"mesh.tube","id":"tail","path":[[0,0,0],[0.1,0.05,0],[0.2,0,0]],"radius":[0.02,0.015,0]}"#
        }
        "mesh.subdivide" => {
            r#"{"op":"mesh.subdivide","id":"pebble","source":"box","levels":3,"sharp":"bottom"}"#
        }
        "mesh.sculpt" => {
            r#"{"op":"mesh.sculpt","id":"body","parts":[{"at":[0,0.2,0],"radius":[0.1,0.2,0.08]},{"at":[0,0.45,0],"radius":0.09},{"at":[0.08,0.3,0],"to":[0.2,0.1,0],"radius":0.03}],"mirror":"x"}"#
        }
        "mesh.extrude" => {
            r#"{"op":"mesh.extrude","id":"wall","outline":[[-2,0],[2,0],[2,2.5],[-2,2.5]],"holes":[[[-0.5,1],[0.5,1],[0.5,2],[-0.5,2]]],"depth":0.2}"#
        }
        "mesh.text" => r#"{"op":"mesh.text","id":"sign","text":"OPEN","size":0.2,"bevel":0.004}"#,
        "mesh.polygons" => {
            r#"{"op":"mesh.polygons","id":"tent","vertices":[[-1,0,1],[1,0,1],[1,0,-1],[-1,0,-1],[0,1,0]],"faces":[[3,2,1,0],[0,1,4],[1,2,4],[2,3,4],[3,0,4]]}"#
        }
        "mesh.terrain" => {
            r#"{"op":"mesh.terrain","id":"land","kind":"mountains","size":[600,600],"height":180,"level":[{"at":[0,120],"radius":30}],"roads":[{"path":[[-250,200],[0,120],[250,180]],"width":7}]}"#
        }
        "mesh.displace" => {
            r#"{"op":"mesh.displace","id":"hills","source":"plane","height":0.5,"scale":2,"along":"up"}"#
        }
        "mesh.modify" => {
            r#"{"op":"mesh.modify","id":"vase","source":"box","steps":[{"kind":"twist","axis":"y","deg":90},{"kind":"taper","axis":"y","scale":0.6},{"kind":"delete","faces":"top"},{"kind":"shell","thickness":0.02}]}"#
        }
        "mesh.unwrap" => r#"{"op":"mesh.unwrap","id":"wall_uv","source":"wall","tile":1}"#,
        "node.break" => r#"{"op":"node.break","id":"vase","pieces":40,"around":[0,0.1,0]}"#,
        "node.scatter" => {
            r#"{"op":"node.scatter","id":"tree","on":"hill","count":50,"scale":[0.7,1.3],"min_distance":0.5}"#
        }
        "physics.simulate" => {
            r#"{"op":"physics.simulate","nodes":["brick*",{"node":"ball","velocity":[4,0,0],"density":2000}],"to":90}"#
        }
        "mesh.drape" => r#"{"op":"mesh.drape","id":"cloth_on_table","node":"cloth"}"#,
        "mesh.hair" => {
            r##"{"op":"mesh.hair","id":"fur","source":"body","count":30000,"length":"0.04 + 0.03 * noise(p * 5)","comb":[0,-1.5,0],"color":"mix(#3a2110, #b98a55, along)","clump":0.4}"##
        }
        "node.deform" => {
            r#"{"op":"node.deform","node":"bottle","steps":[{"kind":"bend","axis":"y","toward":"+x","deg":30}]}"#
        }
        "mesh.loft" => {
            r#"{"op":"mesh.loft","id":"bottle","sections":[{"at":[0,0,0],"size":[0.07,0.07],"round":0.4},{"at":[0,0.15,0],"size":[0.07,0.07],"round":0.4},{"at":[0,0.2,0],"size":0.028},{"at":[0,0.25,0],"size":0.028}]}"#
        }
        "mesh.sweep" => {
            r#"{"op":"mesh.sweep","id":"road","outline":[[-3,-0.1],[3,-0.1],[3,0],[-3,0]],"path":[[0,0,0],[20,0,5],[40,0,0]]}"#
        }
        "node.move" => {
            r#"{"op":"node.move","id":"car","path":[[0,0,0],[20,0,5],[40,0,0]],"speed":10,"wheels":["wheel_fl","wheel_fr"]}"#
        }
        "node.copy" => r#"{"op":"node.copy","id":"cup","to":"mug","by":[0.3,0,0]}"#,
        "motion.formula" => {
            r#"{"op":"motion.formula","id":"piston","see":{"pin":"crank_pin"},"at":"vec3(0, pin.y + sqrt(0.4^2 - pin.x^2), 0)","to":120}"#
        }
        "mesh.gear" => {
            r#"{"op":"mesh.gear","id":"wheel","teeth":40,"module":0.01,"depth":0.03,"spokes":5}"#
        }
        "gears.turn" => r#"{"op":"gears.turn","id":"small_wheel","rpm":30,"to":120}"#,
        "node.fade" => r#"{"op":"node.fade","node":"ghost","keys":[[0,0],[30,0.6]]}"#,
        "value.animate" => {
            r#"{"op":"value.animate","id":"lamp","keys":{"lumens":[[0,0],[30,800]],"color":[[0,[1,0.5,0.2]],[30,[1,1,1]]]},"interpolation":"smooth"}"#
        }
        "mesh.tree" => {
            r#"{"op":"mesh.tree","id":"oak","kind":"oak","height":8,"seed":3,"wind":[5,0,0],"to":120}"#
        }
        "mesh.liquid" => {
            r#"{"op":"mesh.liquid","id":"water","fill":[{"in":"glass","level":0.5}],"pour":[{"at":[0,1.3,0],"radius":0.008,"to":60}],"to":90}"#
        }
        "volume.smoke" => {
            r#"{"op":"volume.smoke","id":"fire","sources":[{"at":[0,0.1,0],"radius":0.2,"fire":1}],"to":90}"#
        }
        "mesh.formula" => {
            r#"{"op":"mesh.formula","id":"blob","solid":"smin(length(p)-0.4, length(p-vec3(0.5*cos(t),0.2,0))-0.25, 0.15)","size":[2,1.4,1.4],"to":120}"#
        }
        "mesh.ocean" => {
            r#"{"op":"mesh.ocean","id":"sea","wind":8,"heading_deg":60,"foam":1,"to":240,"repeat":true,"floats":["boat"],"shore":["island"]}"#
        }
        "mesh.rope" => {
            r#"{"op":"mesh.rope","id":"cable","a":[-2,3,0],"b":{"node":"lamp"},"length":4.5,"radius":0.01,"to":90}"#
        }
        "mesh.particles" => {
            r#"{"op":"mesh.particles","id":"snow","kind":"snow","source":{"at":[0,3,0],"size":[6,0.2,6]},"to":120}"#
        }
        "node.decal" => {
            r#"{"op":"node.decal","id":"label","node":"bottle","path":"label.png","width":0.12,"wrap":true}"#
        }
        "node.paint" => {
            r##"{"op":"node.paint","node":"van","layers":[{"kind":"wear","amount":0.4},{"kind":"mud"},{"kind":"band","from":[0,0.8,0],"to":[0,0.9,0],"color":"#d02020"}]}"##
        }
        "node.bake" => {
            r#"{"op":"node.bake","id":"car_light","node":"car","triangles":5000,"size":1024}"#
        }
        "model.svg" => {
            r#"{"op":"model.svg","id":"logo","path":"logo.svg","width":0.4,"depth":0.02,"bevel":0.001}"#
        }
        "drawing.create" => {
            r#"{"op":"drawing.create","id":"note","at":[0,1.2,0],"pen":"chalk","strokes":[{"text":"Hello"},{"points":[[-0.2,-0.1],[0.2,-0.1]],"arrow":true}],"from":0,"to":60}"#
        }
        "part.create" => {
            r#"{"op":"part.create","id":"lid","color":[0.6,0.6,0.62],"metallic":1,"steps":[{"add":"box","to":[0.06,0.01,0.04],"round":0.002},{"cut":"hole","screw":"M4","head":"countersink","from":[0.01,0.01,0.02],"to":[0.01,0,0.02],"pattern":{"kind":"linear","count":2,"step":[0.04,0,0]}}]}"#
        }
        "lightning.create" => {
            r#"{"op":"lightning.create","id":"bolt","from":[-5,40,-60],"to":[4,0,-50],"strikes":[10,48]}"#
        }
        "flock.create" => {
            r#"{"op":"flock.create","id":"gulls","kind":"gull","count":30,"at":[0,10,0],"to":150}"#
        }
        "ground.tracks" => {
            r#"{"op":"ground.tracks","id":"snow","on":"ground","by":"tom","kind":"snow","to":120}"#
        }
        "grass.create" => {
            r#"{"op":"grass.create","id":"meadow","on":"land","view":"cam","flowers":8,"avoid":["house"]}"#
        }
        "model.create" => {
            r#"{"op":"model.create","id":"seat","kind":"chair","at":[0,0,1],"facing_deg":180}"#
        }
        "creature.create" => {
            r#"{"op":"creature.create","id":"drake","kind":"dragon","height":3,"color":[0.05,0.2,0.08],"horns":2}"#
        }
        "animal.create" => r#"{"op":"animal.create","id":"rex","kind":"dog","at":[1,0,0]}"#,
        "character.create" => {
            r#"{"op":"character.create","id":"mia","sex":"female","age":30,"hair":"bob","top":"sweater","bottom":"trousers","face":{"smile":0.5}}"#
        }
        "character.move" => {
            r#"{"op":"character.move","character":"body","steps":[{"kind":"walk","to":[0,0,3]},{"kind":"stand","seconds":2,"arms":"wave"}]}"#
        }
        "character.speak" => {
            r#"{"op":"character.speak","character":"mia","text":"Hello there! How are you?","from":15}"#
        }
        "character.play" => {
            r#"{"op":"character.play","character":"mia","path":"dance.bvh","times":2}"#
        }
        "joints.swing" => {
            r#"{"op":"joints.swing","nodes":["tail_1"],"stiffness":0.3,"wind":[2,0,0]}"#
        }
        "character.ride" => {
            r#"{"op":"character.ride","character":"mia","on":"horse","hands":"left"}"#
        }
        "character.hold" => {
            r#"{"op":"character.hold","character":"mia","node":"cup","hand":"right","from":60,"to":200,"put":[1,0.75,3],"bring":[{"at":"mouth","from":110,"to":125}]}"#
        }
        "camera.move" => {
            r#"{"op":"camera.move","camera":"cam","keys":[{"frame":0},{"frame":60,"eye":[2,1,3],"target":[0,0.5,0]}]}"#
        }
        "camera.track" => {
            r#"{"op":"camera.track","id":"cam","texture":"clip","height":1.6,"marks":{"spot":[0.5,0.8]}}"#
        }
        "volume.create" => {
            r#"{"op":"volume.create","id":"cloud","at":[0,3,0],"size":[4,2,3],"density":"smoothstep(0.1, 0.5, noise(p * 1.5, 6) + 0.6 - length(u)) * 12"}"#
        }
        "material.nodes" => {
            r##"{"op":"material.nodes","id":"rusty","mesh":"pipe","let":{"rust":"smoothstep(0.45, 0.6, noise(p * 9, 5) + edge(0.02) * 0.4)"},"base_color":"mix(#8d9499, #6b2f14, rust)","metallic":"1 - rust","roughness":"mix(0.3, 0.9, rust)","height":"rust * 0.001"}"##
        }
        "texture.create" => {
            r#"{"op":"texture.create","id":"brick","pattern":{"kind":"bricks","repeat":4}}"#
        }
        "light.moon" => {
            r#"{"op":"light.moon","id":"moon","elevation_deg":30,"azimuth_deg":200,"lit":0.8,"size":4}"#
        }
        "mesh.sphere" => r#"{"op":"mesh.sphere","id":"ball","radius":0.5}"#,
        "mesh.cylinder" => {
            r#"{"op":"mesh.cylinder","id":"cone","radius":0.5,"height":1,"top_radius":0}"#
        }
        _ => return None,
    })
}

/// Hint for an op that failed to parse: its signature, plus an example where one exists.
pub fn op_parse_hint(op: &serde_json::Value) -> String {
    let name = op.get("op").and_then(|v| v.as_str()).unwrap_or_default();
    if matches!(name, "mesh.cone" | "mesh.frustum") {
        return "There is no mesh.cone: use mesh.cylinder with top_radius (0 = cone). Example: "
            .to_owned()
            + op_example("mesh.cylinder").unwrap_or_default();
    }
    if matches!(name, "mesh.cube" | "mesh.cuboid") {
        return "Use mesh.box, e.g. {\"op\":\"mesh.box\",\"id\":\"b\",\"size\":[1,1,1]}.".into();
    }
    let meant = match name {
        "mesh.pillow" | "mesh.superellipsoid" => "mesh.cushion",
        "sky.night" | "sky.stars" | "light.stars" | "light.night" | "moon.create" => "light.moon",
        "texture.animate" | "texture.video" | "texture.sequence" | "texture.gif"
        | "texture.movie" | "texture.load" => "texture.create",
        "texture.scroll" | "uv.animate" | "texture.move" => "value.animate",
        "texture.transform" | "texture.tile" | "material.mapping" => "material.update",
        "mesh.revolve" | "mesh.spin" | "mesh.vase" => "mesh.lathe",
        "mesh.pipe" | "mesh.curve" | "mesh.capsule" | "mesh.loft" => "mesh.tube",
        "mesh.smooth" | "mesh.subsurf" | "mesh.subdivision" => "mesh.subdivide",
        "mesh.prism" | "mesh.polygon" | "mesh.shape" => "mesh.extrude",
        "mesh.font" | "mesh.letters" | "text.create" => "mesh.text",
        "mesh.create" | "mesh.raw" | "mesh.from_vertices" => "mesh.polygons",
        "mesh.noise" => "mesh.displace",
        "mesh.surface"
        | "mesh.parametric"
        | "mesh.function"
        | "mesh.implicit"
        | "mesh.sdf"
        | "mesh.geometry_nodes"
        | "geometry.nodes"
        | "mesh.nodes"
        | "mesh.equation"
        | "mesh.wave" => "mesh.formula",
        "mesh.landscape" | "mesh.mountains" | "mesh.island" | "mesh.ground" | "terrain.create"
        | "landscape.create" => "mesh.terrain",
        "mesh.uv" | "mesh.uv_project" => "mesh.unwrap",
        "mesh.mirror" | "mesh.solidify" | "mesh.shell" | "mesh.array" | "mesh.bend"
        | "mesh.twist" | "mesh.taper" | "mesh.deform" | "mesh.fill" | "mesh.handle"
        | "mesh.simple_deform" | "mesh.wireframe" | "mesh.decimate" | "mesh.simplify"
        | "mesh.remesh" | "mesh.inset" | "mesh.shrinkwrap" | "mesh.weld" | "mesh.lattice"
        | "mesh.modifier" | "mesh.modifiers" | "mesh.extrude_faces" | "mesh.bridge"
        | "mesh.brush" | "mesh.clay" | "mesh.crease" | "mesh.inflate" | "sculpt.brush"
        | "sculpt.stroke" | "node.sculpt" => "mesh.modify",
        "node.fracture" | "node.shatter" | "mesh.fracture" | "mesh.shatter" | "mesh.break"
        | "physics.fracture" | "physics.break" | "physics.shatter" | "cell_fracture"
        | "fracture" => "node.break",
        "physics.explode" | "physics.explosion" | "physics.burst" => "physics.simulate",
        "node.distribute" | "node.spread" | "scatter" => "node.scatter",
        "node.path" | "node.follow_path" | "node.drive" | "node.travel" | "node.fly"
        | "vehicle.move" | "car.move" | "track.path" => "node.move",
        "light.animate" | "light.keys" | "light.set" | "light.update" | "light.flicker"
        | "sun.animate" | "sun.move" | "material.animate" | "material.keys" | "color.animate"
        | "emissive.animate" | "property.animate" | "value.set" | "value.keys" | "animate" => {
            "value.animate"
        }
        "node.driver" | "driver.create" | "driver.add" | "node.formula" | "track.formula"
        | "node.expression" | "value.formula" | "light.formula" | "node.follow" | "motion.set" => {
            "motion.formula"
        }
        "gear.create" | "mesh.cog" | "mesh.gears" | "gear.mesh" | "mesh.sprocket" | "mesh.rack" => {
            "mesh.gear"
        }
        "gear.turn" | "gears.run" | "gears.drive" | "gear.drive" | "gears.connect"
        | "gears.animate" => "gears.turn",
        "node.opacity" | "node.visibility" | "node.dissolve" | "opacity.set" | "material.fade"
        | "fade.in" | "fade.out" => "node.fade",
        "mesh.sea" | "mesh.waves" | "mesh.surf" | "mesh.beach" | "mesh.wake" | "mesh.lake"
        | "ocean.create" | "water.create" => "mesh.ocean",
        "mesh.cable" | "mesh.chain" | "mesh.string" | "mesh.leash" | "mesh.spring"
        | "mesh.wire" | "rope.create" => "mesh.rope",
        "node.bend" | "node.twist" | "node.taper" | "node.lattice" | "node.modify"
        | "node.warp" | "group.deform" => "node.deform",
        "mesh.screw" | "part.add" | "part.make" | "solid.create" | "mesh.solid" | "mesh.part"
        | "mesh.csg" | "mesh.thread" | "mesh.bolt_nut" | "mesh.hole" | "mesh.nut"
        | "cad.create" | "cad.part" => "part.create",
        "mesh.lightning" | "lightning.strike" | "bolt.create" | "spark.create"
        | "light.lightning" | "mesh.bolt" | "sky.lightning" => "lightning.create",
        "mesh.skin" | "mesh.nurbs" | "mesh.hull" | "mesh.sections" | "mesh.bottle" => "mesh.loft",
        "mesh.road" | "mesh.rail" | "mesh.track" | "mesh.frame" | "mesh.follow" => "mesh.sweep",
        "physics.run" | "physics.rigid_body" | "physics.drop" | "physics.settle" | "node.drop"
        | "rigid_body" => "physics.simulate",
        "mesh.cloth" | "physics.cloth" | "cloth.simulate" | "physics.drape" => "mesh.drape",
        "mesh.water" | "mesh.fluid" | "fluid.simulate" | "liquid.simulate" | "physics.fluid"
        | "physics.liquid" | "physics.water" | "liquid.pour" | "mesh.pour" => "mesh.liquid",
        "material.shader"
        | "material.graph"
        | "material.node_tree"
        | "shader.nodes"
        | "material.procedural"
        | "texture.bake"
        | "material.bake" => "material.nodes",
        "mesh.plant" | "mesh.bush" | "tree.create" | "plant.create" | "node.tree" | "mesh.palm"
        | "mesh.leaves" | "mesh.sapling" | "mesh.forest" => "mesh.tree",
        "mesh.grass" | "grass" | "grass.add" | "node.grass" | "mesh.lawn" | "lawn.create"
        | "mesh.meadow" | "meadow.create" | "mesh.flowers" | "flowers.create" | "terrain.grass"
        | "ground.cover" => "grass.create",
        "flock" | "birds.create" | "bird.create" | "fish.create" | "school.create"
        | "swarm.create" | "boids.create" | "boids" | "particles.boids" | "flock.simulate"
        | "butterfly.create" | "bat.create" | "node.flock" | "node.swarm" => "flock.create",
        "ground.footprints" | "mesh.footprints" | "node.footprints" | "footprints"
        | "mesh.tracks" | "ground.snow" | "ground.deform" | "snow.tracks" | "tyre.tracks"
        | "tire.tracks" | "dynamic.paint" | "node.tracks" | "ground.trail" => "ground.tracks",
        "mesh.fur" | "hair.create" | "node.hair" | "mesh.strands" | "particles.hair"
        | "mesh.fibers" => "mesh.hair",
        "particles.create" | "particles.emit" | "particle.create" | "mesh.sparks" | "mesh.rain"
        | "mesh.snow" | "physics.particles" | "node.particles" | "particles.simulate"
        | "weather.rain" | "weather.snow" | "mesh.confetti" => "mesh.particles",
        "character" | "human.create" | "person.create" | "mesh.human" | "mesh.person"
        | "mesh.character" | "character.add" | "human" | "person" | "avatar.create"
        | "character.human" | "mesh.humanoid" => "character.create",
        "model" | "model.add" | "model.load" | "thing.create" | "object.create" | "prop.create"
        | "asset.create" | "furniture" | "furniture.create" | "chair.create" | "table.create"
        | "sofa.create" | "bed.create" | "lamp.create" | "vehicle.create" | "car.create"
        | "bus.create" | "truck.create" | "boat.create" | "building.create" | "room.create" => {
            "model.create"
        }
        "house" | "home.create" | "floorplan.create" | "floor_plan.create" | "plan.create"
        | "mesh.house" | "mesh.walls" | "mesh.wall" | "wall.create" | "walls.create"
        | "mesh.stairs" | "stairs.create" | "mesh.roof" | "roof.create" | "interior.create"
        | "apartment.create" => "house.create",
        "city" | "town.create" | "street.create" | "streets.create" | "road.create"
        | "roads.create" | "mesh.city" | "block.create" | "buildings.create" | "village.create"
        | "suburb.create" | "traffic.create" | "crowd.create" => "city.create",
        "decal" | "decal.create" | "mesh.decal" | "material.decal" | "sticker" | "node.sticker"
        | "sticker.create" | "label.create" | "node.label" | "texture.project" | "node.project"
        | "decal.project" | "node.paint" => "node.decal",
        "bake" | "mesh.bake" | "node.lowpoly" | "mesh.lowpoly" | "node.join" | "mesh.join"
        | "node.merge" | "mesh.merge" | "node.optimize" | "mesh.optimize" | "node.simplify"
        | "mesh.lod" | "node.lod" | "mesh.atlas" | "material.merge" | "material.atlas"
        | "node.flatten" | "model.bake" | "character.bake" => "node.bake",
        "mesh.svg" | "svg" | "svg.import" | "svg.create" | "import.svg" | "scene.svg"
        | "node.svg" | "curve.import" | "curve.svg" | "mesh.logo" | "logo" | "logo.create"
        | "model.logo" | "drawing.import" => "model.svg",
        "drawing"
        | "drawing.add"
        | "drawing.make"
        | "stroke.create"
        | "strokes.create"
        | "stroke"
        | "stroke.add"
        | "sketch"
        | "sketch.create"
        | "greasepencil"
        | "grease_pencil"
        | "gpencil"
        | "greasepencil.create"
        | "grease_pencil.create"
        | "gpencil.create"
        | "ink.create"
        | "pencil.create"
        | "chalk.create"
        | "handwriting"
        | "text.handwritten"
        | "text.write"
        | "mesh.stroke"
        | "mesh.drawing"
        | "line.create"
        | "line.draw"
        | "arrow.create"
        | "draw"
        | "doodle.create" => "drawing.create",
        "animal" | "animal.add" | "animal.make" | "character.animal" | "mesh.animal"
        | "animal.dog" | "animal.cat" | "animal.fox" | "animal.horse" | "animal.cow"
        | "animal.deer" | "dog.create" | "cat.create" | "horse.create" | "quadruped.create" => {
            "animal.create"
        }
        "creature" | "creature.add" | "creature.make" | "monster.create" | "dragon.create"
        | "alien.create" | "dinosaur.create" | "monster" | "dragon" | "character.creature"
        | "animal.dragon" | "eagle.create" | "owl.create" | "griffin.create" | "animal.bird"
        | "animal.owl" => "creature.create",
        "animal.move" | "animal.walk" | "animal.trot" | "animal.run" | "animal.gallop"
        | "animal.jump" | "animal.sit" | "animal.lie" | "animal.animate" => "character.move",
        "character.walk" | "character.run" | "character.jump" | "character.sit"
        | "character.animate" | "motion.walk" | "motion.create" | "animation.walk"
        | "node.walk" | "skin.animate" | "walk" | "run" => "character.move",
        "node.duplicate" | "node.clone" | "node.mirror" | "node.instance" | "node.array_copy"
        | "group.copy" | "group.duplicate" | "object.duplicate" | "object.copy" | "duplicate"
        | "copy" | "clone" | "character.copy" | "model.copy" | "node.symmetrize" => "node.copy",
        "joints.simulate" | "joints.sway" | "hair.swing" | "hair.simulate" | "character.hair"
        | "character.swing" | "bones.swing" | "spring_bones" | "node.swing" | "chain.simulate"
        | "constraint.spring" | "joints.spring" | "rope.simulate" => "joints.swing",
        "character.mount" | "character.sit_on" | "character.drive" | "animal.ride"
        | "creature.ride" | "horse.ride" | "bicycle.ride" | "node.ride" | "ride"
        | "rider.create" => "character.ride",
        "character.grab" | "character.grip" | "character.pick_up" | "character.pickup"
        | "character.carry" | "character.take" | "character.give" | "character.attach"
        | "character.reach" | "character.drink" | "character.eat" | "character.sip"
        | "character.phone" | "hand.grip" | "hand.hold" | "node.hold" => "character.hold",
        "character.talk" | "character.say" | "character.lipsync" | "character.lip_sync"
        | "character.speech" | "character.voice" | "speech.create" | "speak" | "say" | "talk"
        | "animal.speak" | "animal.talk" | "face.speak" | "lipsync" => "character.speak",
        "motion.play" | "motion.import" | "motion.retarget" | "animation.play"
        | "animation.retarget" | "animation.import" | "character.motion" | "character.mocap"
        | "character.dance" | "character.retarget" | "mocap.import" | "bvh.import"
        | "skin.retarget" => "character.play",
        "camera.match"
        | "camera.solve"
        | "camera.matchmove"
        | "camera.from_video"
        | "camera.from_photo"
        | "camera.motion_tracking"
        | "clip.track"
        | "clip.solve"
        | "texture.track"
        | "motion.track" => "camera.track",
        "camera.animate" | "camera.orbit" | "camera.path" | "camera.dolly" | "camera.keyframes"
        | "camera.fly" => "camera.move",
        "volume.fire" | "fire.create" | "smoke.create" | "smoke.simulate" | "fire.simulate"
        | "mesh.smoke" | "mesh.fire" | "physics.fire" | "physics.smoke" | "volume.simulate"
        | "particles.fire" | "particles.smoke" | "volume.explosion" => "volume.smoke",
        "volume.cloud" | "volume.fog" | "volume.mist" | "cloud.create" | "fog.create"
        | "mesh.cloud" | "scene.fog" | "volume.formula" => "volume.create",
        "mesh.metaball" | "mesh.metaballs" | "mesh.blob" | "mesh.blend" => "mesh.sculpt",
        _ => name,
    };
    if meant != name {
        return format!(
            "There is no {name}: use {meant}. Example: {}",
            op_example(meant).unwrap_or_default()
        );
    }
    if name == "constraint.frame" && op.get("target").is_some_and(|t| t.is_array()) {
        return "One target only: for several nodes, parent them to a node without a mesh and target that. Example: "
            .to_owned()
            + op_example(name).unwrap_or_default();
    }
    if op.get("bounds").is_some_and(|b| !b.is_string()) {
        return "`bounds` is a word, not a box: \"auto\", \"self\" (the node's own mesh) or \"subtree\". For a view of a given place use camera.look_at."
            .into();
    }
    match op_signatures().into_iter().find(|(n, _)| n == name) {
        Some((_, sig)) => match op_example(name) {
            Some(ex) => format!("Fields: {sig}. Example: {ex}"),
            None => format!("Fields: {sig}."),
        },
        None => "Each op is an object with an \"op\" name, e.g. {\"op\":\"mesh.box\",\"id\":\"b\",\"size\":[1,1,1]}.".into(),
    }
}

/// JSON Schema of [`Response`], as committed in `schemas/response.v1.json`.
pub fn response_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Response)).unwrap_or_default()
}

fn is_none_seen(n: &u64) -> bool {
    *n == 0
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turntable_fixture_parses() {
        let text = include_str!("../../../docs/design/turntable.json");
        let req: Request = serde_json::from_str(text).expect("fixture parses");
        assert_eq!(req.ops.len(), 8);
        assert_eq!(req.outputs.len(), 3);
        assert!(matches!(req.ops[7], Op::TrackSet(_)));
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let bad = r#"{"op":"mesh.box","id":"a","sise":[1,1,1]}"#;
        assert!(serde_json::from_str::<Op>(bad).is_err());
    }

    #[test]
    fn shorthands_parse_to_canonical_form() {
        let a: Op = serde_json::from_str(
            r#"{"op":"mesh.boolean","id":"r","operation":"difference","base":"plate",
                "tools":["drill",{"mesh":"drill","translation":[0.1,0,0]}]}"#,
        )
        .unwrap();
        let Op::MeshBoolean(b) = &a else { panic!() };
        assert_eq!(b.base.mesh, "plate");
        assert_eq!(b.tools.len(), 2);
        assert_eq!(b.tools[1].translation, Some([0.1, 0.0, 0.0]));
        // Serialises canonically and round-trips.
        let text = serde_json::to_string(&a).unwrap();
        assert!(text.contains(r#""base":{"mesh":"plate"}"#), "{text}");
        assert_eq!(serde_json::from_str::<Op>(&text).unwrap(), a);

        let k: Op = serde_json::from_str(
            r#"{"op":"track.set","node":"n","path":"translation",
                "keys":[[0,[0,0,0]],{"frame":30,"value":[1,2,3]}]}"#,
        )
        .unwrap();
        let Op::TrackSet(t) = &k else { panic!() };
        assert_eq!(t.keys, vec![(0, vec![0.0; 3]), (30, vec![1.0, 2.0, 3.0])]);
        // Typos inside the long forms are still rejected.
        for bad in [
            r#"{"op":"track.set","node":"n","path":"scale","keys":[{"frame":0,"val":[1,1,1]}]}"#,
            r#"{"op":"track.set","node":"n","path":"scale","keys":[[0,[1,1,1],2]]}"#,
            r#"{"op":"mesh.boolean","id":"r","operation":"union","base":{"mesh":"a","scal":[1,1,1]},"tools":[]}"#,
        ] {
            assert!(serde_json::from_str::<Op>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn op_examples_parse_and_signatures_cover_every_op() {
        let sigs = op_signatures();
        assert!(sigs.len() > 20);
        for (name, sig) in &sigs {
            assert!(sig.starts_with(name.as_str()));
            if let Some(ex) = op_example(name) {
                let op: Op = serde_json::from_str(ex).unwrap_or_else(|e| panic!("{ex}: {e}"));
                assert_eq!(op.name(), name);
            }
        }
        let hint = op_parse_hint(&serde_json::json!({"op": "track.set"}));
        assert!(
            hint.contains("keys") && hint.contains("[[0,[0,0,0]]"),
            "{hint}"
        );
    }

    #[test]
    fn nullable_parent_parses() {
        let u: NodeUpdate = serde_json::from_str(r#"{"id":"a","parent":null}"#).unwrap();
        assert_eq!(u.parent, Some(Nullable::Clear(())));
        let u: NodeUpdate = serde_json::from_str(r#"{"id":"a"}"#).unwrap();
        assert_eq!(u.parent, None);
    }

    /// Fails when the protocol types change without regenerating `schemas/`.
    /// Regenerate with `cargo run -p engine3d-cli -- schema --write schemas`.
    #[test]
    fn committed_schemas_match() {
        for (file, schema) in [
            ("request.v1.json", request_schema()),
            ("response.v1.json", response_schema()),
        ] {
            let path = format!("{}/../../schemas/{file}", env!("CARGO_MANIFEST_DIR"));
            let committed = std::fs::read_to_string(&path).unwrap_or_else(|_| {
                panic!("missing {path}; run `engine3d schema --write schemas`")
            });
            let committed: serde_json::Value = serde_json::from_str(&committed).unwrap();
            assert_eq!(
                committed, schema,
                "{file} is stale; run `engine3d schema --write schemas`"
            );
        }
    }
}
