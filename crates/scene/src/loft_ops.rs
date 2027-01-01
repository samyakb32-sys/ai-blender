//! `mesh.loft`: one surface through several cross-sections.

use super::super::{finite, finite3, new_id, Changes, Ctx};
use super::physics_ops::{invalid, vector};
use super::{in_range, insert_along, OUT_OF_RANGE};
use crate::model::Scene;
use engine3d_geometry::loft::{loft, Cap, Loft, Section, Shape};
use engine3d_protocol::{self as p, ErrorInfo};
use glam::{DVec2, DVec3};

const MAX_SECTIONS: usize = 500;
const MAX_POINTS: usize = 1000;
const MAX_FACES: usize = 2_000_000;

pub fn mesh_loft(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshLoft,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    let count = o.sections.len();
    let sheet = o.sheet.unwrap_or(false);
    let closed = o.closed.unwrap_or(false);
    let least = if closed { 3 } else { 2 };
    if !(least..=MAX_SECTIONS).contains(&count) {
        let m = format!("needs {least} to {MAX_SECTIONS} sections, got {count}");
        return Err(bad("sections", m));
    }
    for (field, end) in [("start", o.start), ("end", o.end)] {
        if end.is_some_and(|e| e != p::LoftEnd::Open) && (sheet || closed) {
            let what = if sheet { "a sheet" } else { "a closed ring" };
            let text = format!("{what} has no ends to close: leave {field} out");
            return Err(bad(field, text));
        }
    }
    let steps = o.steps.unwrap_or(12);
    if !(1..=64).contains(&steps) {
        return Err(bad("steps", format!("steps must be 1..=64, got {steps}")));
    }
    let sides = o.sides.unwrap_or(48);
    if !(8..=512).contains(&sides) {
        return Err(bad("sides", format!("sides must be 8..=512, got {sides}")));
    }
    let direction = |field: &str, d: Option<[f64; 3]>| -> Result<Option<DVec3>, ErrorInfo> {
        let Some(d) = d else { return Ok(None) };
        let d = vector(cx, field, d, 1e6)?;
        if d.length() < 1e-6 {
            return Err(bad(field, "give a direction".into()));
        }
        Ok(Some(d.normalize()))
    };
    let facing = direction("facing", o.facing)?;
    let smooth = o.smooth.unwrap_or(true);
    let mut around = sides as usize;
    let mut sections = Vec::with_capacity(count);
    for (i, s) in o.sections.iter().enumerate() {
        let name = |field: &str| format!("sections/{i}/{field}");
        finite3(cx, &name("at"), s.at)?;
        let shape = match (&s.size, &s.outline) {
            (Some(size), None) => {
                if sheet {
                    let m = "a sheet is made of lines: give `outline`".to_owned();
                    return Err(bad(&name("size"), m));
                }
                let size = match size {
                    p::LoftSize::One(d) => [*d, *d],
                    p::LoftSize::Two(d) => *d,
                };
                for d in size {
                    finite(cx, &name("size"), d)?;
                }
                let tip = size == [0.0, 0.0] && !closed && (i == 0 || i == count - 1);
                if !tip && size.iter().any(|d| *d <= 0.0) {
                    let m = "sizes must be above 0; only the first and last section may be a tip with size 0";
                    return Err(bad(&name("size"), m.into()));
                }
                let round = finite(cx, &name("round"), s.round.unwrap_or(1.0))?;
                if !(0.0..=1.0).contains(&round) {
                    return Err(bad(
                        &name("round"),
                        format!("round must be 0 to 1, got {round}"),
                    ));
                }
                Shape::Size {
                    size: DVec2::from_array(size),
                    round,
                }
            }
            (None, Some(points)) => {
                let least = if sheet { 2 } else { 3 };
                if !(least..=MAX_POINTS).contains(&points.len()) {
                    let m = format!("needs {least} to {MAX_POINTS} points, got {}", points.len());
                    return Err(bad(&name("outline"), m));
                }
                for (k, v) in points.iter().enumerate() {
                    finite(cx, &name(&format!("outline/{k}")), v[0])?;
                    finite(cx, &name(&format!("outline/{k}")), v[1])?;
                }
                if s.round.is_some() {
                    let m = "round goes with size".to_owned();
                    return Err(bad(&name("round"), m));
                }
                around =
                    around.max(points.len() * if o.smooth_outline == Some(true) { 6 } else { 1 });
                Shape::Points(points)
            }
            _ => {
                let m = "give either `size` or `outline`".to_owned();
                return Err(bad(&format!("sections/{i}"), m));
            }
        };
        sections.push(Section {
            at: DVec3::from_array(s.at),
            shape,
            facing: direction(&name("facing"), s.facing)?.or(facing),
            turn_deg: finite(cx, &name("turn_deg"), s.turn_deg.unwrap_or(0.0))?,
            sharp: !smooth || s.sharp.unwrap_or(false),
        });
    }
    // Straight pieces that turn need their rows too.
    let turns = o.sections.iter().any(|s| s.turn_deg.unwrap_or(0.0) != 0.0);
    let steps = if smooth || turns { steps } else { 1 };
    let faces = (count * steps as usize + 20) * around;
    if faces > MAX_FACES {
        let m = format!("this would make about {faces} faces; the limit is {MAX_FACES}");
        return Err(bad("sections", m).with_hint("Use fewer steps or sides."));
    }
    let cap = |c: Option<p::LoftEnd>| match c {
        None | Some(p::LoftEnd::Flat) => Cap::Flat,
        Some(p::LoftEnd::Round) => Cap::Round,
        Some(p::LoftEnd::Open) => Cap::Open,
    };
    let shape = Loft {
        sections,
        closed,
        sheet,
        smooth_outline: o.smooth_outline.unwrap_or(false),
        up: direction("up", o.up)?,
        steps: steps as usize,
        sides: sides as usize,
        start: cap(o.start),
        end: cap(o.end),
    };
    let (mesh, folds) = loft(&shape).map_err(|e| bad(&e.field, e.message))?;
    if let Some(i) = folds {
        ch.warnings.push(format!(
            "'{}' folds into itself near section {i}: the bend there is tighter than the section \
             is wide. Spread the sections out, make them smaller, or give them a `facing`",
            o.id
        ));
    }
    if !in_range(&mesh) {
        return Err(bad("", OUT_OF_RANGE.into()));
    }
    insert_along(scene, &o.id, mesh, None, ch);
    Ok(())
}
