#!/bin/sh
# Extract the private pinned world-key implementation for pz_lua_world_keys.rs.
# The repository carries only this extractor; the oracle copies the pinned Rust
# source into its temporary build directory at generation time.
set -eu
crates=$1
out=$2

if git -C "$crates/.." rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    test "$(git -C "$crates/.." rev-parse HEAD)" = 1049195dbbef05fd72a2dead13ce44478d17441f
fi

src=$crates/pz-lua-api/src/bind_world.rs
{
    cat <<'RS'
use pz_kahlua::LuaObject;
use pz_world::{BuildingIdx, RoomIdx};
use std::any::Any;
use std::cell::Cell;

RS
    awk '/^thread_local! / && !seen {inside=1; seen=1} inside {print} inside && /^}/ {exit}' "$src" | grep -v 'static WORLD:' | grep -v 'static HANDLES:'
    echo
    sed -n '/^#\[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)\]$/,/^}/p' "$src"
    echo
    sed -n '/^impl ZoneClass {/,/^}/p' "$src"
    echo
    sed -n '/^impl Key {/,/^}/p' "$src"
    echo
    sed -n '/^const RECT_CLASS:/p' "$src"
    echo
    sed -n '/^struct Handle {/,/^}/p' "$src"
    echo
    sed -n '/^impl LuaObject for Handle {/,/^}/p' "$src"
    cat <<'RS'

pub fn set_generations(meta: u64, cell: u64) {
    META_GEN.with(|generation| generation.set(meta));
    CELL_GEN.with(|generation| generation.set(cell));
}

fn keys() -> Vec<(&'static str, Key)> {
    vec![
        ("world", Key::World),
        ("meta_grid", Key::MetaGrid),
        ("cell", Key::Cell),
        ("meta_cell", Key::MetaCell(i32::MIN, -1)),
        ("meta_chunk", Key::MetaChunk(-7, i32::MAX)),
        ("room", Key::Room(11)),
        ("iso_room", Key::IsoRoom(RoomIdx(13))),
        ("iso_building", Key::IsoBuilding(BuildingIdx(17))),
        ("building", Key::Building(19)),
        ("meta_object", Key::MetaObject(23, 29)),
        ("room_rect", Key::RoomRect(31, 37)),
        ("chunk", Key::Chunk(-41, 43)),
        ("square", Key::Square(-47, 53, -59)),
        ("zone", Key::Zone(61, ZoneClass::Zone)),
        ("vehicle_zone", Key::Zone(67, ZoneClass::Vehicle)),
        ("mannequin_zone", Key::Zone(71, ZoneClass::Mannequin)),
        ("worldgen_zone", Key::Zone(73, ZoneClass::WorldGen)),
        ("animal_zone", Key::Zone(79, ZoneClass::Animal)),
    ]
}

fn rows_at(stage: u8) -> Vec<(u8, &'static str, bool, u64, String, String)> {
    keys()
        .into_iter()
        .map(|(name, key)| {
            let handle = Handle { key, generation: 103 };
            (
                stage,
                name,
                key.is_meta(),
                key.generation(),
                key.class().to_string(),
                handle.class_name().to_string(),
            )
        })
        .collect()
}

pub fn probe_rows() -> Vec<(u8, u64, u64, &'static str, bool, u64, String, String)> {
    let mut out = Vec::new();
    for (stage, meta, cell) in [
        (0, 41, 97),
        (1, 42, 97),
        (2, 42, 98),
        (3, u64::MAX, 0),
    ] {
        set_generations(meta, cell);
        out.extend(rows_at(stage).into_iter().map(
            |(stage, name, meta_key, generation, class, handle_class)| {
                (stage, meta, cell, name, meta_key, generation, class, handle_class)
            },
        ));
    }
    out
}
RS
} > "$out/world_keys_extracted.rs"

grep -q '^enum Key {' "$out/world_keys_extracted.rs"
grep -q '^enum ZoneClass {' "$out/world_keys_extracted.rs"
grep -q '^impl Key {' "$out/world_keys_extracted.rs"
grep -q '^impl LuaObject for Handle {' "$out/world_keys_extracted.rs"
grep -q '^    static META_GEN' "$out/world_keys_extracted.rs"
grep -q '^    static CELL_GEN' "$out/world_keys_extracted.rs"
grep -q '^pub fn probe_rows' "$out/world_keys_extracted.rs"
