//! `node.break`: a solid thing cut into pieces that fit together.

use super::super::{new_id_at, require, Changes, Ctx};
use super::physics_ops::{invalid, poses, vector};
use crate::model::{Kind, MeshAsset, Node, Scene, Trs, Whole};
use crate::ops::attach;
use engine3d_geometry::csg::{self, CsgError};
use engine3d_geometry::fracture::{fracture, some_faces, Cracks, INSIDE};
use engine3d_geometry::Mesh;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, TrackPath};
use glam::{DMat4, DVec3};
use std::sync::Arc;

const MAX_PIECES: u32 = 500;
/// Pieces times triangles.
const MAX_WORK: usize = 5_000_000;

pub fn node_break(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodeBreak,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    require(scene, cx, "id", &o.id, Kind::Node)?;
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    let node = scene.nodes[&o.id].clone();
    let Some(mesh_id) = node.mesh.clone() else {
        let m = format!("node '{}' has no mesh to break", o.id);
        return Err(bad("id", m).with_hint(if node.whole.is_some() {
            "It is in pieces already."
        } else {
            "Break the nodes below it one by one."
        }));
    };
    let asset = scene.meshes[&mesh_id].clone();
    if node.skin.is_some() || asset.moves.is_some() || !node.shapes.is_empty() {
        let m = format!("node '{}' changes its shape, so it cannot break", o.id);
        return Err(bad("id", m));
    }
    if let Some(m) = &o.inside {
        require(scene, cx, "inside", m, Kind::Material)?;
    }
    let pieces = o.pieces.unwrap_or(30);
    if !(2..=MAX_PIECES).contains(&pieces) {
        return Err(bad(
            "pieces",
            format!("pieces must be 2 to {MAX_PIECES}, got {pieces}"),
        ));
    }
    let triangles = asset.mesh.triangle_count();
    if triangles * pieces as usize > MAX_WORK {
        let m = format!("{pieces} pieces of a mesh with {triangles} triangles are too many");
        return Err(
            bad("pieces", m).with_hint("Make it simpler first: mesh.modify with a decimate step.")
        );
    }
    let kernel = csg::default_kernel().ok_or_else(|| {
        let m = "this build has no boolean kernel";
        cx.err(ErrorCode::NotImplemented, "", m)
    })?;

    // Its own scale goes into the pieces: things that fall must not be stretched.
    let scale = DVec3::from_array(node.local.scale);
    let keyed = scene.tracks.contains_key(&(o.id.clone(), TrackPath::Scale));
    let even = scale.x > 0.0 && scale == DVec3::splat(scale.x);
    let baked = if node.children.is_empty() && !keyed {
        scale
    } else if even || keyed {
        DVec3::ONE
    } else {
        let m = format!("node '{}' is stretched or mirrored and has children", o.id);
        return Err(bad("id", m).with_hint("Give the scale to a node of its own without children."));
    };
    let mut mesh = (*asset.mesh).clone();
    if baked != DVec3::ONE {
        mesh = mesh.transformed(&DMat4::from_scale(baked));
    }
    let around = match o.around {
        None => None,
        Some(a) => {
            let a = vector(cx, "around", a, 1e9)?;
            let world = poses(scene, cx, None, &[&o.id])?.at(0).world[&o.id];
            Some(baked * world.inverse().transform_point3(a)).filter(|a| a.is_finite())
        }
    };
    let long = |a: p::Axis, b: p::Axis| if a == b { 6.0 } else { 1.0 };
    let how = Cracks {
        pieces: pieces as usize,
        seed: o.seed.unwrap_or(0),
        around,
        stretch: o.grain.map_or(DVec3::ONE, |g| {
            DVec3::new(
                long(g, p::Axis::X),
                long(g, p::Axis::Y),
                long(g, p::Axis::Z),
            )
        }),
    };
    let made = fracture(kernel, &mesh, &how).map_err(|e| {
        let m = format!("node '{}' cannot be broken: {e}", o.id);
        let e2 = cx
            .err(ErrorCode::UnsupportedGeometry, "id", m)
            .with_id(&o.id);
        match e {
            CsgError::NotClosed { .. } => e2.with_hint(
                "Only solids break. Give a sheet a thickness: mesh.modify with a shell step.",
            ),
            _ => e2,
        }
    })?;
    if made.len() < 2 {
        return Err(bad(
            "pieces",
            "it stays in one piece: ask for more".to_owned(),
        ));
    }
    let name = |k: usize| format!("{}_{}", o.id, k + 1);
    for k in 0..made.len() {
        new_id_at(scene, cx, "id", &name(k))?;
        new_id_at(scene, cx, "id", &format!("{}_mesh", name(k)))?;
        if o.inside.is_some() {
            new_id_at(scene, cx, "id", &format!("in_{}", name(k)))?;
            new_id_at(scene, cx, "id", &format!("in_{}_mesh", name(k)))?;
        }
    }

    let mut add =
        |scene: &mut Scene, id: String, parent: &str, mesh: Mesh, at: DVec3, own: bool| {
            let mesh_id = format!("{id}_mesh");
            scene.meshes.insert(mesh_id.clone(), MeshAsset::new(mesh));
            ch.create(&mesh_id);
            let one = Node {
                parent: Some(parent.to_owned()),
                children: Vec::new(),
                mesh: Some(mesh_id),
                material: if own {
                    node.material.clone()
                } else {
                    o.inside.clone()
                },
                local: Trs {
                    translation: at.to_array(),
                    ..Trs::default()
                },
                visible: true,
                skin: None,
                shapes: Default::default(),
                materials: if own {
                    node.materials.clone()
                } else {
                    Default::default()
                },
                whole: None,
                one: false,
            };
            scene.nodes.insert(id.clone(), Arc::new(one));
            attach(scene, &id, Some(parent));
            ch.create(&id);
        };
    for (k, m) in made.into_iter().enumerate() {
        // Each turns about its own middle.
        let b = m.local_bounds();
        let at = (b.min + b.max) / 2.0;
        let m = m.transformed(&DMat4::from_translation(-at));
        let id = name(k);
        if o.inside.is_none() {
            add(scene, id, &o.id, m, at, true);
            continue;
        }
        let is_in = |i: &usize| m.faces[*i].tag.as_deref() == Some(INSIDE);
        let (inner, outer): (Vec<usize>, Vec<usize>) = (0..m.faces.len()).partition(is_in);
        if outer.is_empty() {
            add(scene, id, &o.id, m, at, false);
            continue;
        }
        add(scene, id.clone(), &o.id, some_faces(&m, &outer), at, true);
        let id_in = format!("in_{id}");
        let m = some_faces(&m, &inner);
        add(scene, id_in, &id, m, DVec3::ZERO, false);
    }
    if let Some(n) = scene.nodes.get_mut(&o.id) {
        let n = Arc::make_mut(n);
        n.mesh = None;
        n.whole = Some(Whole {
            mesh: mesh_id,
            scale: baked.to_array(),
        });
        if baked != DVec3::ONE {
            n.local.scale = [1.0; 3];
        }
    }
    ch.update(&o.id);
    Ok(())
}
