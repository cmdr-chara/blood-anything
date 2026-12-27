//! Rust/Blood probes for ordered vehicle id sets, pending render rebuilds and
//! the StateLighting constructor. PendingRender's private fields are copied
//! from the pinned invalidate.rs so Rust can exercise the real invariants.
use std::collections::BTreeSet;
use std::fmt::Write;
use std::io;
use std::path::Path;

fn ints(values: &BTreeSet<i32>) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn assert_set(test: &mut String, field: &str, values: &BTreeSet<i32>) {
    writeln!(test, "    assert ids.{field}.len() == {}u64", values.len()).unwrap();
    for (i, value) in values.iter().enumerate() {
        writeln!(test, "    assert ids.{field}[{i}] == {value}").unwrap();
    }
}

fn vehicle_ids() -> String {
    let mut test =
        String::from("namespace ba_pz_world\ntest \"vehicle unload state and ordering\" {\n");
    let mut ids = pz_world::save::vehicles_db::VehicleIds::default();
    ids.used.extend([9, 1, 5]);
    ids.loaded.extend([-1, 5, 1, 9]);
    writeln!(
        test,
        "    let ids = VehicleIds {{ used: {}, loaded: {}, seen_chunks: [] }}",
        ints(&ids.used),
        ints(&ids.loaded)
    )
    .unwrap();
    for value in [5, 5, -1, 0, 9] {
        ids.set_vehicle_unloaded(value);
        writeln!(
            test,
            "    save__vehicles_db__VehicleIds_set_vehicle_unloaded(mut ids, {value})"
        )
        .unwrap();
        assert_set(&mut test, "loaded", &ids.loaded);
        assert_set(&mut test, "used", &ids.used);
    }
    test.push_str("}\ntest \"vehicle seen chunks packing ordering and duplicates\" {\n");
    let mut ids = pz_world::save::vehicles_db::VehicleIds::default();
    test.push_str("    let ids = VehicleIds { used: [], loaded: [], seen_chunks: [] }\n");
    for (wx, wy) in [
        (2, 3),
        (0, 1),
        (2, 3),
        (65536, 0),
        (-1, -1),
        (1, -2),
        (-2, 1),
    ] {
        ids.set_chunk_seen(wx, wy);
        writeln!(
            test,
            "    save__vehicles_db__VehicleIds_set_chunk_seen(mut ids, {wx}, {wy})"
        )
        .unwrap();
        assert_set(&mut test, "seen_chunks", &ids.seen_chunks);
    }
    test.push_str("}\n");
    test
}

// The private state and the two methods below are the exact definitions in
// crates/pz-world-render/src/invalidate.rs at the pinned revision. Keeping
// them in this module lets Rust mutate private state without weakening the
// comparison to public-only construction.
type SquarePos = (i32, i32, i32);
#[derive(Clone, Debug, Default)]
struct PendingProbe {
    squares: BTreeSet<SquarePos>,
    chunks: BTreeSet<(i32, i32)>,
    buildings: bool,
    vispoly: BTreeSet<(i32, i32, i32)>,
    puddles: BTreeSet<SquarePos>,
    cutaways_changed: bool,
    grid_occlusion_epoch: i32,
}
impl PendingProbe {
    fn new() -> Self {
        Self::default()
    }
    fn has_rebuilds(&self) -> bool {
        !self.squares.is_empty() || !self.chunks.is_empty() || self.buildings
    }
}

fn blood_pending(p: &PendingProbe) -> String {
    let triples = |values: &BTreeSet<SquarePos>| {
        format!(
            "[{}]",
            values
                .iter()
                .map(|v| format!("({}, {}, {})", v.0, v.1, v.2))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let pairs = |values: &BTreeSet<(i32, i32)>| {
        format!(
            "[{}]",
            values
                .iter()
                .map(|v| format!("({}, {})", v.0, v.1))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!(
        "PendingRender {{ squares: {}, chunks: {}, buildings: {}, vispoly: {}, puddles: {}, cutaways_changed: {}, grid_occlusion_epoch: {} }}",
        triples(&p.squares),
        pairs(&p.chunks),
        p.buildings,
        triples(&p.vispoly),
        triples(&p.puddles),
        p.cutaways_changed,
        p.grid_occlusion_epoch
    )
}

fn pending_render() -> String {
    let mut cases = Vec::new();
    cases.push(PendingProbe::new());
    let mut square = PendingProbe::new();
    for pos in [(9, 2, 0), (1, 2, 0), (9, 2, 0), (-1, 7, 3)] {
        square.squares.insert(pos);
    }
    cases.push(square);
    let mut chunk = PendingProbe::new();
    for pos in [(2, 3), (-1, 4), (2, 3)] {
        chunk.chunks.insert(pos);
    }
    cases.push(chunk);
    let mut buildings = PendingProbe::new();
    buildings.buildings = true;
    buildings.grid_occlusion_epoch = -5;
    buildings.cutaways_changed = true;
    cases.push(buildings);
    let mut mixed = PendingProbe::new();
    mixed.squares.insert((0, 0, 0));
    mixed.chunks.insert((0, 0));
    mixed.buildings = true;
    mixed.vispoly.insert((1, 2, 3));
    mixed.puddles.insert((4, 5, 6));
    cases.push(mixed);

    let mut test =
        String::from("namespace ba_pz_world_render\ntest \"pending render rebuild state\" {\n");
    for (i, case) in cases.iter().enumerate() {
        writeln!(test, "    let case{i} = {}", blood_pending(case)).unwrap();
        writeln!(
            test,
            "    assert invalidate__PendingRender_has_rebuilds(case{i}) == {}",
            case.has_rebuilds()
        )
        .unwrap();
    }
    test.push_str("}\n");
    test
}

fn lookup_type(types: &str, name: &str) -> String {
    let short = name.rsplit('.').next().unwrap();
    let prefix = format!("pub struct {short} {{ ");
    types
        .lines()
        .find_map(|line| {
            line.strip_prefix(&prefix)
                .and_then(|v| v.strip_suffix(" }"))
                .map(str::to_owned)
        })
        .unwrap_or_else(|| panic!("missing record {name}"))
}

fn split_fields(fields: &str) -> Vec<String> {
    let mut depth = 0i32;
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in fields.char_indices() {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(fields[start..i].trim().to_owned());
                start = i + 1;
            }
            _ => {}
        }
    }
    let last = fields[start..].trim();
    if !last.is_empty() {
        out.push(last.to_owned());
    }
    out
}

fn neutral_value(types: &str, ty: &str) -> String {
    match ty {
        "bool" => "false".into(),
        "str" => "\"\"".into(),
        "f32" => "0.0f32".into(),
        "f64" => "0.0f64".into(),
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => format!("0{ty}"),
        _ if ty.starts_with("Map<") => "Map.new()".into(),
        _ if ty.starts_with("Set<") => "Set.new()".into(),
        _ if ty.starts_with("Option<") => ".None".into(),
        _ if ty.starts_with("Vec<") => "[]".into(),
        _ if ty.starts_with('[') && ty.ends_with(']') => {
            let inner = &ty[1..ty.len() - 1];
            let Some((item, count)) = inner.rsplit_once("; ") else {
                panic!("array type {ty}")
            };
            let count = count.parse::<usize>().unwrap();
            let value = if item.starts_with("Option<") {
                ".None".into()
            } else {
                neutral_value(types, item)
            };
            format!("[{}]", vec![value; count].join(", "))
        }
        _ if ty.starts_with('(') && ty.ends_with(')') => {
            let parts = split_fields(&ty[1..ty.len() - 1])
                .into_iter()
                .map(|part| neutral_value(types, &part))
                .collect::<Vec<_>>();
            format!("({})", parts.join(", "))
        }
        _ => record_value(types, ty, &[]),
    }
}

fn record_value(types: &str, name: &str, inputs: &[(&str, String)]) -> String {
    let fields = lookup_type(types, name);
    let values = split_fields(&fields)
        .into_iter()
        .map(|field| {
            let (key, ty) = field.split_once(": ").unwrap();
            let value = inputs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| neutral_value(types, ty));
            format!("{key}: {value}")
        })
        .collect::<Vec<_>>();
    format!("{name} {{ {} }}", values.join(", "))
}

fn player_settings(ambient: f32) -> String {
    format!(
        "ba_pz_lighting.PlayerRenderSettings {{ rmod: 0.0f32, gmod: 0.0f32, bmod: 0.0f32, ambient: f32.from_bits({}u32), night: 0.0f32, view_distance: 0.0f32 }}",
        ambient.to_bits()
    )
}

fn state_lighting(types: &str) -> String {
    use pz_world_render::lighting::WorldLighting;
    use pz_world_render::state_light::{RenderSettings, StateLighting};

    let mut rust_lighting = WorldLighting::new();
    rust_lighting.dirty_global_lights = 7;
    rust_lighting.lock_fps = 61;
    rust_lighting.recalc_light_time = 2.5;
    let mut rust_settings = RenderSettings::new();
    rust_settings.players[2].ambient = 0.375;
    let rust_state = StateLighting::new(&rust_lighting, &rust_settings);
    let ambient = rust_state.ambient_for_player(2);
    let absent_ambient = rust_state.ambient_for_player(-1);

    let lighting = record_value(
        types,
        "WorldLighting",
        &[
            ("dirty_global_lights", "7".into()),
            ("lock_fps", "61".into()),
            ("recalc_light_time", "f32.from_bits(1075838976u32)".into()),
        ],
    )
    .replace("globals: Globals {", "globals: ba_pz_lighting.Globals {");
    let default_player = player_settings(0.0);
    let custom_player = player_settings(0.375);
    let settings = format!(
        "RenderSettings {{ players: [{default_player}, {default_player}, {custom_player}, {default_player}] }}"
    );
    let state = "state_light__StateLighting__a__new(lighting, settings)";
    let mut test = format!(
        "namespace ba_pz_world_render\ntest \"state lighting constructor\" {{\n    let lighting = {lighting}\n    let settings = {settings}\n    let state = {state}\n"
    );
    writeln!(
        test,
        "    assert state.shared_light_ints_1 == {}",
        rust_state.shared_light_ints_1
    )
    .unwrap();
    writeln!(
        test,
        "    assert state.lighting.lock_fps == {}",
        rust_state.lighting.lock_fps
    )
    .unwrap();
    writeln!(
        test,
        "    assert state.lighting.dirty_global_lights == {}",
        rust_state.lighting.dirty_global_lights
    )
    .unwrap();
    writeln!(
        test,
        "    assert state.settings.players[2].ambient.to_bits() == {}u32",
        rust_state.settings.players[2].ambient.to_bits()
    )
    .unwrap();
    writeln!(
        test,
        "    assert state_light__StateLighting__a__ambient_for_player((state).clone(), 2).to_bits() == {}u32",
        ambient.to_bits()
    )
    .unwrap();
    writeln!(
        test,
        "    assert state_light__StateLighting__a__ambient_for_player((state).clone(), -1).to_bits() == {}u32",
        absent_ambient.to_bits()
    )
    .unwrap();
    test.push_str("}\n");
    test
}

pub fn generate(output: &Path) -> io::Result<()> {
    std::fs::write(output.join("vehicle_ids_test.blood"), vehicle_ids())?;
    std::fs::write(output.join("pending_render_test.blood"), pending_render())?;
    let mut types = std::fs::read_to_string(output.join("pz_world_render/mod.blood"))?;
    types.push_str(&std::fs::read_to_string(
        output.join("pz_lighting/mod.blood"),
    )?);
    std::fs::write(
        output.join("state_lighting_test.blood"),
        state_lighting(&types),
    )
}
