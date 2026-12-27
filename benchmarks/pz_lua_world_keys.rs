//! Compare private world-key getters extracted from the pinned workspace.

use std::fmt::Write;
use std::path::Path;

#[path = "world_keys_extracted.rs"]
mod world_keys_probe;

fn q(text: impl AsRef<str>) -> String {
    let text = text.as_ref();
    format!("{text:?}").replace('$', r"\u{24}")
}

fn enum_name(types: &str, needle: &str) -> String {
    types
        .lines()
        .find(|line| line.starts_with("pub enum ") && line.contains(needle))
        .and_then(|line| line.split_whitespace().nth(2))
        .unwrap_or_else(|| panic!("missing enum containing {needle}"))
        .to_string()
}

fn handle_name(types: &str, key: &str) -> String {
    let field = format!("key: {key}");
    types
        .lines()
        .find(|line| line.starts_with("pub struct ") && line.contains(&field))
        .and_then(|line| line.split_whitespace().nth(2))
        .expect("missing world Handle struct")
        .to_string()
}

fn require_function(module: &str, name: &str) {
    assert!(
        module.lines().any(|line| {
            (line.starts_with("pub fn ") || line.starts_with("priv fn ")) && line.contains(name)
        }),
        "missing translated function {name}"
    );
}

fn generation_services(module: &str) -> (String, String) {
    let start = module
        .find("fn bind_world__Key_generation")
        .expect("missing Key::generation");
    let rest = &module[start + 1..];
    let end = ["\npub fn ", "\npriv fn ", "\n// TODO"]
        .into_iter()
        .filter_map(|marker| rest.find(marker))
        .min()
        .map(|pos| start + 1 + pos)
        .unwrap_or(module.len());
    let body = &module[start..end];
    let mut services = Vec::new();
    for (get, _) in body.match_indices(".get()") {
        let prefix = &body[..get];
        let tail_start = prefix
            .char_indices()
            .rev()
            .find_map(|(pos, ch)| (!ch.is_ascii_alphanumeric() && ch != '_').then_some(pos + 1))
            .unwrap_or(0);
        let name = &prefix[tail_start..];
        if name.starts_with("BaThreadCell") && !services.iter().any(|seen| seen == name) {
            services.push(name.to_string());
        }
    }
    assert_eq!(services.len(), 2, "Key::generation thread cells: {services:?}");
    (services[0].clone(), services[1].clone())
}

fn key_expr(name: &str, key: &str, zone: &str) -> String {
    match name {
        "world" => format!("{key}.World"),
        "meta_grid" => format!("{key}.MetaGrid"),
        "cell" => format!("{key}.Cell"),
        "meta_cell" => format!("{key}.MetaCell {{ field0: -2147483648i32, field1: -1 }}"),
        "meta_chunk" => format!("{key}.MetaChunk {{ field0: -7, field1: 2147483647 }}"),
        "room" => format!("{key}.Room {{ field0: 11 }}"),
        "iso_room" => format!("{key}.IsoRoom {{ field0: ba_pz_world.RoomIdx {{ field0: 13 }} }}"),
        "iso_building" => format!("{key}.IsoBuilding {{ field0: ba_pz_world.BuildingIdx {{ field0: 17 }} }}"),
        "building" => format!("{key}.Building {{ field0: 19 }}"),
        "meta_object" => format!("{key}.MetaObject {{ field0: 23, field1: 29 }}"),
        "room_rect" => format!("{key}.RoomRect {{ field0: 31, field1: 37 }}"),
        "chunk" => format!("{key}.Chunk {{ field0: -41, field1: 43 }}"),
        "square" => format!("{key}.Square {{ field0: -47, field1: 53, field2: -59 }}"),
        "zone" => format!("{key}.Zone {{ field0: 61, field1: {zone}.Zone }}"),
        "vehicle_zone" => format!("{key}.Zone {{ field0: 67, field1: {zone}.Vehicle }}"),
        "mannequin_zone" => format!("{key}.Zone {{ field0: 71, field1: {zone}.Mannequin }}"),
        "worldgen_zone" => format!("{key}.Zone {{ field0: 73, field1: {zone}.WorldGen }}"),
        "animal_zone" => format!("{key}.Zone {{ field0: 79, field1: {zone}.Animal }}"),
        _ => panic!("unknown key case {name}"),
    }
}

fn layer(name: &str, service: &str) -> String {
    format!(
        "layer {name}: {service} {{
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    fn get() -> u64 {{ state.load(std.sync.Ordering.Acquire) }}
    fn set(value: u64) {{ state.store(value, std.sync.Ordering.Release) }}
}}
"
    )
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let rows = world_keys_probe::probe_rows();
    assert_eq!(rows.len(), 4 * 18);
    assert!(rows.iter().all(|row| row.6 == row.7));

    let types = std::fs::read_to_string(output.join("pz_lua_api/mod.blood"))?;
    let module = std::fs::read_to_string(output.join("pz_lua_api/bind_world/mod.blood"))?;
    let key = enum_name(&types, "MetaGrid");
    let zone = enum_name(&types, "Mannequin");
    let handle = handle_name(&types, &key);
    for function in [
        "bind_world__Key_is_meta",
        "bind_world__Key_generation",
        "bind_world__Key_class",
        "bind_world__Handle_class_name",
    ] {
        require_function(&module, function);
    }
    let (meta_service, cell_service) = generation_services(&module);

    let mut test = String::from("namespace ba_pz_lua_api\n");
    test.push_str(&layer("MetaGeneration", &meta_service));
    test.push_str(&layer("CellGeneration", &cell_service));
    test.push_str("test \"world key classes and generations\" {\n    provide { MetaGeneration, CellGeneration } {\n");
    let mut stage = u8::MAX;
    for (row_stage, meta, cell, name, is_meta, generation, class, handle_class) in rows {
        if stage != row_stage {
            stage = row_stage;
            writeln!(test, "        {meta_service}.set({meta}u64)").unwrap();
            writeln!(test, "        {cell_service}.set({cell}u64)").unwrap();
        }
        let expr = key_expr(name, &key, &zone);
        writeln!(test, "        assert bind_world__Key_is_meta({expr}) == {is_meta}").unwrap();
        writeln!(test, "        assert bind_world__Key_generation({expr}) == {generation}u64").unwrap();
        writeln!(test, "        assert bind_world__Key_class({expr}) == {}", q(class)).unwrap();
        writeln!(
            test,
            "        assert bind_world__Handle_class_name({handle} {{ key: {expr}, generation: 103u64 }}) == {}",
            q(handle_class)
        )
        .unwrap();
    }
    test.push_str("    }\n}\n");
    std::fs::write(output.join("lua_world_keys_test.blood"), test)
}
