//! Other programs write an object with several materials as several pieces. Here they become one
//! mesh again, whose faces have their materials by tag.

use crate::document::{Document, GMaterial, GMesh, GPrim};
use engine3d_geometry::{Face, Mesh};
use std::collections::{BTreeMap, BTreeSet, HashMap};

impl Document {
    pub fn join_pieces(&mut self) {
        for m in &mut self.meshes {
            join(m, &self.materials);
        }
    }
}

/// The materials of a piece's faces by tag, if every face has a tag.
fn tags(p: &GPrim) -> Option<BTreeMap<&str, Option<usize>>> {
    let mut out = BTreeMap::new();
    for f in &p.mesh.faces {
        let t = f.tag.as_deref()?;
        let own = p.by_tag.iter().find(|x| x.0 == t).map(|x| x.1);
        out.insert(t, own.or(p.material));
    }
    Some(out)
}

fn join(m: &mut GMesh, materials: &[GMaterial]) {
    let all = &m.primitives;
    let Some(first) = all.iter().find(|p| !p.mesh.faces.is_empty()) else {
        return;
    };
    let times = |p: &GPrim| -> Vec<u64> { p.moves.iter().map(|m| m.0.to_bits()).collect() };
    let same = |p: &GPrim| {
        p.skin_weights.is_some() == first.skin_weights.is_some()
            && p.shapes.len() == first.shapes.len()
            && times(p) == times(first)
    };
    if all.len() < 2 || !all.iter().all(|p| p.mesh.faces.is_empty() || same(p)) {
        return;
    }
    // Their tags stay if they tell the pieces apart; else each is called as its material.
    let mut known: BTreeMap<&str, Option<usize>> = BTreeMap::new();
    let mut apart = true;
    for p in all {
        match tags(p) {
            Some(own) => {
                for (t, m) in own {
                    apart &= *known.entry(t).or_insert(m) == m;
                }
            }
            None => apart = false,
        }
    }
    if !apart && all.iter().any(|p| !p.by_tag.is_empty()) {
        return;
    }
    let mut names: BTreeMap<Option<usize>, String> = BTreeMap::new();
    if !apart {
        let mut used = BTreeSet::new();
        for p in all {
            names.entry(p.material).or_insert_with(|| {
                let own = p.material.and_then(|i| materials.get(i)?.name.clone());
                let mut name = own.filter(|n| !n.is_empty()).unwrap_or_else(|| {
                    p.material
                        .map_or("plain".to_owned(), |i| format!("material{i}"))
                });
                while !used.insert(name.clone()) {
                    name.push('_');
                }
                name
            });
        }
    }
    let mut pieces = std::mem::take(&mut m.primitives);
    pieces.retain(|p| !p.mesh.faces.is_empty());
    // The one without a material first: the node has none then, and the others have theirs by tag.
    if let Some(i) = pieces.iter().position(|p| p.material.is_none()) {
        let p = pieces.remove(i);
        pieces.insert(0, p);
    }
    let base = pieces[0].material;
    let colored = pieces.iter().any(|p| !p.mesh.colors.is_empty());
    let deg = pieces[0].mesh.smooth_deg;
    let deg = deg.filter(|_| pieces.iter().all(|p| p.mesh.smooth_deg == deg));
    let mut out = GPrim {
        mesh: Mesh {
            positions: Vec::new(),
            faces: Vec::new(),
            colors: Vec::new(),
            smooth_deg: deg,
        },
        material: base,
        by_tag: Vec::new(),
        skin_weights: pieces[0].skin_weights.is_some().then(Vec::new),
        normals: Vec::new(),
        shapes: vec![Vec::new(); pieces[0].shapes.len()],
        moves: pieces[0].moves.iter().map(|m| (m.0, Vec::new())).collect(),
    };
    let mut by_tag: BTreeMap<String, usize> = BTreeMap::new();
    let mut place: HashMap<Vec<u64>, u32> = HashMap::new();
    for p in &pieces {
        // Points that are the same in every way are one.
        let number: Vec<u32> = (0..p.mesh.positions.len())
            .map(|i| {
                let color = p.mesh.colors.get(i).copied().unwrap_or([1.0; 3]);
                let bits = |v: &[f32; 3]| v.map(|v| u64::from((v + 0.0).to_bits()));
                let mut key: Vec<u64> = (p.mesh.positions[i].iter())
                    .map(|v| (v + 0.0).to_bits())
                    .collect();
                key.extend(bits(&color));
                for s in p.shapes.iter().chain(p.moves.iter().map(|m| &m.1)) {
                    key.extend(bits(&s[i]));
                }
                for (j, w) in p.skin_weights.iter().flat_map(|w| &w[i]) {
                    key.extend([u64::from(*j), w.to_bits()]);
                }
                let next = out.mesh.positions.len() as u32;
                *place.entry(key).or_insert_with(|| {
                    out.mesh.positions.push(p.mesh.positions[i]);
                    if colored {
                        out.mesh.colors.push(color);
                    }
                    for (to, s) in out.shapes.iter_mut().zip(&p.shapes) {
                        to.push(s[i]);
                    }
                    for (to, m) in out.moves.iter_mut().zip(&p.moves) {
                        to.1.push(m.1[i]);
                    }
                    if let (Some(to), Some(w)) = (&mut out.skin_weights, &p.skin_weights) {
                        to.push(w[i].clone());
                    }
                    next
                })
            })
            .collect();
        for (fi, f) in p.mesh.faces.iter().enumerate() {
            let own = p.normals.get(fi).into_iter().flatten();
            let own = own.map(|(i, n)| (number[*i as usize], *n));
            out.normals.push(own.collect());
            let tag = names.get(&p.material).or(f.tag.as_ref()).cloned();
            let own = p.by_tag.iter().find(|x| f.tag.as_ref() == Some(&x.0));
            let own = own.map(|x| x.1).or(p.material);
            if let (Some(t), Some(m)) = (&tag, own.filter(|_| own != base)) {
                by_tag.insert(t.clone(), m);
            }
            out.mesh.faces.push(Face {
                indices: f.indices.iter().map(|i| number[*i as usize]).collect(),
                uvs: f.uvs.clone(),
                tag,
            });
        }
    }
    out.by_tag = by_tag.into_iter().collect();
    m.primitives = vec![out];
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(z: f64, material: Option<usize>) -> GPrim {
        let mut mesh = Mesh::cuboid([1.0; 3]);
        mesh.faces
            .retain(|f| (f.tag.as_deref() == Some("front")) == (z > 0.0));
        mesh.faces.iter_mut().for_each(|f| f.tag = None);
        GPrim {
            mesh,
            material,
            by_tag: Vec::new(),
            skin_weights: None,
            normals: Vec::new(),
            shapes: Vec::new(),
            moves: Vec::new(),
        }
    }

    #[test]
    fn pieces_become_one_closed_mesh() {
        let mut m = GMesh {
            primitives: vec![piece(-1.0, Some(0)), piece(1.0, None)],
            ..Default::default()
        };
        join(&mut m, &[]);
        assert_eq!(m.primitives.len(), 1);
        let p = &m.primitives[0];
        assert_eq!(p.mesh.positions.len(), 8);
        assert!(p.mesh.topology().closed_manifold);
        assert_eq!(
            (p.material, &p.by_tag[..]),
            (None, &[("material0".to_owned(), 0)][..])
        );
        let tagged = |t: &str| {
            p.mesh
                .faces
                .iter()
                .filter(|f| f.tag.as_deref() == Some(t))
                .count()
        };
        assert_eq!((tagged("plain"), tagged("material0")), (1, 5));
    }

    #[test]
    fn what_moves_in_other_ways_stays_apart() {
        let mut other = piece(1.0, None);
        other.shapes = vec![vec![[0.0; 3]; 8]];
        let mut m = GMesh {
            primitives: vec![piece(-1.0, Some(0)), other],
            ..Default::default()
        };
        join(&mut m, &[]);
        assert_eq!(m.primitives.len(), 2);
    }
}
