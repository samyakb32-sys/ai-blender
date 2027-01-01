//! Scene state for the engine.
//!
//! Two graphs, as in the design: the **transform hierarchy** (nodes, a forest) and the
//! **resource graph** (meshes and materials shared by many nodes). A [`Scene`] value is
//! one immutable revision; sessions clone it (cheaply: values are `Arc`-shared), apply a
//! batch of ops to the clone and publish it only if every op succeeds.
//!
//! This crate never depends on GPU, Python or MCP code.

pub mod check;
pub mod constrain;
pub mod eval;
pub mod framing;
pub mod gait;
pub mod game;
pub mod lamp;
pub mod lit;
pub mod model;
pub mod ops;
pub mod sky;
pub mod stride;
mod values;
pub use values::Field;

pub use check::check;
pub use eval::{inspect, sample, Pose};
pub use model::{
    Camera, Constraint, Kind, Light, Material, MeshAsset, Node, Scene, Skin, TextureAsset, Track,
    Trs, MAX_JOINTS, MAX_TEXTURE_SIZE, TICKS_PER_FRAME,
};
pub use ops::{
    apply_op, apply_op_with, finish_batch, quat_from_euler_deg, AssetLoader, Changes, NoAssets,
};

#[cfg(test)]
mod tests {
    use super::*;
    use engine3d_protocol::{ErrorCode, Op};
    use glam::{DQuat, DVec3};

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

    /// `camera.frame` puts every corner of the subject inside the view with the margin,
    /// and the subject fills a good share of it.
    #[test]
    fn camera_frame_fits_the_subject() {
        let mut s = Scene::default();
        apply_all(
            &mut s,
            &[
                r#"{"op":"mesh.box","id":"crate","size":[0.6,0.6,0.6]}"#,
                r#"{"op":"mesh.cylinder","id":"pole","radius":0.05,"height":2.5}"#,
                r#"{"op":"node.create","id":"l","mesh":"crate","translation":[-1.6,0.3,0]}"#,
                r#"{"op":"node.create","id":"r","mesh":"crate","translation":[1.6,0.3,0.4]}"#,
                r#"{"op":"node.create","id":"p","mesh":"pole","translation":[0,1.25,-0.5]}"#,
                r#"{"op":"camera.frame","id":"cam","direction":[0.3,0.4,1],"aspect":1.5}"#,
            ],
        )
        .unwrap();
        let c = &s.cameras["cam"];
        let (eye, target) = (DVec3::from_array(c.eye), DVec3::from_array(c.target));
        let f = (target - eye).normalize();
        let r = f.cross(DVec3::Y).normalize();
        let u = r.cross(f);
        let tv = (c.vertical_fov_deg.to_radians() / 2.0).tan();
        let (mut max_x, mut max_y) = (0.0f64, 0.0f64);
        let pose = crate::eval::Pose::evaluate(&s, None);
        for id in ["l", "r", "p"] {
            let b = pose.node_bounds(&s, id).unwrap();
            for k in 0..8 {
                let pnt = DVec3::new(
                    if k & 1 == 0 { b.min.x } else { b.max.x },
                    if k & 2 == 0 { b.min.y } else { b.max.y },
                    if k & 4 == 0 { b.min.z } else { b.max.z },
                );
                let q = pnt - eye;
                let depth = q.dot(f);
                assert!(depth > c.near);
                max_x = max_x.max((q.dot(r) / depth).abs() / (tv * 1.5));
                max_y = max_y.max((q.dot(u) / depth).abs() / tv);
            }
        }
        // Inside the frame with the default margin (1/1.15 = 0.87), and tight on one axis.
        assert!(
            max_x <= 0.8696 + 1e-9 && max_y <= 0.8696 + 1e-9,
            "{max_x} {max_y}"
        );
        assert!(max_x.max(max_y) > 0.86, "{max_x} {max_y}");

        // Only the pole, and errors for unknown or empty subjects.
        apply_all(
            &mut s,
            &[r#"{"op":"camera.frame","id":"cam","nodes":["p"]}"#],
        )
        .unwrap();
        assert!((s.cameras["cam"].target[1] - 1.25).abs() < 1e-9);
        let e = apply_all(
            &mut s,
            &[r#"{"op":"camera.frame","id":"c2","nodes":["pol"]}"#],
        )
        .unwrap_err();
        assert_eq!(e.path.as_deref(), Some("/ops/0/nodes/0"));
        assert!(e.candidates.contains(&"p".to_string()));
        let mut empty = Scene::default();
        let e = apply_all(&mut empty, &[r#"{"op":"camera.frame","id":"c"}"#]).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidValue);
    }

    fn codes(s: &Scene) -> Vec<(String, Vec<String>)> {
        crate::check(s, &Default::default())
            .unwrap()
            .issues
            .into_iter()
            .map(|i| (i.code, i.nodes))
            .collect()
    }

    /// `check` finds each kind of problem, its fixes remove them, and a well-built scene
    /// (legs touching a table top, crates on the floor) is clean.
    #[test]
    fn check_takes_a_slab_level_with_the_ground_for_the_floor() {
        let mut s = Scene::default();
        apply_all(
            &mut s,
            &[
                r#"{"op":"material.create","id":"m"}"#,
                r#"{"op":"mesh.box","id":"slab","size":[4,0.1,4]}"#,
                r#"{"op":"mesh.box","id":"cube","size":[1,1,1]}"#,
                r#"{"op":"node.create","id":"floor","mesh":"slab","material":"m","translation":[0,-0.05,0]}"#,
                r#"{"op":"node.create","id":"crate","mesh":"cube","material":"m","translation":[0,0.5,0]}"#,
            ],
        )
        .unwrap();
        assert_eq!(codes(&s), vec![]);
        // A cube with its top at y = 0 is buried, not a floor, and so is a deeper slab.
        apply_all(
            &mut s,
            &[
                r#"{"op":"node.create","id":"buried","mesh":"cube","material":"m","translation":[9,-0.5,0]}"#,
                r#"{"op":"node.create","id":"deep","mesh":"slab","material":"m","translation":[20,-0.3,0]}"#,
            ],
        )
        .unwrap();
        assert_eq!(
            codes(&s),
            vec![
                ("BELOW_FLOOR".to_owned(), vec!["buried".to_owned()]),
                ("BELOW_FLOOR".to_owned(), vec!["deep".to_owned()]),
            ]
        );
    }

    #[test]
    fn check_finds_problems_and_its_fixes_work() {
        let mut s = Scene::default();
        apply_all(&mut s, &[
            r#"{"op":"material.create","id":"wood"}"#,
            r#"{"op":"mesh.box","id":"top_m","size":[1.2,0.05,0.8]}"#,
            r#"{"op":"mesh.box","id":"leg_m","size":[0.05,0.7,0.05]}"#,
            r#"{"op":"mesh.box","id":"box","size":[0.4,0.4,0.4]}"#,
            r#"{"op":"node.create","id":"top","mesh":"top_m","material":"wood","translation":[0,0.725,0]}"#,
            r#"{"op":"node.create","id":"leg1","mesh":"leg_m","material":"wood","translation":[0.55,0.35,0.35]}"#,
            r#"{"op":"node.create","id":"leg2","mesh":"leg_m","material":"wood","translation":[-0.55,0.35,-0.35]}"#,
            r#"{"op":"node.create","id":"floor_crate","mesh":"box","material":"wood","translation":[2,0.2,0]}"#,
        ])
        .unwrap();
        assert_eq!(codes(&s), vec![], "a well-built scene is clean");

        apply_all(&mut s, &[
            r#"{"op":"node.create","id":"sunk_in","mesh":"box","material":"wood","translation":[0,0.85,0]}"#,
            r#"{"op":"node.create","id":"float","mesh":"box","material":"wood","translation":[-2,0.5,0]}"#,
            r#"{"op":"node.create","id":"under","mesh":"box","material":"wood","translation":[-3,0,0]}"#,
            r#"{"op":"node.create","id":"dup","mesh":"box","translation":[2,0.2,0]}"#,
        ])
        .unwrap();
        let report = crate::check(&s, &Default::default()).unwrap();
        let found: Vec<(&str, Vec<&str>)> = report
            .issues
            .iter()
            .map(|i| {
                (
                    i.code.as_str(),
                    i.nodes.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            found,
            vec![
                ("COINCIDENT", vec!["floor_crate", "dup"]),
                ("INTERSECTING", vec!["top", "sunk_in"]),
                ("FLOATING", vec!["float"]),
                ("BELOW_FLOOR", vec!["under"]),
                ("DEFAULT_MATERIAL", vec!["dup"]),
            ]
        );
        assert_eq!(
            report.issues[0].severity,
            engine3d_protocol::Severity::Error
        );
        // Apply every suggested fix, delete the duplicate: nothing left.
        let mut ch = Changes::default();
        for (i, op) in report.issues.iter().flat_map(|i| &i.fix).enumerate() {
            apply_op(&mut s, op, i, &mut ch).unwrap();
        }
        apply_all(&mut s, &[r#"{"op":"node.delete","id":"dup"}"#]).unwrap();
        assert_eq!(codes(&s), vec![]);
        let pose = Pose::evaluate(&s, None);
        assert!((pose.node_bounds(&s, "sunk_in").unwrap().min.y - 0.75).abs() < 1e-9);

        // Animated nodes may leave the floor; tiny and open meshes are reported.
        apply_all(&mut s, &[
            r#"{"op":"node.create","id":"jump","mesh":"box","material":"wood","translation":[5,1,0]}"#,
            r#"{"op":"track.set","node":"jump","path":"translation","keys":[[0,[5,1,0]],[10,[5,2,0]]]}"#,
            r#"{"op":"node.create","id":"speck","mesh":"box","material":"wood","translation":[9,0.2,0],"scale":[0.001,0.001,0.001]}"#,
        ])
        .unwrap();
        assert_eq!(
            codes(&s),
            vec![("TINY".to_owned(), vec!["speck".to_owned()])]
        );
    }

    #[test]
    fn a_mesh_can_be_deleted_once_no_node_uses_it() {
        let mut s = Scene::default();
        let old = r#"{"op":"mesh.box","id":"old"}"#;
        apply_all(&mut s, &[old, r#"{"op":"mesh.box","id":"new"}"#]).unwrap();
        let before = s.clone();
        let node = r#"{"op":"node.create","id":"n","mesh":"old"}"#;
        apply_all(&mut s, &[node]).unwrap();
        let delete = r#"{"op":"mesh.delete","id":"old"}"#;
        let e = apply_all(&mut s, &[delete]).unwrap_err();
        assert_eq!(
            (e.code, e.path.as_deref()),
            (ErrorCode::InUse, Some("/ops/0/id"))
        );
        assert!(e.message.contains("'n'"), "{}", e.message);
        let swap = r#"{"op":"node.update","id":"n","mesh":"new"}"#;
        apply_all(&mut s, &[swap, delete]).unwrap();
        assert!(!s.meshes.contains_key("old"));
        let e = apply_all(&mut s, &[delete]).unwrap_err();
        assert_eq!(e.code, ErrorCode::UnknownMesh);
        // The ID is free again, and the scene is as if the mesh had never gone.
        apply_all(&mut s, &[r#"{"op":"node.delete","id":"n"}"#, old]).unwrap();
        assert_eq!(s.state_hash(), before.state_hash());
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
    fn axis_angle_rotations_on_nodes_and_tracks() {
        let mut s = Scene::default();
        apply_all(
            &mut s,
            &[
                r#"{"op":"node.create","id":"a","rotation_axis_angle_deg":[0,2,0,90]}"#,
                r#"{"op":"node.create","id":"b","rotation_euler_deg":[0,90,0]}"#,
                // Two full turns about a tilted axis, then a change of axis.
                r#"{"op":"node.create","id":"spin"}"#,
                r#"{"op":"track.set","node":"spin","path":"rotation_axis_angle_deg","keys":[
              [0,[1,1,0,0]],[120,[1,1,0,720]],[150,[0,0,1,90]]]}"#,
            ],
        )
        .unwrap();
        let a = DQuat::from_array(s.nodes["a"].local.rotation);
        let b = DQuat::from_array(s.nodes["b"].local.rotation);
        assert!(a.dot(b).abs() > 1.0 - 1e-12, "{a:?} vs {b:?}");

        let track = &s.tracks[&("spin".to_owned(), engine3d_protocol::TrackPath::Rotation)];
        assert_eq!(
            track.keys.len(),
            10,
            "720 degrees in eight 90-degree spans, then one slerp span"
        );
        let axis = glam::DVec3::new(1.0, 1.0, 0.0).normalize();
        for (frame, deg) in [(15.0, 90.0), (45.0, 270.0), (60.0, 360.0), (105.0, 630.0)] {
            let q = DQuat::from_mat4(&Pose::evaluate(&s, Some(frame)).world["spin"]);
            let expect = DQuat::from_axis_angle(axis, f64::to_radians(deg));
            assert!(
                q.dot(expect).abs() > 1.0 - 1e-9,
                "frame {frame}: {q:?} vs {deg}"
            );
        }
        let q = DQuat::from_mat4(&Pose::evaluate(&s, Some(150.0)).world["spin"]);
        assert!(q.dot(DQuat::from_rotation_z(90f64.to_radians())).abs() > 1.0 - 1e-9);

        for (bad, path) in [
            (
                r#"{"op":"node.create","id":"z","rotation_axis_angle_deg":[0,0,0,90]}"#,
                "/ops/0/rotation_axis_angle_deg",
            ),
            (
                r#"{"op":"node.create","id":"z","rotation_euler_deg":[0,1,0],"rotation_axis_angle_deg":[0,1,0,1]}"#,
                "/ops/0/rotation",
            ),
            (
                r#"{"op":"track.set","node":"a","path":"rotation_axis_angle_deg","keys":[[0,[0,1,0]]]}"#,
                "/ops/0/keys/0/1",
            ),
        ] {
            let e = apply_all(&mut s.clone(), &[bad]).unwrap_err();
            assert_eq!(e.code, ErrorCode::InvalidValue, "{bad}");
            assert_eq!(e.path.as_deref(), Some(path), "{bad}");
        }
    }

    /// A ringed cylinder from y=0 to y=2 bound to a shoulder at the origin and an elbow at
    /// y=1; the elbow bends a quarter turn about +Z between frames 0 and 30.
    fn arm() -> Scene {
        let mut s = Scene::default();
        apply_all(&mut s, &[
            r#"{"op":"mesh.cylinder","id":"tube","radius":0.1,"height":2,"segments":12,"rings":16}"#,
            r#"{"op":"node.create","id":"shoulder"}"#,
            r#"{"op":"node.create","id":"elbow","parent":"shoulder","translation":[0,1,0]}"#,
            r#"{"op":"node.create","id":"arm","mesh":"tube","translation":[0,1,0]}"#,
            r#"{"op":"skin.create","id":"arm_skin","node":"arm","joints":["shoulder","elbow"]}"#,
            r#"{"op":"track.set","node":"elbow","path":"rotation_euler_deg","keys":[[0,[0,0,0]],[30,[0,0,90]]]}"#,
        ])
        .unwrap();
        s
    }

    #[test]
    fn skin_bind_pose_is_identity() {
        let s = arm();
        assert_eq!(s.nodes["arm"].skin.as_deref(), Some("arm_skin"));
        let pose = Pose::evaluate(&s, Some(0.0));
        let pts = pose.skinned_positions(&s, "arm").unwrap();
        for (p, v) in pts.iter().zip(&s.meshes["tube"].mesh.positions) {
            let expect = glam::DVec3::new(v[0], v[1] + 1.0, v[2]);
            assert!((*p - expect).length() < 1e-6, "{p} vs {expect}");
        }
        for w in s.skins["arm_skin"].weights.iter() {
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn skin_follows_the_elbow_at_full_and_halfway_poses() {
        let s = arm();
        let mesh = &s.meshes["tube"].mesh;
        for (frame, deg) in [(30.0, 90.0f64), (15.0, 45.0)] {
            let pose = Pose::evaluate(&s, Some(frame));
            let elbow = pose.world["elbow"].w_axis.truncate();
            assert!((elbow - glam::DVec3::new(0.0, 1.0, 0.0)).length() < 1e-12);
            let rot = glam::DMat4::from_rotation_z(deg.to_radians());
            let pts = pose.skinned_positions(&s, "arm").unwrap();
            for (p, v) in pts.iter().zip(&mesh.positions) {
                let rest = glam::DVec3::new(v[0], v[1] + 1.0, v[2]);
                if rest.y > 1.9 {
                    // The tip follows the elbow rigidly.
                    let expect = elbow + rot.transform_vector3(rest - elbow);
                    assert!(
                        (*p - expect).length() < 2e-3,
                        "frame {frame}: {p} vs {expect}"
                    );
                }
                if rest.y < 0.1 {
                    assert!((*p - rest).length() < 2e-3, "the base stays put");
                }
            }
            // Inspect bounds are of the deformed mesh.
            let b = pose.node_bounds(&s, "arm").unwrap();
            let tip_x = -deg.to_radians().sin();
            assert!(
                (b.min.x - (tip_x - 0.1 * deg.to_radians().cos())).abs() < 5e-3,
                "{b:?}"
            );
        }
    }

    #[test]
    fn skin_errors_and_lifecycle() {
        let mut s = arm();
        let e = apply_all(
            &mut s,
            &[r#"{"op":"node.delete","id":"shoulder","recursive":true}"#],
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InUse);
        let e = apply_all(
            &mut s,
            &[
                r#"{"op":"mesh.box","id":"b"}"#,
                r#"{"op":"node.update","id":"arm","mesh":"b"}"#,
            ],
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidValue);
        assert_eq!(e.path.as_deref(), Some("/ops/1/mesh"));
        let e = apply_all(&mut s, &[r#"{"op":"skin.create","id":"s2","node":"arm","joints":["elbow"],"weights":[[[0,1]]]}"#]).unwrap_err();
        assert_eq!(e.path.as_deref(), Some("/ops/0/weights"));
        let e = apply_all(
            &mut s,
            &[r#"{"op":"skin.create","id":"s2","node":"arm","joints":["elbow","elbow"]}"#],
        )
        .unwrap_err();
        assert_eq!(e.path.as_deref(), Some("/ops/0/joints/1"));
        let e = apply_all(
            &mut s,
            &[r#"{"op":"skin.create","id":"s2","node":"arm","joints":["elbw"]}"#],
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::UnknownNode);
        assert_eq!(e.candidates, vec!["elbow"]);
        let e = apply_all(&mut s, &[r#"{"op":"node.pattern","id":"arm","pattern":{"kind":"linear","count":2,"step":[1,0,0]}}"#]).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidValue);
        // make_unique keeps the content, so the skin still fits.
        apply_all(
            &mut s,
            &[r#"{"op":"node.make_unique","id":"arm","mesh":"tube2"}"#],
        )
        .unwrap();
        assert!(Pose::evaluate(&s, Some(30.0))
            .skinned_positions(&s, "arm")
            .is_some());
        apply_all(
            &mut s,
            &[
                r#"{"op":"skin.delete","id":"arm_skin"}"#,
                r#"{"op":"node.delete","id":"shoulder","recursive":true}"#,
            ],
        )
        .unwrap();
        assert_eq!(s.nodes["arm"].skin, None);
        assert!(
            !serde_json::to_string(&s).unwrap().contains("skin"),
            "no skin keys without skins"
        );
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
