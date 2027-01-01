//! What a web page of a scene starts with.

use engine3d_formats::web::Page;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use engine3d_scene::{Light, Scene};

/// Above this a phone takes long to open it.
const HEAVY: usize = 40_000_000;

/// Whether the sun shines.
pub(crate) fn sunny(scene: &Scene) -> bool {
    let sun = |l: &Light| matches!(l, Light::Directional { lux, moon: None, .. } if *lux > 5000.0);
    scene.lights.values().any(|l| sun(l))
}

pub(crate) fn page(
    scene: &Scene,
    asked: Option<&p::WebPage>,
    name: &str,
) -> Result<Page, ErrorInfo> {
    let asked = asked.cloned().unwrap_or_default();
    let render = scene.render.as_deref().cloned().unwrap_or_default();
    if let Some(c) = &asked.camera {
        if !scene.cameras.contains_key(c) {
            let m = format!("no camera named '{c}'");
            return Err(ErrorInfo::new(ErrorCode::UnknownCamera, m).with_path("/page/camera"));
        }
    }
    let sky = match asked.preset.as_deref() {
        Some("sky") => true,
        Some("studio") => false,
        Some(_) => {
            let m = "a page is lit by `studio` or `sky`; the scene's own lights come with it";
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/page/preset"));
        }
        None => match render.preset.as_deref() {
            Some("sky") => true,
            Some(_) => false,
            // As bright as the sun outdoors.
            None => sunny(scene),
        },
    };
    if let Some(c) = asked.background {
        if c.iter().any(|v| !(0.0..=1.0).contains(v)) {
            let m = "background is linear RGB, each 0 to 1";
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/page/background"));
        }
    }
    Ok(Page {
        title: asked.title.unwrap_or_else(|| name.to_owned()),
        camera: asked.camera.or(render.camera),
        sky,
        background: asked.background.or(render.background),
        ground: asked.ground.or(render.ground).unwrap_or(true),
        exposure: None,
        views: Vec::new(),
        spin: asked.spin,
        tone: match render.tonemap.as_deref() {
            Some("neutral") => 1,
            Some("standard") => 2,
            _ => 0,
        },
    })
}

/// With what is known of its light.
pub(crate) fn lit(page: Page, found: &engine3d_scene::lit::Found) -> Page {
    let view = |v: &engine3d_scene::lit::View| (v.at, v.light.clone());
    Page {
        exposure: Some(1.0),
        tone: if page.tone == 0 { 3 } else { page.tone },
        views: found.views.iter().map(view).collect(),
        ..page
    }
}

/// The page is packed: what the plain file weighs says nothing about it.
pub(crate) fn weigh(warnings: &mut Vec<String>, bytes: usize) {
    let big = warnings
        .iter()
        .position(|w| w.contains(" MB; the largest meshes: "));
    let big = big.map(|k| warnings.remove(k));
    if bytes > HEAVY {
        let what = big.as_deref().and_then(|w| w.split_once("; "));
        warnings.push(format!(
            "the page is {} MB: phones take long to open it; {}",
            bytes / 1_000_000,
            what.map_or("smaller textures make it lighter", |w| w.1)
        ));
    }
}
