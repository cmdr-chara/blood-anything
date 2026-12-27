//! Rust-derived comparisons for Unix path bytes produced by PZ file-name helpers.

use std::fmt::Write;
use std::path::Path;

use pz_fs::GameFs;
use pz_popman::native::GameState;
use pz_popman::native::mcd::McdCell;
use pz_popman::native::popman::{Cell, Native};

use crate::pz_private_state::render_value;

#[path = "pz_file_names_extracted.rs"]
mod extracted;

fn q(text: impl AsRef<str>) -> String {
    let text = text.as_ref();
    format!("{text:?}").replace('$', r"\u{24}")
}

fn bytes(path: &Path) -> String {
    format!("{:?}", path.as_os_str().as_encoded_bytes())
}

fn fixture_gs() -> GameState {
    let mut gs = GameState::default();
    gs.game_mode_cache_dir = "/tmp/pz-cache-猫/".into();
    gs.game_save_world = "Save 猫".into();
    gs.subdir_chunkdata = "chunkdata dir".into();
    gs.subdir_zpop = "zpop/猫".into();
    gs
}

fn cell(x: i16, y: i16) -> Cell {
    Cell {
        x,
        y,
        chunks: Vec::new(),
        stored: 0,
        desired: 0,
        vzs: Vec::new(),
        last_repop: 0.0,
        pending_tasks: 0,
        repop_target: -1,
        repop_per: 0,
        repop_done: 0,
        loaded: false,
        from_file: false,
        dirty: false,
        last_seen_ms: 0,
        save_pending: Vec::new(),
        chunk_loaded: [0; 32],
        last_redistribute: 0.0,
    }
}

fn native_fixture() -> Native {
    let mut native = Native::new(5489);
    native.gs = fixture_gs();
    native.worker.cells = vec![cell(0, 0), cell(-2, 3)];
    native
}

fn fs_fixture_view(types: &str) -> String {
    render_value(types, "GameFs", &[], "fs")
}

fn gs_fixture_view(types: &str) -> String {
    render_value(types, "GameStateView", &[], "gs")
}

fn mcd_fixture_view(types: &str) -> String {
    render_value(types, "McdCell", &[], "cell")
}

fn popman_cell_view(types: &str) -> String {
    render_value(types, "Cell", &[], "cell")
}

fn native_fixture_view(types: &str) -> String {
    render_value(types, "NativeView", &[], "manager.native")
}

fn generate_fs(output: &Path) -> std::io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_fs/mod.blood"))?;
    let fixture = fs_fixture_view(&types);

    // `/proc` cannot contain this deterministic fixture path, so GameFs::new
    // observes canonicalization fallback without any filesystem writes.
    let root = Path::new("/proc/pz-file-names-nonexistent-1049195d");
    let fs = GameFs::new(root);
    let media = fs.media_root().to_string();

    let cases = [
        ("simple", "lua/client/main.lua"),
        ("unicode", "media/猫/λ.lua"),
        ("separators", "a//../b/"),
        ("backslash", r"a\b"),
        ("absolute", "/var/tmp/猫/absolute.lua"),
        ("empty", ""),
    ];
    let mut test = String::from(
        "namespace ba_pz_fs\nfn fsFixture(media: str) -> GameFs {\n    let fs: GameFs = ",
    );
    test.push_str(&fixture);
    test.push_str("\n    fs.media = media.clone()\n    fs\n}\n");
    test.push_str("test \"media file unix bytes\" {\n");
    for (label, sub) in cases {
        let expected = bytes(&fs.media_file(sub));
        writeln!(test, "    // {label}").unwrap();
        writeln!(
            test,
            "    assert GameFs_media_file(fsFixture({}), {}).encoded == {expected}",
            q(&media),
            q(sub)
        )
        .unwrap();
    }
    test.push_str("}\n");
    std::fs::write(output.join("fs_file_names_test.blood"), test)
}

fn popman_prelude(types: &str, prefix: &str) -> String {
    let gs = gs_fixture_view(types);
    let mcd = mcd_fixture_view(types);
    let cell = popman_cell_view(types);
    let native = native_fixture_view(types);
    format!(
        "fn {prefix}GsFixture() -> GameStateView {{
    let gs: GameStateView = {gs}
    gs.game_mode_cache_dir = \"/tmp/pz-cache-猫/\"
    gs.game_save_world = \"Save 猫\"
    gs.subdir_chunkdata = \"chunkdata dir\"
    gs.subdir_zpop = \"zpop/猫\"
    gs
}}
fn {prefix}McdCellFixture(x: i16, y: i16) -> McdCell {{
    let cell: McdCell = {mcd}
    cell.x = x
    cell.y = y
    cell
}}
fn {prefix}CellFixture(x: i16, y: i16) -> Cell {{
    let cell: Cell = {cell}
    cell.x = x
    cell.y = y
    cell
}}
fn {prefix}NativeFixture() -> NativeView {{
    let native: NativeView = {native}
    native.gs.game_mode_cache_dir = \"/tmp/pz-cache-猫/\"
    native.gs.game_save_world = \"Save 猫\"
    native.gs.subdir_chunkdata = \"chunkdata dir\"
    native.gs.subdir_zpop = \"zpop/猫\"
    native
}}
fn {prefix}NativeCells(x0: i16, y0: i16, x1: i16, y1: i16) -> NativeView {{
    let native = {prefix}NativeFixture()
    native.worker.cells = [{prefix}CellFixture(x0, y0), {prefix}CellFixture(x1, y1)]
    native
}}
"
    )
}

fn verify_cell_index_panic(native: &Native) {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = extracted::native_cell_file(native, 2);
    }));
    let _ = std::panic::take_hook();
    std::panic::set_hook(hook);
    assert!(result.is_err(), "Rust accepted Native::cell_file index 2");
}

fn generate_popman(output: &Path) -> std::io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_popman/mod.blood"))?;
    let mut test = String::from("namespace ba_pz_popman\n");
    test.push_str(&popman_prelude(&types, "popman"));

    let gs = fixture_gs();
    let native = native_fixture();
    verify_cell_index_panic(&native);

    test.push_str("test \"save file unix bytes\" {\n");
    for (label, subdir, name) in [
        ("plain", "chunkdata", "cell_0_0.bin"),
        ("unicode", "chunk data/猫", "文件 λ.bin"),
        ("empty parts", "", ""),
        ("separators", "a//../b", "x/y"),
        ("absolute looking name", "zpop", "/absolute.bin"),
        ("backslash", "zpop", r"a\b.bin"),
    ] {
        let expected = bytes(&gs.save_file(subdir, name));
        writeln!(test, "    // {label}").unwrap();
        writeln!(
            test,
            "    assert native__GameState_save_file(popmanGsFixture(), {}, {}).encoded == {expected}",
            q(subdir),
            q(name)
        )
        .unwrap();
    }
    test.push_str("}\n");

    test.push_str("test \"mcd cell file unix bytes\" {\n");
    for (x, y) in [(0, 0), (-2, 3), (i16::MIN, i16::MAX)] {
        let rust_cell = McdCell {
            x,
            y,
            chunks: Vec::new(),
            loaded: false,
            has_data: false,
            dirty: false,
            last_access: 0,
        };
        let expected = bytes(&extracted::mcd_file_name(&rust_cell, &gs));
        writeln!(
            test,
            "    assert native__mcd__McdCell_file_name(popmanMcdCellFixture({x}, {y}), popmanGsFixture()).encoded == {expected}"
        )
        .unwrap();
    }
    test.push_str("}\n");

    test.push_str("test \"zpop file unix bytes\" {\n");
    for (label, name) in [
        ("ids", "zpop_ids.bin"),
        ("unicode", "猫/λ.bin"),
        ("empty", ""),
        ("separators", "a//../b.bin"),
        ("absolute looking", "/absolute.bin"),
    ] {
        let expected = bytes(&extracted::native_zpop_file(&native, name));
        writeln!(test, "    // {label}").unwrap();
        writeln!(
            test,
            "    assert native__popman__Native_zpop_file(popmanNativeFixture(), {}).encoded == {expected}",
            q(name)
        )
        .unwrap();
    }
    test.push_str("}\n");

    test.push_str("test \"popman cell file unix bytes\" {\n");
    for ((x0, y0, x1, y1), index) in [
        ((0, 0, -2, 3), 0usize),
        ((-2, 3, 7, -9), 1usize),
        ((i16::MIN, i16::MAX, i16::MAX, i16::MIN), 1usize),
    ] {
        let mut rust_native = native_fixture();
        rust_native.worker.cells = vec![cell(x0, y0), cell(x1, y1)];
        let expected = bytes(&extracted::native_cell_file(&rust_native, index));
        writeln!(
            test,
            "    assert native__popman__Native_cell_file(popmanNativeCells({x0}, {y0}, {x1}, {y1}), {index}u64).encoded == {expected}"
        )
        .unwrap();
    }
    test.push_str("}\n");
    std::fs::write(output.join("popman_file_names_test.blood"), test)?;

    let mut negative = String::from("namespace ba_pz_popman\n");
    negative.push_str(&popman_prelude(&types, "popmanNegative"));
    negative.push_str(
        "test \"popman cell file index traps\" {\n    let ignored = native__popman__Native_cell_file(popmanNegativeNativeCells(0, 0, 1, 1), 2u64)\n}\n",
    );
    std::fs::write(output.join("popman_file_names_negative.blood.in"), negative)
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    generate_fs(output)?;
    generate_popman(output)
}
