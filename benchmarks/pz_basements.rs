//! Rust/Blood probe for the private basement overlap scan. The small mirror
//! types and `check` body are copied from the pinned basements.rs because
//! both `Overlap` and the scan are private there.
use std::fmt::Write;
use std::io;
use std::path::Path;
use std::rc::Rc;

#[derive(Clone)]
struct Room {
    level: i32,
}
#[derive(Clone)]
struct Building {
    rooms: Vec<usize>,
    x: i32,
    y: i32,
    x2: i32,
    y2: i32,
}
impl Building {
    fn w(&self) -> i32 {
        self.x2.wrapping_sub(self.x)
    }
    fn h(&self) -> i32 {
        self.y2.wrapping_sub(self.y)
    }
    fn max_level(&self, rooms: &[Room]) -> i32 {
        self.rooms
            .iter()
            .map(|&r| rooms[r].level)
            .fold(-100, i32::max)
    }
}
#[derive(Clone)]
struct Header {
    rooms: Vec<Room>,
    buildings: Vec<Building>,
}
#[derive(Default)]
struct Overlap {
    placed: Vec<(Rc<Header>, i32, i32, i32)>,
}
impl Overlap {
    fn check(&self, h: &Header, x: i32, y: i32, z: i32) -> bool {
        let b = &h.buildings[0];
        self.placed.iter().any(|(ph, px, py, pz)| {
            let pb = &ph.buildings[0];
            let (z_min1, z_max1) = (*pz, pz + pb.max_level(&ph.rooms));
            let (z_min2, z_max2) = (z, z + b.max_level(&h.rooms));
            if z_min2 > z_max1 || z_max2 < z_min1 {
                return false;
            }
            if x >= px + pb.w() || x + b.w() <= *px {
                return false;
            }
            !(y >= py + pb.h() || y + b.h() <= *py)
        })
    }
}

fn room(level: i32) -> Room {
    Room { level }
}

fn building(x: i32, y: i32, x2: i32, y2: i32, rooms: Vec<usize>) -> Building {
    Building {
        rooms,
        x,
        y,
        x2,
        y2,
    }
}

fn header(levels: &[i32], buildings: Vec<Building>) -> Header {
    Header {
        rooms: levels.iter().map(|&level| room(level)).collect(),
        buildings,
    }
}

fn normal_header(width: i32, height: i32, level: i32) -> Header {
    header(&[level], vec![building(0, 0, width, height, vec![0])])
}

fn blood_room(level: i32) -> String {
    format!("PzbyRoom {{ name: \"\", level: {level}, rects: [], x: 0, y: 0, x2: 0, y2: 0 }}")
}

fn blood_building(building: &Building) -> String {
    let rooms = building
        .rooms
        .iter()
        .map(|room| format!("{room}u64"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "PzbyBuilding {{ rooms: [{rooms}], emptyoutside: [], x: {}, y: {}, x2: {}, y2: {} }}",
        building.x, building.y, building.x2, building.y2
    )
}

fn blood_header(header: &Header) -> String {
    let rooms = header
        .rooms
        .iter()
        .map(|room| blood_room(room.level))
        .collect::<Vec<_>>()
        .join(", ");
    let buildings = header
        .buildings
        .iter()
        .map(blood_building)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "PzbyHeader {{ path: Ext_std__path__PathBuf {{ encoded: [] }}, version: 0, used_tile_names: [], width: 0, height: 0, levels: 0, rooms: [{rooms}], buildings: [{buildings}], chunk_table_position: 0u64 }}"
    )
}

fn blood_overlap(overlap: &Overlap) -> String {
    let placed = overlap
        .placed
        .iter()
        .map(|(header, x, y, z)| format!("({}, {x}, {y}, {z})", blood_header(header)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("Overlap {{ placed: [{placed}] }}")
}

fn call_assert(
    test: &mut String,
    label: &str,
    overlap: &Overlap,
    candidate: &Header,
    x: i32,
    y: i32,
    z: i32,
) {
    writeln!(test, "    let overlap_{label} = {}", blood_overlap(overlap)).unwrap();
    writeln!(
        test,
        "    let candidate_{label} = {}",
        blood_header(candidate)
    )
    .unwrap();
    writeln!(
        test,
        "    assert basements__Overlap_check(overlap_{label}, candidate_{label}, {x}, {y}, {z}) == {}",
        overlap.check(candidate, x, y, z)
    )
    .unwrap();
}

fn positive() -> String {
    let mut placed = Overlap::default();
    let first = Rc::new(normal_header(4, 3, 1));
    placed.placed.push((first, 10, 20, 0));
    let candidate = normal_header(2, 2, 1);
    let mut test = String::from("namespace ba_pz_worldgen\ntest \"basement overlap geometry\" {\n");
    for (label, x, y, z) in [
        ("partial", 12, 21, 1),
        ("touch_right", 14, 21, 1),
        ("touch_left", 8, 21, 1),
        ("touch_bottom", 12, 23, 1),
        ("touch_top", 12, 18, 1),
        ("levels_above", 12, 21, 2),
    ] {
        call_assert(&mut test, label, &placed, &candidate, x, y, z);
    }
    let low = header(&[0], vec![building(0, 0, 2, 2, vec![0])]);
    call_assert(&mut test, "levels_below", &placed, &low, 12, 21, -3);
    test.push_str("}\n");

    let mut ordered = Overlap::default();
    ordered
        .placed
        .push((Rc::new(normal_header(1, 1, 0)), -20, -20, 8));
    ordered
        .placed
        .push((Rc::new(normal_header(1, 1, 0)), -20, -20, 8));
    ordered
        .placed
        .push((Rc::new(normal_header(4, 3, 1)), 10, 20, 0));
    test.push_str("test \"basement overlap iteration order\" {\n");
    call_assert(&mut test, "ordered", &ordered, &candidate, 12, 21, 1);
    test.push_str("}\n");

    let mut short = Overlap::default();
    short
        .placed
        .push((Rc::new(normal_header(4, 3, 1)), 10, 20, 0));
    short.placed.push((Rc::new(header(&[], vec![])), 0, 0, 0));
    test.push_str("test \"basement overlap stops at first hit\" {\n");
    call_assert(&mut test, "short", &short, &candidate, 12, 21, 1);
    test.push_str("}\n");
    test
}

fn negative() -> String {
    let mut malformed_first = Overlap::default();
    malformed_first
        .placed
        .push((Rc::new(header(&[], vec![])), 0, 0, 0));
    malformed_first
        .placed
        .push((Rc::new(normal_header(4, 3, 1)), 10, 20, 0));
    let candidate = normal_header(2, 2, 1);
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            malformed_first.check(&candidate, 12, 21, 1)
        }))
        .is_err()
    );
    format!(
        "namespace ba_pz_worldgen\ntest \"basement malformed first entry\" {{\n    let overlap = {}\n    let candidate = {}\n    let _ = basements__Overlap_check(overlap, candidate, 12, 21, 1)\n}}\n",
        blood_overlap(&malformed_first),
        blood_header(&candidate)
    )
}

pub fn generate(output: &Path) -> io::Result<()> {
    std::fs::write(output.join("basement_overlap_test.blood"), positive())?;
    std::fs::write(output.join("basement_overlap_negative.blood"), negative())
}
