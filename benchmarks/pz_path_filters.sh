#!/bin/sh
# Extract the pure filtered-split path helpers and the constructor caller.
set -eu
crates=$1
out=$2
mods="$crates/pz-fs/src/mods.rs"
jfile="$crates/pz-fs/src/jfile.rs"
savefile="$crates/pz-lua-api/src/savefile.rs"
{
    sed -n '/^pub struct GameVersion {/,/^}/p' "$mods"
    sed -n '/^pub struct PackFile {/,/^}/p' "$mods"
    sed -n '/^pub struct TileDef {/,/^}/p' "$mods"
    sed -n '/^pub struct ModInfo {/,/^}/p' "$mods"
    echo 'impl ModInfo {'
    sed -n '/^    pub fn new(dir: &str, common_dir: String, version_dir: String) -> Self {/,/^    }/p' "$mods"
    echo '}'
    sed -n '/^fn grandparent_name/,/^}/p' "$mods"
    sed -n '/^pub fn is_valid_steam_id/,/^}/p' "$mods"
    echo 'pub mod jfile {'
    echo 'pub const SEP: char = std::path::MAIN_SEPARATOR;'
    sed -n '/^pub fn normalize/,/^}/p' "$jfile"
    echo '}'
    echo 'use self::jfile::SEP;'
    sed -n '/^pub fn file_name/,/^}/p' "$savefile"
    sed -n '/^pub fn save_name/,/^}/p' "$savefile"
} > "$out/path_filters_extracted.rs"
grep -q '^fn grandparent_name' "$out/path_filters_extracted.rs"
grep -q '^pub fn save_name' "$out/path_filters_extracted.rs"
grep -q '^pub struct ModInfo' "$out/path_filters_extracted.rs"
