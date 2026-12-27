//! Rust/Blood probes for the chunk lookup flattening paths in pz-bullet.
//! The states are constructed at generation time with the real Rust types;
//! physics fields not read by the two target methods stay neutral in Blood.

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

// The recursive neutral-value renderer follows render_value in
// pz_private_state.rs. It is kept local so this probe remains an independent
// oracle module and does not require changing shared generator code.
fn split_top(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

struct StructDecl<'a> {
    params: Vec<String>,
    fields: Vec<(String, String)>,
    text: &'a str,
}

fn struct_decl<'a>(types: &'a str, name: &str) -> Option<StructDecl<'a>> {
    let plain = format!("pub struct {name} {{ ");
    let generic = format!("pub struct {name}<");
    for line in types.lines() {
        let (params, rest) = if let Some(rest) = line.strip_prefix(&plain) {
            (Vec::new(), rest)
        } else if line.starts_with(&generic) {
            let close = line.find('>')?;
            let params = line[generic.len()..close]
                .split(',')
                .map(|part| part.trim().to_string())
                .collect();
            let rest = line[close + 1..].strip_prefix(" { ")?;
            (params, rest)
        } else {
            continue;
        };
        let body = rest.strip_suffix(" }")?;
        let fields = split_top(body)
            .into_iter()
            .map(|field| {
                let (key, ty) = field.split_once(": ").expect("view field");
                (key.to_string(), ty.to_string())
            })
            .collect();
        return Some(StructDecl {
            params,
            fields,
            text: types,
        });
    }
    None
}

fn type_parts(ty: &str) -> (&str, Vec<&str>) {
    let ty = ty.trim();
    let base_end = ty.find(['<', '[', '(']).unwrap_or(ty.len());
    let base = &ty[..base_end];
    if ty[base_end..].starts_with('<') && ty.ends_with('>') {
        (base, split_top(&ty[base_end + 1..ty.len() - 1]))
    } else {
        (base, Vec::new())
    }
}

fn constructor_name(ty: &str, base: &str, args: &[String]) -> String {
    if args.is_empty() {
        base.to_string()
    } else if ty.contains('<') {
        format!("{}<{}>", base, args.join(", "))
    } else {
        base.to_string()
    }
}

fn render_value(types: &str, ty: &str, substitutions: &[(String, String)], path: &str) -> String {
    let mut ty = ty.trim().to_string();
    for (param, replacement) in substitutions {
        if ty == *param {
            ty = replacement.clone();
        } else {
            ty = ty.replace(&format!("<{param}>"), &format!("<{replacement}>"));
        }
    }
    match ty.as_str() {
        "bool" => return "false".into(),
        "str" => return "\"\"".into(),
        "f32" => return "0.0f32".into(),
        "f64" => return "0.0f64".into(),
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => return format!("0{ty}"),
        _ => {}
    }
    if ty.starts_with("Vec<") || ty.starts_with("Set<") {
        return "[]".into();
    }
    if ty.starts_with("Map<") {
        return "Map.new()".into();
    }
    if ty.starts_with("Option<") {
        return ".None".into();
    }
    if let Some(inner) = ty
        .strip_prefix("std.Box<")
        .and_then(|s| s.strip_suffix('>'))
    {
        return format!(
            "std.Box.new({})",
            render_value(types, inner, substitutions, path)
        );
    }
    if ty.starts_with('[') && ty.ends_with(']') {
        let inner = &ty[1..ty.len() - 1];
        if let Some((item, count)) = inner.rsplit_once("; ") {
            let value = render_value(types, item, substitutions, path);
            return format!("[{}]", vec![value; count.parse().unwrap()].join(", "));
        }
        return "[]".into();
    }
    if ty.starts_with('(') && ty.ends_with(')') {
        let inner = &ty[1..ty.len() - 1];
        if inner.trim().is_empty() {
            return "()".into();
        }
        let values = split_top(inner)
            .into_iter()
            .map(|part| render_value(types, part, substitutions, path))
            .collect::<Vec<_>>();
        return format!("({})", values.join(", "));
    }

    let (base, args) = type_parts(&ty);
    let decl =
        struct_decl(types, base).unwrap_or_else(|| panic!("missing view {base} at {path}: {ty}"));
    let args = args
        .into_iter()
        .map(|arg| arg.to_string())
        .collect::<Vec<_>>();
    let child_substitutions = decl
        .params
        .iter()
        .cloned()
        .zip(args.iter().cloned())
        .collect::<Vec<_>>();
    let mut result = format!("{} {{ ", constructor_name(&ty, base, &args));
    for (index, (field, field_ty)) in decl.fields.iter().enumerate() {
        if index != 0 {
            result.push_str(", ");
        }
        let value = render_value(
            decl.text,
            field_ty,
            &child_substitutions,
            &format!("{path}.{field}"),
        );
        write!(result, "{field}: {value}").unwrap();
    }
    result.push_str(" }");
    result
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
    for ((wx, wy), id) in &spec.entries {
        let index = (wx - spec.wx) * spec.width + (wy - spec.wy);
        writeln!(
            test,
            "    {name}.grid[{index}u64] = Option<u64>.Some({id}u64)"
        )
        .unwrap();
    }
}

fn rust_chunk_maps(specs: &[Option<MapSpec>; 4]) -> [Option<ChunkMap>; 4] {
    let mut out: [Option<ChunkMap>; 4] = [None, None, None, None];
    for (index, spec) in specs.iter().enumerate() {
        if let Some(spec) = spec {
            let mut map = ChunkMap::new(spec.player, spec.wx, spec.wy, spec.width);
            for ((wx, wy), id) in &spec.entries {
                map.set(wx - spec.wx, wy - spec.wy, Some(*id));
            }
            out[index] = Some(map);
        }
    }
    out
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
    ws.chunk_maps = rust_chunk_maps(maps);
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

fn valid_chunk(bounds: (i32, i32, i32, i32), wx: i32, wy: i32) -> bool {
    bounds.0 * 32 <= wx && bounds.1 * 32 <= wy && wx < bounds.2 * 32 + 32 && wy < bounds.3 * 32 + 32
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
    mode: AroundMode,
    chunks: Vec<ChunkSpec>,
    map: MapSpec,
}

fn around_spec(
    origin: Vec3,
    offsets: (i32, i32),
    bounds: (i32, i32, i32, i32),
    mode: AroundMode,
) -> AroundSpec {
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
        if !valid_chunk(bounds, wx, wy) {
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
        mode,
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
    let vehicle = probe_vehicle(body);
    ws.chunks = spec
        .chunks
        .iter()
        .map(|chunk| Some(rust_chunk(chunk)))
        .collect();
    let mut map = ChunkMap::new(spec.map.player, spec.map.wx, spec.map.wy, spec.map.width);
    for ((wx, wy), id) in &spec.map.entries {
        map.set(wx - spec.map.wx, wy - spec.map.wy, Some(*id));
    }
    ws.chunk_maps[0] = Some(map);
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
