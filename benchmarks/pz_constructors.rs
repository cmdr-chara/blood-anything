//! Rust-oracle tests for small workspace constructors and reset methods.
use pz_character_model::item_texture::ItemSmartTexture;
use pz_character_model::texture_creator::{SmartShader, TexRef};
use pz_erosion::category::WallVines;
use pz_world::{IsoSpriteManager, SpriteTables};
use std::fmt::Write;
use std::path::Path;

fn strings(values: &[String]) -> String {
    let mut out = String::from("[");
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            out.push_str(", ");
        }
        write!(out, "{value:?}").unwrap();
    }
    out.push(']');
    out
}

fn item_smart_texture() -> String {
    let mut tests = String::from(
        "namespace ba_pz_character_model\ntest \"item smart texture construction and clear\" {\n",
    );

    let none = ItemSmartTexture::new(None);
    assert!(none.tex_name.is_none());
    assert!(!none.dirty);
    assert!(none.job().commands.is_empty());
    tests.push_str("    let empty = item_texture__ItemSmartTexture_new(Option<str>.None)\n");
    tests.push_str("    assert empty.tex_name.is_none()\n");
    tests.push_str("    assert empty.dirty == false\n");
    tests.push_str("    assert empty.st.commands.len() == 0u64\n");
    tests.push_str("    assert item_texture__ItemSmartTexture_job(empty).commands.len() == 0u64\n");

    let texture = "media/textures/Item_é.png";
    let some = ItemSmartTexture::new(Some(texture));
    assert_eq!(some.tex_name.as_deref(), Some(texture));
    assert!(some.dirty);
    assert_eq!(some.job().commands.len(), 1);
    let command = &some.job().commands[0];
    assert_eq!(command.tex, TexRef::File(texture.to_string()));
    assert_eq!(command.shader, SmartShader::Blit);
    assert!(command.mask.is_none());
    assert!(command.params.is_empty());
    assert_eq!(command.blend, [770, 771, 1, 771]);
    assert!(command.rect.is_none());
    writeln!(
        tests,
        "    let some = item_texture__ItemSmartTexture_new(Option<str>.Some({texture:?}))"
    )
    .unwrap();
    writeln!(
        tests,
        "    assert match some.tex_name {{ .Some(n) => n == {texture:?}, .None => false }}"
    )
    .unwrap();
    tests.push_str("    assert some.dirty == true\n");
    tests.push_str("    assert some.st.commands.len() == 1u64\n");
    tests.push_str("    let c = some.st.commands[0]\n");
    writeln!(
        tests,
        "    assert match c.tex {{ .File {{ field0 }} => field0 == {texture:?}, _ => false }}"
    )
    .unwrap();
    tests.push_str("    assert match c.shader { .Blit => true, _ => false }\n");
    tests.push_str("    assert c.mask.is_none()\n");
    tests.push_str("    assert c.params.len() == 0u64\n");
    tests.push_str("    assert c.blend == [770u32, 771u32, 1u32, 771u32]\n");
    tests.push_str("    assert c.rect.is_none()\n");
    tests.push_str("    assert item_texture__ItemSmartTexture_job(some).commands.len() == 1u64\n");

    let mut cleared = ItemSmartTexture::new(Some(texture));
    cleared.clear();
    assert_eq!(cleared.tex_name.as_deref(), Some(texture));
    assert!(!cleared.dirty);
    assert!(cleared.job().commands.is_empty());
    writeln!(
        tests,
        "    let clearing = item_texture__ItemSmartTexture_new(Option<str>.Some({texture:?}))"
    )
    .unwrap();
    tests.push_str("    item_texture__ItemSmartTexture_clear(mut clearing)\n");
    writeln!(
        tests,
        "    assert match clearing.tex_name {{ .Some(n) => n == {texture:?}, .None => false }}"
    )
    .unwrap();
    tests.push_str("    assert clearing.dirty == false\n");
    tests.push_str("    assert clearing.st.commands.len() == 0u64\n");
    tests.push_str(
        "    assert item_texture__ItemSmartTexture_job(clearing).commands.len() == 0u64\n",
    );
    tests.push_str("}\n");
    tests
}

// Compile the pinned implementation here to observe its private cache state.
#[allow(dead_code)]
mod sprites {
    include!("sprites.rs");

    pub(super) fn constructor_state() -> (usize, bool) {
        let cache = SpriteCache::new();
        (cache.cache.len(), cache.named.is_none())
    }
}

fn sprite_cache() -> String {
    let (entries, unnamed) = sprites::constructor_state();
    format!(
        r#"namespace ba_pz_world_render
test "sprite cache constructor" {{
    let cache = sprites__SpriteCache_new()
    assert cache.cache.len() == {entries}u64
    assert cache.named.is_none() == {unnamed}
}}
"#
    )
}

fn flag_names() -> Vec<String> {
    [
        "collideW",
        "collideN",
        "exterior",
        "NoWallLighting",
        "doorW",
        "doorN",
        "transparentW",
        "transparentN",
        "cutW",
        "cutN",
        "solid",
        "invisible",
        "HoppableN",
        "HoppableW",
        "canPathW",
        "canPathN",
        "blocksight",
        "ForceAmbient",
        "WallSE",
        "FloorHeightOneThird",
        "FloorHeightTwoThirds",
        "CantClimb",
        "open",
        "windowW",
        "windowN",
        "WindowW",
        "WindowN",
        "diamondFloor",
        "transparentFloor",
        "solidfloor",
        "hidewalls",
        "container",
        "WallOverlay",
        "attachedSE",
        "attachedW",
        "attachedN",
        "FloorOverlay",
        "vegitation",
        "NeverCutaway",
        "HasLightOnSprite",
        "EntityScript",
        "water",
        "solidtrans",
        "blueprint",
        "BlockRain",
        "trans",
        "noStart",
        "forceRender",
        "burntOut",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn object_type_names() -> Vec<String> {
    [
        "wall",
        "doorW",
        "doorN",
        "tree",
        "windowFN",
        "windowFW",
        "isMoveAbleObject",
        "lightswitch",
        "curtainN",
        "curtainS",
        "curtainE",
        "curtainW",
        "jukebox",
        "radio",
        "doorFrN",
        "doorFrW",
        "stairsTN",
        "stairsMN",
        "stairsBN",
        "stairsTW",
        "stairsMW",
        "stairsBW",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn manager_assertions(tests: &mut String, variable: &str, manager: &IsoSpriteManager) {
    writeln!(tests, "    assert {variable}.sprites.len() == 1u64").unwrap();
    writeln!(tests, "    assert {variable}.grids.len() == 0u64").unwrap();
    writeln!(
        tests,
        "    assert match {variable}.named_map.lookup(\"\") {{ .Some(v) => v == 0u64, .None => false }}"
    )
    .unwrap();
    writeln!(
        tests,
        "    assert {variable}.named_map.lookup(\"missing\").is_none()"
    )
    .unwrap();
    for field in [
        "int_map",
        "glass_removed_window_sprites",
        "smashed_window_sprites",
    ] {
        writeln!(tests, "    assert {variable}.{field}.lookup(0).is_none()").unwrap();
    }
    for field in [
        "sprite_configs",
        "sprite_config_for_tile",
        "sprite_config_scripts",
    ] {
        writeln!(
            tests,
            "    assert {variable}.{field}.lookup(\"missing\").is_none()"
        )
        .unwrap();
    }
    writeln!(
        tests,
        "    assert {variable}.alias.property_to_id.lookup(\"missing\").is_none()"
    )
    .unwrap();
    writeln!(
        tests,
        "    assert {variable}.alias.properties.len() == 0u64"
    )
    .unwrap();

    let sprite = &manager.sprites[0];
    writeln!(tests, "    let s = {variable}.sprites[0]").unwrap();
    writeln!(
        tests,
        "    assert match s.name {{ .Some(n) => n == {:?}, .None => false }}",
        sprite.name.as_deref().unwrap()
    )
    .unwrap();
    writeln!(tests, "    assert s.tileset_name.is_none()").unwrap();
    writeln!(tests, "    assert s.id == {}", sprite.id).unwrap();
    writeln!(
        tests,
        "    assert s.tile_type.field0 == {}u8",
        sprite.tile_type.0
    )
    .unwrap();
    let flags = sprite.properties.flags();
    writeln!(
        tests,
        "    assert s.properties.sprite_flags1 == {}u64",
        flags.0
    )
    .unwrap();
    writeln!(
        tests,
        "    assert s.properties.sprite_flags2 == {}u64",
        flags.1
    )
    .unwrap();
    writeln!(tests, "    assert s.invisible == {}", sprite.invisible).unwrap();
    macro_rules! bool_assertions {
        ($($field:ident),+ $(,)?) => {$(
            writeln!(tests, "    assert s.{} == {}", stringify!($field), sprite.$field).unwrap();
        )+};
    }
    bool_assertions!(
        force_ambient,
        solidfloor,
        can_be_removed,
        attached_floor,
        cut_w,
        cut_n,
        solid,
        solid_trans,
        always_draw,
        force_render,
        move_with_wind,
        is_bush,
        treat_as_wall_order
    );
    for (field, value) in [
        ("tile_sheet_index", sprite.tile_sheet_index),
        ("firerequirement", sprite.firerequirement),
        ("wind_type", sprite.wind_type),
    ] {
        writeln!(tests, "    assert s.{field} == {value}").unwrap();
    }
    writeln!(
        tests,
        "    assert s.render_layer == {}u8",
        sprite.render_layer
    )
    .unwrap();
    for field in [
        "burnt_tile",
        "parent_object_name",
        "sprite_grid",
        "fascia_edge",
    ] {
        writeln!(tests, "    assert s.{field}.is_none()").unwrap();
    }
}

fn sprite_manager() -> String {
    let mut tests =
        String::from("namespace ba_pz_world\ntest \"iso sprite manager constructor\" {\n");
    let canonical_flags = flag_names();
    let canonical_types = object_type_names();
    let fascia = vec!["edgeA".to_string(), "edgeB".to_string()];
    let mut reversed_flags = canonical_flags.clone();
    let mut reversed_types = canonical_types.clone();
    reversed_flags.reverse();
    reversed_types.reverse();

    for (variable, flags, objects, edges) in [
        (
            "canonical",
            canonical_flags.clone(),
            canonical_types.clone(),
            fascia.clone(),
        ),
        ("reversed", reversed_flags, reversed_types, Vec::new()),
    ] {
        let tables = SpriteTables::new(flags.clone(), objects.clone(), edges.clone()).unwrap();
        let manager = IsoSpriteManager::new(tables);
        assert_eq!(manager.sprites.len(), 1);
        assert!(manager.grids.is_empty());
        assert_eq!(manager.named_map.get(""), Some(&0));
        assert!(!manager.named_map.contains_key("missing"));
        assert!(!manager.int_map.contains_key(&0));
        assert!(!manager.glass_removed_window_sprites.contains_key(&0));
        assert!(!manager.smashed_window_sprites.contains_key(&0));
        assert!(!manager.sprite_configs.contains_key("missing"));
        assert!(!manager.sprite_config_for_tile.contains_key("missing"));
        assert!(!manager.sprite_config_scripts.contains_key("missing"));
        assert!(!manager.alias.property_to_id.contains_key("missing"));
        assert!(manager.alias.properties.is_empty());
        let sprite = &manager.sprites[0];
        assert!(sprite.tileset_name.is_none());
        assert!(sprite.burnt_tile.is_none());
        assert!(sprite.parent_object_name.is_none());
        assert!(sprite.sprite_grid.is_none());
        assert!(sprite.fascia_edge.is_none());
        let table_text = manager.tables.to_text();
        writeln!(
            tests,
            "    let tables_{variable} = match (try sprite__types__SpriteTables_new({}, {}, {})) {{ .Ok(t) => t, .Err(_) => {{ assert false }} }}",
            strings(&flags),
            strings(&objects),
            strings(&edges)
        )
        .unwrap();
        writeln!(
            tests,
            "    let {variable} = sprite__manager__IsoSpriteManager_new(tables_{variable})"
        )
        .unwrap();
        manager_assertions(&mut tests, variable, &manager);
        writeln!(
            tests,
            "    assert sprite__types__SpriteTables_to_text({variable}.tables) == {table_text:?}"
        )
        .unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn wall_vines() -> String {
    let vines = WallVines::new();
    let mut tests = String::from(
        "namespace ba_pz_erosion\ntest \"wall vines constructor\" {\n    let vines = category__wall_vines__WallVines_new()\n",
    );
    writeln!(tests, "    assert vines.base.id == {}", vines.base.id).unwrap();
    writeln!(
        tests,
        "    assert vines.base.region_id == {}",
        vines.base.region_id
    )
    .unwrap();
    for (index, season) in vines.base.season_disp.iter().enumerate() {
        writeln!(
            tests,
            "    assert vines.base.season_disp[{index}].season1 == {}",
            season.season1
        )
        .unwrap();
        writeln!(
            tests,
            "    assert vines.base.season_disp[{index}].season2 == {}",
            season.season2
        )
        .unwrap();
        writeln!(
            tests,
            "    assert vines.base.season_disp[{index}].split == {}",
            season.split
        )
        .unwrap();
    }
    writeln!(
        tests,
        "    assert vines.objs.len() == {}u64",
        vines.objs.len()
    )
    .unwrap();
    tests.push_str("}\n");
    tests
}

// Compile the pinned modules in the oracle so the tests can read private
// fields directly and exercise the same private insertion method as Rust.
#[allow(dead_code)]
mod isoregion {
    use pz_world::isoregion::{get_opposite_dir, hash};
    mod regions {
        include!("isoregion_regions.rs");
    }
    pub(super) mod data {
        include!("isoregion_data.rs");
        use std::fmt::Write;

        pub(in super::super) fn test() -> String {
            let mut root = DataRoot::new();
            let manager = &root.region_manager;
            let mut text = format!(
                r#"namespace ba_pz_world
test "DataRoot construction and repeated cell insertion" {{
    let root = isoregion__data__DataRoot_new()
    assert root.cell_map.len() == {}u64
    assert root.cell_order.len() == {}u64
    assert root.chunks.len() == {}u64
    assert root.dirty_chunks.len() == {}u64
    assert root.changed_cells.len() == {}u64
    assert root.recalcs == {}
    assert root.flood_fills == {}
    assert root.merges == {}
    assert root.region_manager.world_region_count == {}
    assert root.region_manager.chunk_region_count == {}
    assert root.region_manager.next_id == {}
    assert root.region_manager.region_id_stack.len() == {}u64
"#,
                root.cell_map.len(),
                root.cell_order.len(),
                root.chunks.len(),
                root.dirty_chunks.len(),
                root.changed_cells.len(),
                root.recalcs,
                root.flood_fills,
                root.merges,
                manager.world_region_count(),
                manager.chunk_region_count(),
                manager.next_id(),
                manager.region_id_stack().count(),
            );
            for (step, id) in [0, 65536, 0, -1, 131072, -1].into_iter().enumerate() {
                root.add_cell(id);
                let cell = &root.cell_map[&id];
                writeln!(
                    text,
                    "    isoregion__data__DataRoot_add_cell(mut root, {id})"
                )
                .unwrap();
                writeln!(
                    text,
                    "    assert root.cell_map.len() == {}u64",
                    root.cell_map.len()
                )
                .unwrap();
                writeln!(
                    text,
                    "    assert root.cell_order.len() == {}u64",
                    root.cell_order.len()
                )
                .unwrap();
                for (index, value) in root.cell_order.iter().enumerate() {
                    writeln!(text, "    assert root.cell_order[{index}] == {value}").unwrap();
                }
                writeln!(
                    text,
                    "    assert root.chunks.len() == {}u64",
                    root.chunks.len()
                )
                .unwrap();
                writeln!(text, "    let cell{step} = match (try root.cell_map.get({id})).ok() {{ .Some(v) => v, .None => assert false }}").unwrap();
                writeln!(
                    text,
                    "    assert cell{step}.data_chunks.len() == {}u64",
                    cell.data_chunks.len()
                )
                .unwrap();
                writeln!(
                    text,
                    "    assert cell{step}.order.len() == {}u64",
                    cell.order.len()
                )
                .unwrap();
                writeln!(
                    text,
                    "    assert cell{step}.java_order.size == {}u64",
                    cell.java_order.len()
                )
                .unwrap();
            }
            text.push_str("}\n");
            text
        }
    }
}

fn world_spawn_test() -> String {
    let rust = pz_world::spawn_points::SpawnPoints::new();
    format!(
        r#"test "SpawnPoints new matches Rust" {{
    let points = spawn_points__SpawnPoints_new()
    assert points.points.len() == {}u64
    assert points.spawn_buildings.len() == {}u64
    assert points.spawn_building_ids.len() == {}u64
}}
"#,
        rust.points.len(),
        rust.spawn_buildings.len(),
        rust.spawn_building_ids.len(),
    )
}

#[allow(dead_code)]
mod inventory {
    include!("item_configurator.rs");
    pub(super) fn test() -> String {
        let rust = ItemConfigurator::new();
        let next_id = rust.next_id;
        format!(
            r#"namespace ba_pz_inventory
test "ItemConfigurator new matches Rust" {{
    let configurator = item_configurator__ItemConfigurator_new()
    assert configurator.next_id == {next_id}
    assert configurator.string_ids.len() == {}u64
    assert configurator.tile_ids.len() == {}u64
    assert item_configurator__ItemConfigurator_get_id_for_string(configurator, "missing") == {}
    assert item_configurator__ItemConfigurator_get_id_for_sprite(configurator, "missing") == {}
}}
"#,
            rust.string_count(),
            rust.tile_count(),
            rust.get_id_for_string("missing"),
            rust.get_id_for_sprite("missing"),
        )
    }
}

#[allow(dead_code)]
mod template {
    include!("template.rs");
    pub(super) fn test() -> String {
        let provider = ReplaceProvider::new();
        let builder = TemplateTextBuilder::new();
        format!(
            r#"namespace ba_pz_text
test "template constructors match Rust" {{
    let provider = template__ReplaceProvider_new()
    assert provider.keys.len() == {}u64
    assert template__ReplaceProvider_has_replacer(provider, "missing") == {}
    assert template__ReplaceProvider_has_replacer(provider, "MiXeD") == {}
    let builder = template__TemplateTextBuilder_new()
    assert builder.keys.len() == {}u64
}}
"#,
            provider.keys.len(),
            provider.has_replacer("missing"),
            provider.has_replacer("MiXeD"),
            builder.keys.len(),
        )
    }
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    std::fs::write(
        output.join("constructor_world_test.blood"),
        isoregion::data::test() + &world_spawn_test(),
    )?;
    std::fs::write(
        output.join("constructor_inventory_test.blood"),
        inventory::test(),
    )?;
    std::fs::write(output.join("constructor_text_test.blood"), template::test())?;
    std::fs::write(
        output.join("item_smart_texture_test.blood"),
        item_smart_texture(),
    )?;
    std::fs::write(output.join("sprite_cache_test.blood"), sprite_cache())?;
    std::fs::write(output.join("sprite_manager_test.blood"), sprite_manager())?;
    std::fs::write(output.join("wall_vines_test.blood"), wall_vines())
}
