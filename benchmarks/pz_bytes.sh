#!/bin/sh
# Run the private parsers from the translated checkout in the Rust oracle.
set -eu
crates=$1
out=$2
debug=$crates/pz-core/src/debug.rs
{
    sed -n '/^struct TzInfo {/,/^}/p' "$debug"
    echo 'impl TzInfo {'
    sed -n '/^    fn parse(data: .*Option<TzInfo> {/,/^    }/p' "$debug"
    echo '}'
    sed -n '/^        fn be32(/,/^        }/p; /^        fn be64(/,/^        }/p; /^        fn counts(/,/^        }/p' "$debug"
    sed -n '/^fn get_i32(/,/^}/p' "$crates/pz-world/src/isoregion.rs"
    # Exercise the private directory field without loading a save from disk.
    echo 'struct RegionDirectory { dir: Option<std::path::PathBuf> }'
    echo 'impl RegionDirectory {'
    sed -n '/^    pub fn directory(/,/^    }/p' "$crates/pz-world/src/isoregion.rs"
    echo '}'
} > "$out/byte_readers.rs"
audio=$crates/pz-audio/src
{
    sed -n '/^pub fn game_bank_dir(/,/^}/p' "$audio/lib.rs"
    sed -n '/^pub(crate) fn tile_definition_dir(/,/^}/p' "$crates/pz-world/src/tiledef.rs"
    sed -n '/^fn mkdirs(/,/^}/p' "$crates/pz-lua-api/src/player_db.rs"
    echo 'impl HeaderParser for MapFiles {'
    sed -n '/^    fn create_lot_header(/,/^    }/p' "$crates/pz-world/src/map_files.rs"
    echo '}'
} > "$out/path_layouts.rs"
{
    echo 'struct Save { save_dir: PathBuf }'
    echo 'impl Save {'
    sed -n '/^    pub fn file_in_save(/,/^    }/p; /^    fn read_world_version(/,/^    }/p' "$crates/pz-engine/src/iso_world.rs"
    echo '}'
} > "$out/save_version.rs"
sed '/^\/\/!/d' "$audio/riff.rs" > "$out/riff.rs"
{
    echo 'mod fsb5 {'
    sed -n '/^pub mod chunk {/,/^}/p; /^pub struct Sample {/,/^}/p; /^impl Sample {/,/^}/p' "$audio/fsb5.rs"
    echo '}'
    echo 'use fsb5::Sample;'
    sed -n '/^pub fn setup_crc(/,/^}/p' "$audio/vorbis.rs"
} > "$out/vorbis.rs"
{
    sed -n '/^fn write(dir: /,/^}/p' "$crates/pz-lua-api/src/world_save.rs"
    sed -n '/^fn write_file(/,/^}/p' "$crates/pz-lua-api/src/bind_server.rs"
    echo 'struct Monitor { monitor_id: i32, recipe_name: String, recipe_lines: Vec<String>, lines: Vec<String>, save_dir: std::path::PathBuf }'
    echo 'impl Monitor {'
    sed -n '/^    fn save_to_file(/,/^    }/p' "$crates/pz-lua-api/src/bind_monitors.rs"
    echo '}'
} > "$out/save_writers.rs"
# Record calls made by the private Rust routines while running real operations.
{
    echo 'struct SaveFolders { cache_dir: Option<PathBuf> }'
    echo 'impl SaveFolders {'
    sed -n '/^    fn handle_new_save_folder_format(/,/^    }/p' "$crates/pz-core/src/core.rs"
    echo '}'
    sed -n '/^fn backup_blam(/,/^}/p' "$crates/pz-world/src/streamer.rs"
    sed -n '/^fn finish_journal(/,/^}/p' "$crates/pz-sqlite/src/pager.rs"
} | sed 's/std::fs::/trace::/g; s/previous.exists()/trace::exists(\&previous)/; s/src.exists()/trace::exists(\&src)/' > "$out/file_operations.rs"
{
    sed -n '/^fn io_error(/,/^}/p' "$crates/pz-lua-api/src/bind_misc.rs"
    sed -n '/^fn process_path(/,/^}/p; /^pub(crate) fn base_file(/,/^}/p' "$crates/pz-characters/src/population/mod.rs"
} > "$out/display_helpers.rs"
