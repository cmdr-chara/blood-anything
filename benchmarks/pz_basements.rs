//! Exercise the private overlap scan and geometry from the pinned checkout.
use std::fmt::Write;
use std::rc::Rc;

include!("pzby_extracted.rs");
include!("overlap_extracted.rs");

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
    PzbyHeader {
        path: PathBuf::new(),
        version: 1,
        used_tile_names: Vec::new(),
        width: 1,
        height: 1,
        levels: levels.len() as i32,
        rooms: levels.iter().map(|&level| room(level)).collect(),
        buildings,
        chunk_table_position: 0,
    }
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
        "PzbyHeader {{ path: Ext_std__path__PathBuf {{ encoded: [] }}, version: {}, used_tile_names: [], width: {}, height: {}, levels: {}, rooms: [{rooms}], buildings: [{buildings}], chunk_table_position: {}u64 }}",
        header.version, header.width, header.height, header.levels, header.chunk_table_position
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
    let mut placed = Overlap { placed: Vec::new() };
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

    let mut ordered = Overlap { placed: Vec::new() };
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

    let mut short = Overlap { placed: Vec::new() };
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
    let mut malformed_first = Overlap { placed: Vec::new() };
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
    std::fs::write(output.join("basement_overlap_negative.blood.in"), negative())
}
