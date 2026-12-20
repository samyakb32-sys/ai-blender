//! Scene state for the engine.
//!
//! Two graphs, as in the design: the **transform hierarchy** (nodes, a forest) and the
//! **resource graph** (meshes and materials shared by many nodes). A [`Scene`] value is
//! one immutable revision; sessions clone it (cheaply: values are `Arc`-shared), apply a
//! batch of ops to the clone and publish it only if every op succeeds.
//!
//! This crate never depends on GPU, Python or MCP code.

pub mod eval;
pub mod model;
pub mod ops;

pub use eval::{inspect, sample, Pose};
pub use model::{
    Camera, Kind, Light, Material, MeshAsset, Node, Scene, TextureAsset, Track, Trs,
    MAX_TEXTURE_SIZE, TICKS_PER_FRAME,
};
pub use ops::{apply_op, apply_op_with, quat_from_euler_deg, AssetLoader, Changes, NoAssets};

#[cfg(test)]
mod tests {
    use super::*;
    use engine3d_protocol::{ErrorCode, Op};
    use glam::DQuat;

    fn op(json: &str) -> Op {
        serde_json::from_str(json).unwrap()
    }

    fn apply_all(scene: &mut Scene, ops: &[&str]) -> Result<Changes, engine3d_protocol::ErrorInfo> {
        let mut ch = Changes::default();
        for (i, o) in ops.iter().enumerate() {
            apply_op(scene, &op(o), i, &mut ch)?;
        }
        Ok(ch)
    }

    #[test]
    fn shared_mesh_and_world_transforms() {
        let mut s = Scene::default();
        apply_all(&mut s, &[
            r#"{"op":"mesh.box","id":"wheel","size":[1,1,1]}"#,
            r#"{"op":"node.create","id":"car","translation":[10,0,0]}"#,
            r#"{"op":"node.create","id":"w1","mesh":"wheel","parent":"car","translation":[1,0,0]}"#,
            r#"{"op":"node.create","id":"w2","mesh":"wheel","parent":"car","translation":[-1,0,0]}"#,
        ])
        .unwrap();
        let pose = Pose::evaluate(&s, None);
        let b = pose.node_bounds(&s, "w1").unwrap();
        assert_eq!(b.min.x, 10.5);
        assert_eq!(b.max.x, 11.5);
        // Both nodes share one geometry allocation.
        assert_eq!(s.meshes.len(), 1);
        assert_eq!(s.nodes_in_order(), vec!["car", "w1", "w2"]);
    }

    #[test]
    fn parent_cycle_is_rejected() {
        let mut s = Scene::default();
        apply_all(
            &mut s,
            &[
                r#"{"op":"node.create","id":"a"}"#,
                r#"{"op":"node.create","id":"b","parent":"a"}"#,
                r#"{"op":"node.create","id":"c","parent":"b"}"#,
            ],
        )
        .unwrap();
        let e = apply_all(&mut s, &[r#"{"op":"node.update","id":"a","parent":"c"}"#]).unwrap_err();
        assert_eq!(e.code, ErrorCode::ParentCycle);
        assert_eq!(e.path.as_deref(), Some("/ops/0/parent"));
        let e = apply_all(&mut s, &[r#"{"op":"node.update","id":"a","parent":"a"}"#]).unwrap_err();
        assert_eq!(e.code, ErrorCode::ParentCycle);
    }

    #[test]
    fn unknown_reference_has_path_hint_and_candidates() {
        let mut s = Scene::default();
        apply_all(&mut s, &[r#"{"op":"mesh.box","id":"body"}"#]).unwrap();
        let e = apply_all(&mut s, &[r#"{"op":"node.create","id":"n","mesh":"bdy"}"#]).unwrap_err();
        assert_eq!(e.code, ErrorCode::UnknownMesh);
        assert_eq!(e.path.as_deref(), Some("/ops/0/mesh"));
        assert_eq!(e.candidates, vec!["body"]);
    }

    #[test]
    fn invalid_values_are_rejected() {
        let mut s = Scene::default();
        for (bad, code) in [
            (
                r#"{"op":"mesh.box","id":"m","size":[1,0,1]}"#,
                ErrorCode::InvalidDimension,
            ),
            (
                r#"{"op":"material.create","id":"m","roughness":1.5}"#,
                ErrorCode::InvalidValue,
            ),
            (
                r#"{"op":"node.create","id":"n","rotation":[0,0,0,0]}"#,
                ErrorCode::InvalidValue,
            ),
            (
                r#"{"op":"camera.look_at","id":"c","eye":[0,5,0],"target":[0,0,0]}"#,
                ErrorCode::InvalidValue,
            ),
        ] {
            assert_eq!(apply_all(&mut s, &[bad]).unwrap_err().code, code, "{bad}");
        }
    }

    #[test]
    fn duplicate_ids_across_kinds() {
        let mut s = Scene::default();
        apply_all(&mut s, &[r#"{"op":"mesh.box","id":"x"}"#]).unwrap();
        let e = apply_all(&mut s, &[r#"{"op":"node.create","id":"x"}"#]).unwrap_err();
        assert_eq!(e.code, ErrorCode::DuplicateId);
    }

    #[test]
    fn turntable_track_samples_full_turn() {
        let mut s = Scene::default();
        apply_all(&mut s, &[
            r#"{"op":"node.create","id":"case"}"#,
            r#"{"op":"track.set","node":"case","path":"rotation","interpolation":"slerp","keys":[
              [0,[0,0,0,1]],[30,[0,0.70710678,0,0.70710678]],[60,[0,1,0,0]],
              [90,[0,0.70710678,0,-0.70710678]],[120,[0,0,0,-1]]]}"#,
        ])
        .unwrap();
        for (frame, deg) in [
            (0.0, 0.0),
            (15.0, 45.0),
            (45.0, 135.0),
            (75.0, 225.0),
            (105.0, 315.0),
        ] {
            let pose = Pose::evaluate(&s, Some(frame));
            let q = DQuat::from_mat4(&pose.world["case"]);
            let expect = DQuat::from_rotation_y(f64::to_radians(deg));
            assert!(
                q.dot(expect).abs() > 1.0 - 1e-9,
                "frame {frame}: {q:?} vs {deg} deg"
            );
        }
    }

    #[test]
    fn euler_track_turns_full_circle_in_order() {
        let mut s = Scene::default();
        apply_all(&mut s, &[
            r#"{"op":"node.create","id":"case"}"#,
            r#"{"op":"track.set","node":"case","path":"rotation_euler_deg","keys":[[0,[0,0,0]],[120,[0,360,0]]]}"#,
        ])
        .unwrap();
        let track = &s.tracks[&("case".to_owned(), engine3d_protocol::TrackPath::Rotation)];
        assert_eq!(track.keys.len(), 5, "split into four 90-degree spans");
        let pose = Pose::evaluate(&s, Some(45.0));
        let q = DQuat::from_mat4(&pose.world["case"]);
        assert!(q.dot(DQuat::from_rotation_y(135f64.to_radians())).abs() > 1.0 - 1e-9);
    }

    #[test]
    fn hash_ignores_history_path() {
        let mut a = Scene::default();
        apply_all(
            &mut a,
            &[r#"{"op":"node.create","id":"n","translation":[1,0,0]}"#],
        )
        .unwrap();
        let mut b = Scene::default();
        apply_all(
            &mut b,
            &[
                r#"{"op":"node.create","id":"n"}"#,
                r#"{"op":"node.update","id":"n","translation":[1,0,0]}"#,
            ],
        )
        .unwrap();
        assert_eq!(a.state_hash(), b.state_hash());
        apply_all(
            &mut b,
            &[r#"{"op":"node.update","id":"n","translation":[2,0,0]}"#],
        )
        .unwrap();
        assert_ne!(a.state_hash(), b.state_hash());
    }

    #[test]
    fn recursive_delete_and_reparent() {
        let mut s = Scene::default();
        apply_all(
            &mut s,
            &[
                r#"{"op":"node.create","id":"a"}"#,
                r#"{"op":"node.create","id":"b","parent":"a"}"#,
                r#"{"op":"node.create","id":"c"}"#,
            ],
        )
        .unwrap();
        assert_eq!(
            apply_all(&mut s, &[r#"{"op":"node.delete","id":"a"}"#])
                .unwrap_err()
                .code,
            ErrorCode::HasChildren
        );
        apply_all(&mut s, &[r#"{"op":"node.update","id":"b","parent":"c"}"#]).unwrap();
        assert_eq!(s.nodes["c"].children, vec!["b"]);
        assert!(s.nodes["a"].children.is_empty());
        apply_all(&mut s, &[r#"{"op":"node.update","id":"b","parent":null}"#]).unwrap();
        assert_eq!(s.roots, vec!["a", "c", "b"]);
        apply_all(
            &mut s,
            &[
                r#"{"op":"node.update","id":"b","parent":"a"}"#,
                r#"{"op":"node.delete","id":"a","recursive":true}"#,
            ],
        )
        .unwrap();
        assert_eq!(s.nodes.keys().collect::<Vec<_>>(), vec!["c"]);
    }
}
