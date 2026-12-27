//! Pictures that cut a thing open: what is cut away throws no shadow into them.

use engine3d_geometry::Aabb;
use engine3d_scene::model::Camera;
use engine3d_scene::{constrain, Pose, Scene};
use glam::DVec3;
use std::sync::Arc;

/// The scene without what stands wholly before the cut of every camera at every one of `times`;
/// none if that is nothing. A roof above a plan is gone, a wall that is cut through stays.
pub fn without_cut_away(scene: &Scene, cameras: &[String], times: &[f64]) -> Option<Scene> {
    let cut = |c: &Camera| c.ortho_height.is_some() && c.near > 0.0;
    let all = cameras.iter().all(|c| cut(&scene.cameras[c.as_str()]));
    if !all || cameras.is_empty() {
        return None;
    }
    let roots = || {
        let top = scene.nodes.iter().filter(|(_, n)| n.parent.is_none());
        top.map(|(id, _)| id.as_str())
    };
    let mut away: Option<Vec<&str>> = None;
    for t in times {
        let pose = Pose::try_evaluate_nodes(scene, Some(*t), &scene.nodes_in_order()).ok()?;
        let views = constrain::solve_views(scene, &pose).ok()?;
        for c in cameras {
            let own = &scene.cameras[c.as_str()];
            let camera = views.cameras.get(c).unwrap_or(own);
            let mut now = Vec::new();
            match &away {
                None => roots().for_each(|r| {
                    gather(scene, &pose, camera, r, &mut now);
                }),
                // Those that stood before it so far, or what is left of them.
                Some(ids) => ids.iter().for_each(|r| {
                    gather(scene, &pose, camera, r, &mut now);
                }),
            }
            if now.is_empty() {
                return None;
            }
            away = Some(now);
        }
    }
    let mut left = scene.clone();
    for id in away? {
        Arc::make_mut(left.nodes.get_mut(id)?).visible = false;
    }
    Some(left)
}

/// Adds the topmost nodes that are wholly before the cut with all below them. Whether this one
/// is, or none if there is nothing to see of it.
fn gather<'a>(
    scene: &'a Scene,
    pose: &Pose,
    camera: &Camera,
    id: &'a str,
    away: &mut Vec<&'a str>,
) -> Option<bool> {
    let node = scene.nodes.get(id).filter(|n| n.visible)?;
    let own = pose.node_bounds(scene, id).filter(|b| !b.is_empty());
    let mut whole = own.map(|b| before(camera, &b));
    let from = away.len();
    for child in &node.children {
        if let Some(is) = gather(scene, pose, camera, child, away) {
            whole = Some(whole.unwrap_or(true) && is);
        }
    }
    if whole == Some(true) {
        away.truncate(from);
        away.push(id);
    }
    whole
}

fn before(camera: &Camera, b: &Aabb) -> bool {
    let (eye, ahead) = (DVec3::from_array(camera.eye), camera.ahead());
    let half = (b.max - b.min) * 0.5;
    let deep = (b.center() - eye).dot(ahead) + half.dot(ahead.abs());
    deep <= camera.near + 1e-6
}
