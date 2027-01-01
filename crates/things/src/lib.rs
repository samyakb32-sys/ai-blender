//! Ready-made furniture, vehicles and buildings: solids, paints and the parts that move, made
//! from a kind, a size and a few colours. Everything stands on y = 0 about the origin and faces
//! +Z. Knows nothing of scenes, files or GPUs.

mod buildings;
pub mod city;
mod furniture;
pub mod home;
mod household;
pub mod kit;
mod party;
pub mod plan;
mod props;
pub mod traffic;
mod travel;
mod vehicles;

pub use kit::{Group, Kit, Paint, Picture};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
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
    Counter,
    Kitchen,
    Fridge,
    Stove,
    WashingMachine,
    Washbasin,
    Toilet,
    Bathtub,
    Television,
    Laptop,
    Phone,
    Cup,
    Glass,
    Bottle,
    Plate,
    Bowl,
    Tray,
    Vase,
    PottedPlant,
    Book,
    Picture,
    Clock,
    Rug,
    Pillow,
    PendantLamp,
    Bin,
    Fence,
    TrafficLight,
    Parasol,
    Curtains,
    Blanket,
    Basket,
    Backdrop,
    Bicycle,
    Airplane,
    SmallPlane,
    Helicopter,
    HotAirBalloon,
    Rocket,
    Tent,
    Balloons,
    Gift,
    Cake,
    Guitar,
    WallShelf,
    CoatRack,
    Boots,
    Teddy,
    ToyBlocks,
    Fireplace,
    Monitor,
    Candle,
    Crate,
    Barrel,
    Chest,
    TrafficCone,
    Ladder,
}

/// What was asked for. `None` is as usual for the kind.
#[derive(Debug, Clone)]
pub struct Look {
    pub kind: Kind,
    /// Width, height and depth in metres.
    pub size: Option<[f64; 3]>,
    pub color: Option<[f64; 3]>,
    pub second: Option<[f64; 3]>,
    pub floors: Option<u32>,
    pub lit: bool,
    /// A room's: closed above, and towards +Z.
    pub ceiling: bool,
    pub front: bool,
    pub seed: u64,
}

/// What to tell of a thing, with `{}` for its name.
#[derive(Debug, Default, Clone)]
pub struct Notes {
    pub moves: Vec<String>,
    /// Where its lamp shines from: place, lumens, radius.
    pub light: Option<([f64; 3], f64, f64)>,
    /// Where one can sit, on top of the seat.
    pub seats: Vec<[f64; 3]>,
    /// Storeys it got: a house has no sixty.
    pub floors: Option<usize>,
}

/// The usual size, for what has parts of a fixed thickness; the others stretch.
fn usual(kind: Kind) -> Option<[f64; 3]> {
    Some(match kind {
        Kind::Chair => [0.46, 0.88, 0.5],
        Kind::Armchair => [0.92, 0.84, 0.90],
        Kind::Sofa => [2.1, 0.84, 0.92],
        Kind::Stool => [0.36, 0.5, 0.36],
        Kind::Bench => [1.6, 0.84, 0.6],
        Kind::Table => [1.6, 0.75, 0.9],
        Kind::RoundTable => [1.1, 0.75, 1.1],
        Kind::Desk => [1.4, 0.75, 0.7],
        Kind::Bed => [1.6, 1.0, 2.1],
        Kind::Bookcase => [0.9, 1.9, 0.3],
        Kind::Cabinet => [1.0, 0.85, 0.45],
        Kind::Wardrobe => [1.2, 2.0, 0.6],
        Kind::TableLamp => [0.35, 0.5, 0.35],
        Kind::FloorLamp => [0.45, 1.6, 0.45],
        Kind::StreetLamp => [0.34, 5.4, 1.9],
        Kind::House => [9.5, 9.0, 8.0],
        Kind::Apartments => [18.0, 9.0, 12.0],
        Kind::Office => [24.0, 24.0, 24.0],
        Kind::Shop => [8.0, 7.0, 9.0],
        Kind::Barn => [9.0, 8.2, 13.0],
        Kind::Room => [5.0, 2.7, 4.0],
        Kind::Counter => [2.4, 1.05, 0.65],
        Kind::Kitchen => [2.4, 2.2, 0.62],
        Kind::Fridge => [0.6, 1.85, 0.65],
        Kind::Stove => [0.6, 0.9, 0.6],
        Kind::WashingMachine => [0.6, 0.85, 0.6],
        Kind::Washbasin => [0.56, 0.86, 0.46],
        Kind::Toilet => [0.38, 0.8, 0.68],
        Kind::Bathtub => [1.7, 0.6, 0.76],
        Kind::Television => [1.24, 0.78, 0.24],
        Kind::Laptop => [0.32, 0.225, 0.31],
        Kind::Phone => [0.072, 0.0085, 0.15],
        Kind::Cup => [0.115, 0.092, 0.084],
        Kind::Glass => [0.078, 0.12, 0.078],
        Kind::Bottle => [0.075, 0.3, 0.075],
        Kind::Plate => [0.26, 0.024, 0.26],
        Kind::Bowl => [0.16, 0.07, 0.16],
        Kind::Tray => [0.44, 0.045, 0.32],
        Kind::Vase => [0.3, 0.48, 0.3],
        Kind::PottedPlant => [0.62, 0.95, 0.62],
        Kind::Book => [0.15, 0.03, 0.22],
        Kind::Picture => [0.7, 0.5, 0.03],
        Kind::Clock => [0.32, 0.32, 0.05],
        Kind::Rug => [2.0, 0.014, 1.4],
        Kind::Pillow => [0.45, 0.16, 0.45],
        Kind::PendantLamp => [0.42, 1.2, 0.42],
        Kind::Bin => [0.3, 0.42, 0.3],
        Kind::Fence => [2.4, 1.0, 0.09],
        Kind::TrafficLight => [0.36, 3.4, 0.4],
        Kind::Parasol => [2.6, 2.5, 2.6],
        Kind::Curtains => [2.0, 2.3, 0.14],
        Kind::Blanket => [0.52, 0.1, 0.4],
        Kind::Basket => [0.42, 0.34, 0.42],
        Kind::Backdrop => [4.0, 2.5, 4.0],
        Kind::Balloons => [0.95, 2.1, 0.95],
        Kind::Gift => [0.3, 0.3, 0.3],
        Kind::Cake => [0.32, 0.3, 0.32],
        Kind::Guitar => [0.38, 1.02, 0.12],
        Kind::WallShelf => [0.9, 0.2, 0.22],
        Kind::CoatRack => [0.62, 1.8, 0.62],
        Kind::Boots => [0.27, 0.32, 0.29],
        Kind::Teddy => [0.27, 0.35, 0.25],
        Kind::ToyBlocks => [0.34, 0.16, 0.24],
        Kind::Fireplace => [1.5, 1.15, 0.46],
        Kind::Monitor => [0.62, 0.46, 0.2],
        Kind::Candle => [0.11, 0.2, 0.11],
        Kind::Crate => [0.6, 0.6, 0.6],
        Kind::Barrel => [0.62, 0.88, 0.62],
        Kind::Chest => [0.8, 0.55, 0.5],
        Kind::TrafficCone => [0.36, 0.7, 0.36],
        Kind::Ladder => [0.46, 2.6, 0.07],
        Kind::Bicycle
        | Kind::Airplane
        | Kind::SmallPlane
        | Kind::Helicopter
        | Kind::HotAirBalloon
        | Kind::Rocket
        | Kind::Tent
        | Kind::Car
        | Kind::Van
        | Kind::Truck
        | Kind::Bus
        | Kind::Sailboat => return None,
    })
}

/// Makes it. Sizes far from the usual ones are made in the nearest that keeps every part, and
/// stretched from there: a chair for a doll is a small chair, not a chair without legs.
pub fn make(o: &Look) -> (Kit, Notes) {
    let Some((size, usual)) = o.size.zip(usual(o.kind)) else {
        return shaped(o);
    };
    let near = [0, 1, 2].map(|a| size[a].clamp(usual[a] * 0.55, usual[a] * 20.0));
    let (mut kit, mut notes) = shaped(&Look {
        size: Some(near),
        ..o.clone()
    });
    if near != size {
        let by = [0, 1, 2].map(|a| size[a] / near[a]);
        let scale = |p: &mut [f64; 3]| (0..3).for_each(|a| p[a] *= by[a]);
        for g in &mut kit.groups {
            g.at *= glam::DVec3::from_array(by);
        }
        for m in kit.solids.values_mut() {
            m.positions.iter_mut().for_each(scale);
        }
        notes.seats.iter_mut().for_each(scale);
        if let Some(l) = &mut notes.light {
            scale(&mut l.0);
        }
    }
    (kit, notes)
}

fn shaped(o: &Look) -> (Kit, Notes) {
    let mut k = Kit::new(o.seed);
    let mut notes = Notes::default();
    let n = &mut notes;
    match o.kind {
        Kind::Chair => furniture::chair(&mut k, o, n),
        Kind::Armchair => furniture::sofa(&mut k, o, n, [0.92, 0.84, 0.90]),
        Kind::Sofa => furniture::sofa(&mut k, o, n, [2.1, 0.84, 0.92]),
        Kind::Stool => furniture::stool(&mut k, o, n),
        Kind::Bench => furniture::bench(&mut k, o, n),
        Kind::Table => furniture::table(&mut k, o),
        Kind::RoundTable => furniture::round_table(&mut k, o),
        Kind::Desk => furniture::desk(&mut k, o, n),
        Kind::Bed => furniture::bed(&mut k, o),
        Kind::Bookcase => furniture::bookcase(&mut k, o),
        Kind::Cabinet => furniture::cabinet(&mut k, o, n),
        Kind::Wardrobe => furniture::wardrobe(&mut k, o, n),
        Kind::TableLamp => furniture::table_lamp(&mut k, o, n),
        Kind::FloorLamp => furniture::floor_lamp(&mut k, o, n),
        Kind::StreetLamp => furniture::street_lamp(&mut k, o, n),
        Kind::Car => vehicles::car(&mut k, o, n),
        Kind::Van => vehicles::van(&mut k, o, n),
        Kind::Truck => vehicles::truck(&mut k, o, n),
        Kind::Bus => vehicles::bus(&mut k, o, n),
        Kind::Sailboat => vehicles::sailboat(&mut k, o, n),
        Kind::House => buildings::house(&mut k, o, n),
        Kind::Apartments => buildings::apartments(&mut k, o, n),
        Kind::Office => buildings::office(&mut k, o, n),
        Kind::Shop => buildings::shop(&mut k, o, n),
        Kind::Barn => buildings::barn(&mut k, o, n),
        Kind::Room => buildings::room(&mut k, o, n),
        Kind::Counter => household::counter(&mut k, o),
        Kind::Kitchen => household::kitchen(&mut k, o, n),
        Kind::Fridge => household::fridge(&mut k, o, n),
        Kind::Stove => household::stove(&mut k, o, n),
        Kind::WashingMachine => household::washing_machine(&mut k, o, n),
        Kind::Washbasin => household::washbasin(&mut k, o, n),
        Kind::Toilet => household::toilet(&mut k, o, n),
        Kind::Bathtub => household::bathtub(&mut k, o, n),
        Kind::Television => household::television(&mut k, o, n),
        Kind::Laptop => household::laptop(&mut k, o, n),
        Kind::Phone => household::phone(&mut k, o, n),
        Kind::Cup => household::cup(&mut k, o, n),
        Kind::Glass => household::glass(&mut k, o, n),
        Kind::Bottle => household::bottle(&mut k, o, n),
        Kind::Plate => household::dinner_plate(&mut k, o),
        Kind::Bowl => household::bowl(&mut k, o),
        Kind::Tray => household::tray(&mut k, o),
        Kind::Vase => household::vase(&mut k, o),
        Kind::PottedPlant => household::potted_plant(&mut k, o),
        Kind::Book => household::book(&mut k, o, n),
        Kind::Picture => household::picture(&mut k, o, n),
        Kind::Clock => household::clock(&mut k, o, n),
        Kind::Rug => household::rug(&mut k, o),
        Kind::Pillow => household::pillow(&mut k, o, n),
        Kind::PendantLamp => household::pendant_lamp(&mut k, o, n),
        Kind::Bin => household::bin(&mut k, o, n),
        Kind::Fence => household::fence(&mut k, o, n),
        Kind::TrafficLight => household::traffic_light(&mut k, o, n),
        Kind::Parasol => household::parasol(&mut k, o),
        Kind::Curtains => props::curtains(&mut k, o, n),
        Kind::Blanket => props::blanket(&mut k, o, n),
        Kind::Basket => props::basket(&mut k, o),
        Kind::Backdrop => props::backdrop(&mut k, o),
        Kind::Bicycle => travel::bicycle(&mut k, o, n),
        Kind::Airplane => travel::airplane(&mut k, o, n),
        Kind::SmallPlane => travel::small_plane(&mut k, o, n),
        Kind::Helicopter => travel::helicopter(&mut k, o, n),
        Kind::HotAirBalloon => travel::hot_air_balloon(&mut k, o, n),
        Kind::Rocket => travel::rocket(&mut k, o, n),
        Kind::Tent => travel::tent(&mut k, o, n),
        Kind::Balloons => party::balloons(&mut k, o, n),
        Kind::Gift => party::gift(&mut k, o, n),
        Kind::Cake => party::cake(&mut k, o, n),
        Kind::Guitar => party::guitar(&mut k, o, n),
        Kind::WallShelf => props::wall_shelf(&mut k, o, n),
        Kind::CoatRack => props::coat_rack(&mut k, o, n),
        Kind::Boots => props::boots(&mut k, o, n),
        Kind::Teddy => props::teddy(&mut k, o, n),
        Kind::ToyBlocks => props::toy_blocks(&mut k, o),
        Kind::Fireplace => props::fireplace(&mut k, o, n),
        Kind::Monitor => props::monitor(&mut k, o, n),
        Kind::Candle => props::candle(&mut k, o, n),
        Kind::Crate => props::crate_(&mut k, o),
        Kind::Barrel => props::barrel(&mut k, o),
        Kind::Chest => props::chest(&mut k, o, n),
        Kind::TrafficCone => props::traffic_cone(&mut k, o),
        Kind::Ladder => props::ladder(&mut k, o, n),
    }
    (k, notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solids_are_sound_in_any_size() {
        let kinds = [
            Kind::Chair,
            Kind::Sofa,
            Kind::Stool,
            Kind::Bench,
            Kind::Table,
            Kind::RoundTable,
            Kind::Desk,
            Kind::Bed,
            Kind::Bookcase,
            Kind::Cabinet,
            Kind::Wardrobe,
            Kind::TableLamp,
            Kind::FloorLamp,
            Kind::StreetLamp,
            Kind::Car,
            Kind::Van,
            Kind::Truck,
            Kind::Bus,
            Kind::Sailboat,
            Kind::House,
            Kind::Apartments,
            Kind::Office,
            Kind::Shop,
            Kind::Barn,
            Kind::Room,
            Kind::Counter,
            Kind::Kitchen,
            Kind::Fridge,
            Kind::Stove,
            Kind::WashingMachine,
            Kind::Washbasin,
            Kind::Toilet,
            Kind::Bathtub,
            Kind::Television,
            Kind::Laptop,
            Kind::Phone,
            Kind::Cup,
            Kind::Glass,
            Kind::Bottle,
            Kind::Plate,
            Kind::Bowl,
            Kind::Tray,
            Kind::Vase,
            Kind::PottedPlant,
            Kind::Book,
            Kind::Picture,
            Kind::Clock,
            Kind::Rug,
            Kind::Pillow,
            Kind::PendantLamp,
            Kind::Bin,
            Kind::Fence,
            Kind::TrafficLight,
            Kind::Parasol,
            Kind::Curtains,
            Kind::Blanket,
            Kind::Basket,
            Kind::Backdrop,
            Kind::Bicycle,
            Kind::Airplane,
            Kind::SmallPlane,
            Kind::Helicopter,
            Kind::HotAirBalloon,
            Kind::Rocket,
            Kind::Tent,
            Kind::Balloons,
            Kind::Gift,
            Kind::Cake,
            Kind::Guitar,
            Kind::WallShelf,
            Kind::CoatRack,
            Kind::Boots,
            Kind::Teddy,
            Kind::ToyBlocks,
            Kind::Fireplace,
            Kind::Monitor,
            Kind::Candle,
            Kind::Crate,
            Kind::Barrel,
            Kind::Chest,
            Kind::TrafficCone,
            Kind::Ladder,
        ];
        let sizes = [
            None,
            Some([0.05; 3]),
            Some([3.0, 2.0, 4.0]),
            Some([300.0, 0.1, 9.0]),
            Some([0.1, 80.0, 0.1]),
        ];
        for kind in kinds {
            for size in sizes {
                for floors in [None, Some(1), Some(9)] {
                    let look = Look {
                        kind,
                        size,
                        color: None,
                        second: None,
                        floors,
                        lit: true,
                        ceiling: true,
                        front: true,
                        seed: 3,
                    };
                    let (kit, _) = make(&look);
                    let mut faces = 0;
                    for ((g, p), m) in &kit.solids {
                        let what = format!(
                            "{kind:?} {size:?} {floors:?} {}/{}",
                            kit.groups[*g].name, kit.paints[*p].name
                        );
                        assert!(
                            m.positions.iter().flatten().all(|v| v.is_finite()),
                            "{what}"
                        );
                        let n = m.positions.len() as u32;
                        for f in &m.faces {
                            assert!(f.indices.len() >= 3, "{what}");
                            assert!(f.indices.iter().all(|i| *i < n), "{what}");
                            assert!(f.uvs.is_empty() || f.uvs.len() == f.indices.len(), "{what}");
                        }
                        faces += m.faces.len();
                    }
                    assert!(faces > 20, "{kind:?} {size:?}");
                    if size.is_none() {
                        assert!(faces < 100_000, "{kind:?} {floors:?}: {faces}");
                    }
                }
            }
        }
    }
}
