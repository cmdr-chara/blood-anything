//! Rust-backed constructor proofs for simple workspace value types.

use std::fmt::Write;

use crate::copied::data::DataRoot as CopiedDataRoot;
use pz_inventory::item_configurator::ItemConfigurator;
use pz_text::template::{ReplaceProvider, TemplateTextBuilder};
use pz_world::spawn_points::SpawnPoints;

fn ulen(value: usize) -> String {
    format!("{value}u64")
}

fn bool_text(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn world_test() -> String {
    let mut rust_root = CopiedDataRoot::new();
    let initial_order = rust_root.oracle_cell_order();
    let initial_map_len = rust_root.oracle_cell_map_len();
    let initial_chunks_len = rust_root.oracle_chunks_len();
    let initial_changed = rust_root.changed_cells.len();
    let initial_counts = (
        rust_root.recalcs,
        rust_root.flood_fills,
        rust_root.merges,
        rust_root.region_manager.world_region_count(),
        rust_root.region_manager.chunk_region_count(),
        rust_root.region_manager.next_id(),
        rust_root.region_manager.region_id_stack().count(),
    );

    let ids = [0, 65536, 0, -1, 131072, -1];
    let mut states = Vec::new();
    for &id in &ids {
        rust_root.oracle_add_cell(id);
        states.push((
            id,
            rust_root.oracle_cell_order(),
            rust_root.oracle_cell_map_len(),
            rust_root.oracle_chunks_len(),
            rust_root.oracle_cell_state(id),
        ));
    }

    let mut text = String::from(
        r#"namespace ba_pz_world
test "DataRoot new and add_cell match Rust" {
    let root = isoregion__data__DataRoot_new()
"#,
    );
    writeln!(text, "    assert root.cell_map.len() == {}", ulen(initial_map_len)).unwrap();
    writeln!(text, "    assert root.cell_order.len() == {}", ulen(initial_order.len())).unwrap();
    writeln!(text, "    assert root.chunks.len() == {}", ulen(initial_chunks_len)).unwrap();
    writeln!(text, "    assert root.changed_cells.len() == {}", ulen(initial_changed)).unwrap();
    writeln!(text, "    assert root.recalcs == {}", initial_counts.0).unwrap();
    writeln!(text, "    assert root.flood_fills == {}", initial_counts.1).unwrap();
    writeln!(text, "    assert root.merges == {}", initial_counts.2).unwrap();
    writeln!(text, "    assert root.region_manager.world_region_count == {}", initial_counts.3).unwrap();
    writeln!(text, "    assert root.region_manager.chunk_region_count == {}", initial_counts.4).unwrap();
    writeln!(text, "    assert root.region_manager.next_id == {}", initial_counts.5).unwrap();
    writeln!(text, "    assert root.region_manager.region_id_stack.len() == {}", ulen(initial_counts.6)).unwrap();

    for (step, (id, order, map_len, chunks_len, cell_state)) in states.into_iter().enumerate() {
        writeln!(text, "    isoregion__data__DataRoot_add_cell(mut root, {id})").unwrap();
        writeln!(text, "    assert root.cell_map.len() == {}", ulen(map_len)).unwrap();
        writeln!(text, "    assert root.cell_order.len() == {}", ulen(order.len())).unwrap();
        for (index, value) in order.iter().enumerate() {
            writeln!(text, "    assert root.cell_order[{index}] == {value}").unwrap();
        }
        writeln!(text, "    assert root.chunks.len() == {}", ulen(chunks_len)).unwrap();
        let (chunk_entries, chunk_order, java_len) = cell_state.expect("inserted cell");
        writeln!(text, "    let cell{step} = match (try root.cell_map.get({id})).ok() {{ .Some(v) => v, .None => {{ assert false }} }}").unwrap();
        writeln!(text, "    assert cell{step}.data_chunks.len() == {}", ulen(chunk_entries)).unwrap();
        writeln!(text, "    assert cell{step}.order.len() == {}", ulen(chunk_order.len())).unwrap();
        writeln!(text, "    assert cell{step}.java_order.size == {}", ulen(java_len)).unwrap();
    }
    text.push_str("}\n");
    text
}

fn world_spawn_test() -> String {
    let rust = SpawnPoints::new();
    format!(
        r#"test "SpawnPoints new matches Rust" {{
    let points = spawn_points__SpawnPoints_new()
    assert points.points.len() == {}
    assert points.spawn_buildings.len() == {}
    assert points.spawn_building_ids.len() == {}
}}
"#,
        ulen(rust.points.len()),
        ulen(rust.spawn_buildings.len()),
        ulen(rust.spawn_building_ids.len()),
    )
}

fn inventory_test() -> String {
    let rust = ItemConfigurator::new();
    let debug = format!("{rust:?}");
    let next_id = debug
        .split("next_id: ")
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .expect("ItemConfigurator debug next_id")
        .parse::<i32>()
        .expect("ItemConfigurator numeric next_id");
    format!(
        r#"namespace ba_pz_inventory
test "ItemConfigurator new matches Rust" {{
    let configurator = item_configurator__ItemConfigurator_new()
    assert configurator.next_id == {next_id}
    assert configurator.string_ids.len() == {}
    assert configurator.tile_ids.len() == {}
    assert item_configurator__ItemConfigurator_get_id_for_string(configurator, "missing") == {}
    assert item_configurator__ItemConfigurator_get_id_for_sprite(configurator, "missing") == {}
}}
"#,
        ulen(rust.string_count()),
        ulen(rust.tile_count()),
        rust.get_id_for_string("missing"),
        rust.get_id_for_sprite("missing"),
    )
}

fn text_test() -> String {
    let provider = ReplaceProvider::new();
    let builder = TemplateTextBuilder::new();
    assert_eq!(format!("{provider:?}"), "ReplaceProvider { keys: {} }");
    assert_eq!(format!("{builder:?}"), "TemplateTextBuilder { keys: {} }");
    format!(
        r#"namespace ba_pz_text
test "template constructors match Rust" {{
    let provider = template__ReplaceProvider_new()
    assert provider.keys.len() == 0u64
    assert template__ReplaceProvider_has_replacer(provider, "missing") == {}
    assert template__ReplaceProvider_has_replacer(provider, "MiXeD") == {}
    let builder = template__TemplateTextBuilder_new()
    assert builder.keys.len() == 0u64
}}
"#,
        bool_text(provider.has_replacer("missing")),
        bool_text(provider.has_replacer("MiXeD")),
    )
}

pub fn tests() -> Vec<(&'static str, String)> {
    vec![
        ("constructor_world_test.blood", world_test() + &world_spawn_test()),
        ("constructor_inventory_test.blood", inventory_test()),
        ("constructor_text_test.blood", text_test()),
    ]
}
