//! Rust/Blood probe for the private basement overlap scan. `Overlap` is
//! extracted from the pinned basements.rs by extract_pz_private_probes.sh at
//! oracle build time and uses the real public pzby geometry types.
use pz_world::GameRand;
use pz_worldgen::pzby::{PzbyBuilding, PzbyHeader, PzbyRoom};
use std::fmt::Write;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

include!("overlap_extracted.rs");

struct Count(i32);
impl GameRand for Count {
    fn next(&mut self, _max: i32) -> i32 {
        self.0 += 1;
        0
    }
}

fn base_header() -> PzbyHeader {
    static BASE: OnceLock<PzbyHeader> = OnceLock::new();
    BASE.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("pzby-overlap-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut rand = Count(0);
        let loaded = PzbyHeader::load(&sample(&dir), &mut rand).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        loaded
    })
    .clone()
}

fn room(level: i32) -> PzbyRoom {
    PzbyRoom {
        name: "room".into(),
        level,
        rects: vec![],
        x: 0,
        y: 0,
        x2: 0,
        y2: 0,
    }
}

fn building(x: i32, y: i32, x2: i32, y2: i32, rooms: Vec<usize>) -> PzbyBuilding {
    PzbyBuilding {
        rooms,
        emptyoutside: vec![],
        x,
        y,
        x2,
        y2,
    }
}

fn header(levels: &[i32], buildings: Vec<PzbyBuilding>) -> PzbyHeader {
    let mut header = base_header();
    header.path = PathBuf::new();
    header.version = 1;
    header.used_tile_names.clear();
    header.width = 1;
    header.height = 1;
    header.levels = levels.len() as i32;
    header.rooms = levels.iter().map(|&level| room(level)).collect();
    header.buildings = buildings;
    header
}

fn normal_header(width: i32, height: i32, level: i32) -> PzbyHeader {
    header(&[level], vec![building(0, 0, width, height, vec![0])])
}

fn blood_room(room: &PzbyRoom) -> String {
    let rects = room
        .rects
        .iter()
        .map(|(x, y, w, h)| format!("({x}, {y}, {w}, {h})"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "PzbyRoom {{ name: {:?}, level: {}, rects: [{}], x: {}, y: {}, x2: {}, y2: {} }}",
        room.name, room.level, rects, room.x, room.y, room.x2, room.y2
    )
}

fn blood_building(building: &PzbyBuilding) -> String {
    let rooms = building
        .rooms
        .iter()
        .map(|room| format!("{room}u64"))
        .collect::<Vec<_>>()
        .join(", ");
    let emptyoutside = building
        .emptyoutside
        .iter()
        .map(|room| format!("{room}u64"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "PzbyBuilding {{ rooms: [{rooms}], emptyoutside: [{emptyoutside}], x: {}, y: {}, x2: {}, y2: {} }}",
        building.x, building.y, building.x2, building.y2
    )
}

fn blood_header(header: &PzbyHeader) -> String {
    let rooms = header
        .rooms
        .iter()
        .map(blood_room)
        .collect::<Vec<_>>()
        .join(", ");
    let buildings = header
        .buildings
        .iter()
        .map(blood_building)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "PzbyHeader {{ path: Ext_std__path__PathBuf {{ encoded: [] }}, version: {}, used_tile_names: [], width: {}, height: {}, levels: {}, rooms: [{rooms}], buildings: [{buildings}], chunk_table_position: 0u64 }}",
        header.version, header.width, header.height, header.levels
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
    candidate: &PzbyHeader,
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
