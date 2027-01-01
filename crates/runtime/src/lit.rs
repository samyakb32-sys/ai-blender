//! `baked_light`: a scene whose still things carry their light in pictures.

use crate::{meter, Baked, OutputResult, Runtime};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use engine3d_scene::model::Camera;
use engine3d_scene::{lit, Scene};
use std::sync::Arc;

/// Places from which a page knows what is around, at most.
const VIEWS: usize = 12;

impl Runtime {
    /// The scene with its light, and what was found of it.
    pub(crate) fn lit(
        &self,
        scene: &Scene,
        req: &p::ExportRequest,
        how: &p::BakeLight,
        result: &mut OutputResult,
    ) -> Result<(Scene, lit::Found), ErrorInfo> {
        let bad = |field: &str, m: String| {
            ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/baked_light{field}"))
        };
        let size = how.size.unwrap_or(2048);
        if !(256..=4096).contains(&size) {
            return Err(bad(
                "/size",
                format!("size must be 256 to 4096, got {size}"),
            ));
        }
        let maps = how.maps.unwrap_or(4);
        if !(1..=8).contains(&maps) {
            return Err(bad("/maps", format!("maps must be 1 to 8, got {maps}")));
        }
        let samples = how.samples.unwrap_or(24);
        if !(4..=1024).contains(&samples) {
            let m = format!("samples must be 4 to 1024, got {samples}");
            return Err(bad("/samples", m));
        }
        let frame = how.frame.unwrap_or(0.0);
        if !frame.is_finite() || frame.abs() > 1e6 {
            return Err(bad("/frame", "frame is out of range".into()));
        }
        let mut plan = lit::plan(scene, size as usize & !1, maps as usize, frame)
            .map_err(|m| bad("", m).with_hint("Only solid things that stand still keep light."))?;

        // A picture is drawn along with it, which tells how bright it all should be.
        let settings = scene.render.as_deref().cloned().unwrap_or_default();
        let asked = req.page.as_ref().and_then(|p| p.camera.clone());
        let known = asked.or(settings.camera.clone());
        let known = known.or_else(|| scene.cameras.keys().next().cloned());
        let camera = match known.filter(|c| scene.cameras.contains_key(c)) {
            Some(c) => c,
            None => {
                let name = "baked_light".to_owned();
                let eye = overview(&plan.spots);
                plan.scene.cameras.insert(name.clone(), Arc::new(eye));
                name
            }
        };
        let of_page = req.page.as_ref().and_then(|p| p.preset.clone());
        let preset = how.preset.clone().or(of_page).or(settings.preset.clone());
        let preset = preset.unwrap_or_else(|| {
            let sky = crate::web::sunny(scene) || settings.clouds.is_some();
            if sky { "sky" } else { "studio" }.to_owned()
        });
        let ask = serde_json::json!({
            "camera": camera, "size": [64, 48], "quality": "final", "samples": 4,
            "preset": preset, "frames": [frame.round() as i64],
        });
        let ask: p::RenderRequest = serde_json::from_value(ask)
            .map_err(|e| ErrorInfo::new(ErrorCode::Internal, e.to_string()))?;
        let mut ask = settings.fill(&ask);
        ask.labels = None;
        ask.drawn = None;
        let page = req.format == p::ExportFormat::Html;
        let baked = Arc::new(Baked {
            spots: std::mem::take(&mut plan.spots),
            samples,
            views: if page { VIEWS } else { 0 },
            ..Baked::default()
        });
        let mut last = meter::Last {
            baked: Some(baked.clone()),
            ..Default::default()
        };
        let frames = [frame.round() as i64];
        let drawn = self.pictures(&plan.scene, &ask, &frames, &[frame], &mut last, result)?;
        result.warnings.extend(drawn.warnings);
        drop(last);
        let Some(found) = baked.take() else {
            let m = "there is too much here to find its light";
            return Err(bad("", m.into()).with_hint("Name the `nodes` that matter."));
        };
        plan.spots = match Arc::try_unwrap(baked) {
            Ok(b) => b.spots,
            Err(b) => b.spots.clone(),
        };
        let (made, told) = plan
            .finish(scene, &found)
            .map_err(|m| ErrorInfo::new(ErrorCode::Internal, m))?;
        result.warnings.extend(told);
        Ok((made, found))
    }
}

/// From a corner above, with everything in the picture.
fn overview(spots: &[lit::Spot]) -> Camera {
    let (mut lo, mut hi) = (glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY);
    for s in spots {
        let p = glam::Vec3::from_array(s.at);
        (lo, hi) = (lo.min(p), hi.max(p));
    }
    let (middle, r) = (((lo + hi) / 2.0).as_dvec3(), f64::from((hi - lo).length()));
    let eye = middle + glam::DVec3::new(0.5, 0.45, 0.75).normalize() * (r * 1.6).max(0.01);
    Camera {
        eye: eye.to_array(),
        target: middle.to_array(),
        near: (r * 0.01).max(1e-4),
        far: (r * 10.0).max(1.0),
        up: [0.0, 1.0, 0.0],
        vertical_fov_deg: 45.0,
        ortho_height: None,
        moves: Vec::new(),
        even: false,
        gentle: false,
        filmed: false,
        shift: [0.0; 2],
        upright: false,
    }
}
