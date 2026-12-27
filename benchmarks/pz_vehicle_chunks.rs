//! Rust/Blood probes for the chunk lookup flattening paths in pz-bullet.
//! The states are constructed at generation time with the real Rust types;
//! physics fields not read by the two target methods stay neutral in Blood.

use crate::pz_private_state::render_value;
use pz_bullet::bt::collision_object::CollisionObject;
use pz_bullet::bt::dynamics::raycast_vehicle::VehicleTuning;
use pz_bullet::bt::linear_math::Vec3;
use pz_bullet::pz::chunk::{Chunk, ChunkLevel, ChunkMap};
use pz_bullet::pz::vehicle::{PzVehicle, Tire};
use pz_bullet::pz::world::{LEVEL_HEIGHT, ServerCell, WorldSimulation};
use std::fmt::Write;
use std::io;
use std::path::Path;

fn blood_f64(value: f64) -> String {
    format!("f64.from_bits({}u64)", value.to_bits())
}

fn blood_vec3(value: Vec3) -> String {
    format!(
        "bt__linear_math__Vec3_new({}, {}, {})",
        blood_f64(value.x),
        blood_f64(value.y),
        blood_f64(value.z)
    )
}

fn emit_world_base(
    test: &mut String,
    types: &str,
    name: &str,
    is_server: bool,
    bounds: (i32, i32, i32, i32),
    offsets: (i32, i32),
) {
    let world = render_value(types, "WorldSimulationView", &[], name);
    writeln!(test, "    let {name} = {world}").unwrap();
    writeln!(test, "    {name}.is_server = {is_server}").unwrap();
    writeln!(test, "    {name}.min_cell_x = {}", bounds.0).unwrap();
    writeln!(test, "    {name}.min_cell_y = {}", bounds.1).unwrap();
    writeln!(test, "    {name}.max_cell_x = {}", bounds.2).unwrap();
    writeln!(test, "    {name}.max_cell_y = {}", bounds.3).unwrap();
    writeln!(test, "    {name}.offset_x = {}", offsets.0).unwrap();
    writeln!(test, "    {name}.offset_y = {}", offsets.1).unwrap();
}

fn write_chunk_id_assert(test: &mut String, call: &str, expected: Option<usize>) {
    match expected {
        Some(id) => writeln!(
            test,
            "    assert match {call} {{ .Some(id) => id == {id}u64, .None => false }}"
        )
        .unwrap(),
        None => writeln!(test, "    assert {call}.is_none()").unwrap(),
    }
}

#[derive(Clone)]
struct MapSpec {
    player: i32,
    wx: i32,
    wy: i32,
    width: i32,
    entries: Vec<((i32, i32), usize)>,
}

fn emit_map(test: &mut String, name: &str, spec: &MapSpec) {
    writeln!(
        test,
        "    let {name} = pz__chunk__ChunkMap_new({}, {}, {}, {})",
        spec.player, spec.wx, spec.wy, spec.width
    )
    .unwrap();
    for (index, id) in rust_map(spec).grid.iter().enumerate() {
        let Some(id) = id else { continue };
        writeln!(
            test,
            "    {name}.grid[{index}u64] = Option<u64>.Some({id}u64)"
        )
        .unwrap();
    }
}

fn rust_map(spec: &MapSpec) -> ChunkMap {
    let mut map = ChunkMap::new(spec.player, spec.wx, spec.wy, spec.width);
    for ((wx, wy), id) in &spec.entries {
        map.set(wx - spec.wx, wy - spec.wy, Some(*id));
    }
    map
}

fn rust_any_expected(
    is_server: bool,
    maps: &[Option<MapSpec>; 4],
    server_cells: &[(i32, i32, Vec<usize>)],
    wx: i32,
    wy: i32,
) -> Option<usize> {
    let mut ws = WorldSimulation::new(-1, -1, 0, 0, 0, 0, is_server);
    ws.chunks = (0..25)
        .map(|index| Some(Chunk::new(index as i32, 0)))
        .collect();
    ws.chunk_maps = std::array::from_fn(|i| maps[i].as_ref().map(rust_map));
    ws.server_cells = server_cells
        .iter()
        .map(|(cx, cy, chunks)| ServerCell {
            cx: *cx,
            cy: *cy,
            chunks: chunks.clone(),
            ground: 0,
        })
        .collect();
    ws.get_chunk_for_any_player(wx, wy)
}

fn emit_server_cell(test: &mut String, name: &str, cx: i32, cy: i32, chunks: &[usize]) {
    let chunks = chunks
        .iter()
        .map(|id| format!("{id}u64"))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        test,
        "    let {name} = ServerCell {{ cx: {cx}, cy: {cy}, chunks: [{chunks}], ground: 0u64 }}"
    )
    .unwrap();
}

fn any_chunk_tests(types: &str) -> String {
    let mut test = String::from(
        "namespace ba_pz_bullet\ntest \"any player chunk lookup order holes and server cells\" {\n",
    );
    emit_world_base(&mut test, types, "ws", false, (-1, -1, 0, 0), (0, 0));
    for index in 0..25 {
        writeln!(
            test,
            "    let any_chunk{index} = pz__chunk__Chunk_new({index}, 0)"
        )
        .unwrap();
    }
    let chunk_values = (0..25)
        .map(|index| format!(".Some(any_chunk{index})"))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(test, "    ws.chunks = [{chunk_values}]").unwrap();

    let target = (2, 3);
    let first = MapSpec {
        player: 1,
        wx: 0,
        wy: 0,
        width: 5,
        entries: vec![(target, 0)],
    };
    let second = MapSpec {
        player: 2,
        wx: 0,
        wy: 0,
        width: 5,
        entries: vec![(target, 1)],
    };
    let hole = MapSpec {
        entries: Vec::new(),
        ..first.clone()
    };
    let outside = MapSpec {
        player: 0,
        wx: 10,
        wy: 10,
        width: 2,
        entries: vec![((10, 10), 0)],
    };
    emit_map(&mut test, "map_first", &first);
    emit_map(&mut test, "map_second", &second);
    emit_map(&mut test, "map_hole", &hole);
    emit_map(&mut test, "map_outside", &outside);

    let client_cases = [
        (
            "first_matching_player_wins",
            [None, Some(first.clone()), Some(second.clone()), None],
            ".None, .Some(map_first.clone()), .Some(map_second.clone()), .None",
            target,
        ),
        (
            "hole_in_first_matching_map_shadows_later_maps",
            [None, Some(hole.clone()), Some(second.clone()), None],
            ".None, .Some(map_hole.clone()), .Some(map_second.clone()), .None",
            target,
        ),
        (
            "outside_first_map_falls_through",
            [Some(outside.clone()), Some(first.clone()), None, None],
            ".Some(map_outside.clone()), .Some(map_first.clone()), .None, .None",
            target,
        ),
        (
            "no_containing_map",
            [None, Some(first.clone()), None, None],
            ".None, .Some(map_first.clone()), .None, .None",
            (8, 8),
        ),
    ];
    for (name, specs, blood_maps, (wx, wy)) in client_cases {
        let expected = rust_any_expected(false, &specs, &[], wx, wy);
        writeln!(test, "    // {name}").unwrap();
        writeln!(test, "    ws.chunk_maps = [{blood_maps}]").unwrap();
        write_chunk_id_assert(
            &mut test,
            &format!("pz__world__WorldSimulation_get_chunk_for_any_player(ws, {wx}, {wy})"),
            expected,
        );
    }

    writeln!(test, "    ws.chunk_maps = [.None, .None, .None, .None]").unwrap();
    let expected = rust_any_expected(false, &[None, None, None, None], &[], target.0, target.1);
    write_chunk_id_assert(
        &mut test,
        &format!(
            "pz__world__WorldSimulation_get_chunk_for_any_player(ws, {}, {})",
            target.0, target.1
        ),
        expected,
    );

    writeln!(test, "    ws.is_server = true").unwrap();
    let reversed = (0..25).rev().collect::<Vec<_>>();
    emit_server_cell(&mut test, "server_cell", 1, -1, &reversed);
    writeln!(test, "    ws.server_cells = [server_cell]").unwrap();
    writeln!(
        test,
        "    ws.chunk_maps = [.None, .Some(map_first.clone()), .None, .None]"
    )
    .unwrap();
    let server_maps = [None, Some(first.clone()), None, None];
    let cells = [(1, -1, reversed.clone())];
    for (wx, wy) in [(7, -2), (5, -5), (9, -1), (10, -1)] {
        let expected = rust_any_expected(true, &server_maps, &cells, wx, wy);
        write_chunk_id_assert(
            &mut test,
            &format!("pz__world__WorldSimulation_get_chunk_for_any_player(ws, {wx}, {wy})"),
            expected,
        );
    }
    test.push_str("}\n");
    test
}

#[derive(Clone)]
struct LevelSpec {
    level: i32,
    dirty: bool,
    has_bodies: bool,
}

struct ChunkSpec {
    wx: i32,
    wy: i32,
    min_level: i32,
    max_level: i32,
    levels: Vec<LevelSpec>,
}

fn rust_chunk(spec: &ChunkSpec) -> Chunk {
    let mut chunk = Chunk::new(spec.wx, spec.wy);
    chunk.min_level = spec.min_level;
    chunk.max_level = spec.max_level;
    chunk.levels = spec
        .levels
        .iter()
        .map(|level| {
            let mut value = ChunkLevel::new(level.level);
            value.dirty = level.dirty;
            value.has_bodies = level.has_bodies;
            value
        })
        .collect();
    chunk
}

fn emit_chunk(test: &mut String, name: &str, spec: &ChunkSpec) {
    writeln!(
        test,
        "    let {name} = pz__chunk__Chunk_new({}, {})",
        spec.wx, spec.wy
    )
    .unwrap();
    writeln!(test, "    {name}.min_level = {}", spec.min_level).unwrap();
    writeln!(test, "    {name}.max_level = {}", spec.max_level).unwrap();
    let mut level_names = Vec::new();
    for (index, level) in spec.levels.iter().enumerate() {
        let level_name = format!("{name}_level{index}");
        writeln!(
            test,
            "    let {level_name} = pz__chunk__ChunkLevel_new({})",
            level.level
        )
        .unwrap();
        writeln!(test, "    {level_name}.dirty = {}", level.dirty).unwrap();
        writeln!(test, "    {level_name}.has_bodies = {}", level.has_bodies).unwrap();
        level_names.push(level_name);
    }
    writeln!(test, "    {name}.levels = [{}]", level_names.join(", ")).unwrap();
}

#[derive(Clone, Copy)]
enum AroundMode {
    AllBuilt,
    MissingCenter,
    CenterNotDirty,
    CenterNoBodies,
    OutsideLevels,
}

struct AroundSpec {
    origin: Vec3,
    offsets: (i32, i32),
    bounds: (i32, i32, i32, i32),
    chunks: Vec<ChunkSpec>,
    map: MapSpec,
}

fn around_spec(
    origin: Vec3,
    offsets: (i32, i32),
    bounds: (i32, i32, i32, i32),
    mode: AroundMode,
) -> AroundSpec {
    let world = WorldSimulation::new(
        bounds.0, bounds.1, bounds.2, bounds.3, offsets.0, offsets.1, false,
    );
    let cx = ((origin.x + offsets.0 as f64) * 0.125).floor() as i32;
    let cy = ((origin.z + offsets.1 as f64) * 0.125).floor() as i32;
    let level = (origin.y / LEVEL_HEIGHT).floor() as i32;
    let mut chunks = Vec::new();
    let mut entries = Vec::new();
    let map_wx = cx - 2;
    let map_wy = cy - 2;
    for (dx, dy) in [
        (-1, -1),
        (0, -1),
        (1, -1),
        (-1, 0),
        (0, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ] {
        let (wx, wy) = (cx + dx, cy + dy);
        if !world.is_valid_chunk(wx, wy) {
            continue;
        }
        if matches!(mode, AroundMode::MissingCenter) && dx == 0 && dy == 0 {
            continue;
        }
        let center = dx == 0 && dy == 0;
        let (min_level, max_level, dirty, has_bodies) = match mode {
            AroundMode::OutsideLevels => (level + 1, level + 1, false, false),
            AroundMode::CenterNotDirty if center => (level, level, false, true),
            AroundMode::CenterNoBodies if center => (level, level, true, false),
            _ => (level, level, true, true),
        };
        let id = chunks.len();
        chunks.push(ChunkSpec {
            wx,
            wy,
            min_level,
            max_level,
            levels: vec![LevelSpec {
                level: min_level,
                dirty,
                has_bodies,
            }],
        });
        entries.push(((wx, wy), id));
    }
    AroundSpec {
        origin,
        offsets,
        bounds,
        chunks,
        map: MapSpec {
            player: 0,
            wx: map_wx,
            wy: map_wy,
            width: 5,
            entries,
        },
    }
}

fn probe_vehicle(body: usize) -> PzVehicle {
    PzVehicle {
        id: 0,
        is_burnt: false,
        is_collide: false,
        action: None,
        parked: None,
        body,
        tuning: VehicleTuning {
            suspension_stiffness: 0.0,
            suspension_compression: 0.0,
            suspension_damping: 0.0,
            max_suspension_travel_cm: 0.0,
            friction_slip: 0.0,
            max_suspension_force: 0.0,
        },
        child_shapes: Vec::new(),
        compound: 0,
        script: 0,
        max_speed: 0.0,
        velocity_multiplier: 0.0,
        last_linear_velocity: Vec3::ZERO,
        last_angular_velocity: Vec3::ZERO,
        is_static: false,
        is_active: false,
        tires: [Tire {
            inflation: 0.0,
            removed: false,
            present: false,
        }; 8],
    }
}

fn rust_around_expected(spec: &AroundSpec) -> bool {
    let mut ws = WorldSimulation::new(
        spec.bounds.0,
        spec.bounds.1,
        spec.bounds.2,
        spec.bounds.3,
        spec.offsets.0,
        spec.offsets.1,
        false,
    );
    let mut object = CollisionObject::new();
    object.world_transform.origin = spec.origin;
    let body = ws.dw.cw.insert_object(object);
    assert_eq!(body, 0);
    let vehicle = probe_vehicle(body);
    ws.chunks = spec
        .chunks
        .iter()
        .map(|chunk| Some(rust_chunk(chunk)))
        .collect();
    ws.chunk_maps[0] = Some(rust_map(&spec.map));
    vehicle.has_chunks_all_around(&ws)
}

fn emit_around_test(types: &str, title: &str, spec: &AroundSpec) -> String {
    let mut test = format!("test \"{title}\" {{\n");
    emit_world_base(&mut test, types, "ws", false, spec.bounds, spec.offsets);
    test.push_str("    let object = bt__collision_object__CollisionObject_new()\n");
    writeln!(
        test,
        "    object.world_transform.origin = {}",
        blood_vec3(spec.origin)
    )
    .unwrap();
    test.push_str("    ws.dw.cw.objects = [.Some(object)]\n");
    let vehicle = render_value(types, "PzVehicle", &[], "vehicle");
    writeln!(test, "    let vehicle = {vehicle}").unwrap();
    test.push_str("    vehicle.body = 0u64\n");

    let mut names = Vec::new();
    for (index, chunk) in spec.chunks.iter().enumerate() {
        let name = format!("chunk{index}");
        emit_chunk(&mut test, &name, chunk);
        names.push(format!(".Some({name})"));
    }
    if names.is_empty() {
        test.push_str("    ws.chunks = []\n");
    } else {
        writeln!(test, "    ws.chunks = [{}]", names.join(", ")).unwrap();
    }
    emit_map(&mut test, "map", &spec.map);
    test.push_str("    ws.chunk_maps = [.Some(map), .None, .None, .None]\n");
    let expected = rust_around_expected(spec);
    writeln!(
        test,
        "    assert pz__vehicle__PzVehicle_has_chunks_all_around(vehicle, ws) == {expected}"
    )
    .unwrap();
    test.push_str("}\n");
    test
}

fn around_tests(types: &str) -> String {
    let mut out = String::from("namespace ba_pz_bullet\n");
    let wide = (-1, -1, 0, 0);
    let cases = [
        (
            "vehicle chunks all around built level zero",
            Vec3::new(0.0, 0.0, 0.0),
            (0, 0),
            wide,
            AroundMode::AllBuilt,
        ),
        (
            "vehicle chunks missing centre chunk",
            Vec3::new(0.0, 0.0, 0.0),
            (0, 0),
            wide,
            AroundMode::MissingCenter,
        ),
        (
            "vehicle chunks centre level not dirty",
            Vec3::new(0.0, 0.0, 0.0),
            (0, 0),
            wide,
            AroundMode::CenterNotDirty,
        ),
        (
            "vehicle chunks centre level without bodies",
            Vec3::new(0.0, 0.0, 0.0),
            (0, 0),
            wide,
            AroundMode::CenterNoBodies,
        ),
        (
            "vehicle chunks outside chunk level range are skipped",
            Vec3::new(0.0, -0.1, 0.0),
            (0, 0),
            wide,
            AroundMode::OutsideLevels,
        ),
        (
            "vehicle chunks negative floor offsets and positive level",
            Vec3::new(-8.1, LEVEL_HEIGHT * 1.1, 8.1),
            (1, -3),
            wide,
            AroundMode::AllBuilt,
        ),
        (
            "vehicle chunks invalid border chunks are skipped",
            Vec3::new(0.0, 0.0, 0.0),
            (0, 0),
            (0, 0, 0, 0),
            AroundMode::AllBuilt,
        ),
    ];
    for (title, origin, offsets, bounds, mode) in cases {
        let spec = around_spec(origin, offsets, bounds, mode);
        out.push_str(&emit_around_test(types, title, &spec));
    }
    out
}

pub fn generate(output: &Path) -> io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_bullet/mod.blood"))?;
    std::fs::write(
        output.join("vehicle_any_chunk_test.blood"),
        any_chunk_tests(&types),
    )?;
    std::fs::write(
        output.join("vehicle_chunks_test.blood"),
        around_tests(&types),
    )
}
