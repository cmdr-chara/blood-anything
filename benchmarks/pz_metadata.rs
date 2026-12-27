//! Exercise the Rust filesystem in a fresh directory. Only relative names
//! enter the generated fixtures so the files reproduce in another checkout.
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use pz_fs::jfile;
use pz_lua_api::savefile;
use pz_render::tile_depth::TilesetDepthTexture;

include!("path_layouts.rs");

fn bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_encoded_bytes()
}

fn fixture(tests: &mut String, case: usize, queries: &[(&str, &Path)], body: &str) {
    writeln!(tests, "service Trace{case} {{ fn verify(); }}").unwrap();
    writeln!(
        tests,
        "layer Metadata{case}: BaPathMetadata, Trace{case} {{"
    )
    .unwrap();
    tests.push_str("    let trace: std.sync.Mutex<Vec<u8>> = std.sync.Mutex.new<Vec<u8>>([])\n");
    writeln!(
        tests,
        "    fn verify() {{ trace.with(|mut calls| {{ assert calls.len() == {} }}) }}",
        queries.len()
    )
    .unwrap();
    for op in ["exists", "is_dir", "is_file"] {
        writeln!(tests, "    fn {op}(path: [u8]) -> bool {{").unwrap();
        if let Some(index) = queries.iter().position(|(name, _)| *name == op) {
            let expected = queries[index].1;
            writeln!(tests, "        trace.with(|mut calls| {{\n            assert calls.len() == {index}\n            calls.push(0u8)\n        }})").unwrap();
            super::pz_bytes::check_items(tests, "path", bytes(expected));
            let value = match op {
                "exists" => expected.exists(),
                "is_dir" => expected.is_dir(),
                _ => expected.is_file(),
            };
            writeln!(tests, "        {value}").unwrap();
        } else {
            tests.push_str("        assert false\n        false\n");
        }
        tests.push_str("    }\n");
    }
    writeln!(
        tests,
        "}}\ntest \"metadata {case}\" {{\n    provide {{ Metadata{case} }} {{\n{body}\n        Trace{case}.verify()\n    }}\n}}"
    )
    .unwrap();
}

fn layout(call: &str, input: &Path, expected: &Path) -> String {
    let mut body = format!(
        "    let input = Ext_std__path__Path {{ encoded: {:?} }}\n    let result = {call}(input)\n",
        bytes(input)
    );
    super::pz_bytes::check_items(&mut body, "result.encoded", bytes(expected));
    body
}

fn examples(output: &Path) -> std::io::Result<()> {
    let mut audio = String::from("namespace ba_pz_audio\n");
    let mut world = String::from("namespace ba_pz_world\n");
    let mut render = String::from("namespace ba_pz_render\n");
    let mut paths = String::from("namespace ba_pz_fs\n");
    let mut saves = String::from("namespace ba_pz_lua_api\n");

    let game = Path::new("game");
    let media = game.join("media");
    let grouped = media.join("tile_definitions");
    let desktop = media.join("sound/banks/Desktop");
    let bank = media.join("sound/banks/ZomboidSound.strings.bank");
    fs::create_dir_all(&media)?;
    let texture = TilesetDepthTexture::new(&media, "猫", 0, 0, false);
    for case in 0..3 {
        if case == 1 {
            fs::create_dir_all(&desktop)?;
            fs::create_dir(&grouped)?;
            fs::create_dir(media.join("depthmaps"))?;
            fs::write(texture.path(), [])?;
        }
        if case == 2 {
            fs::write(&bank, [])?;
            fs::remove_dir(&grouped)?;
            fs::write(&grouped, [])?;
            fs::remove_file(texture.path())?;
        }
        let mut queries = vec![("is_dir", desktop.as_path())];
        if desktop.is_dir() {
            queries.push(("is_file", &bank));
        }
        fixture(
            &mut audio,
            case,
            &queries,
            &layout("game_bank_dir", game, &game_bank_dir(game)),
        );
        fixture(
            &mut world,
            case,
            &[("is_dir", &grouped)],
            &layout("tile_definition_dir", &media, &tile_definition_dir(&media)),
        );
        let state = format!(
            "TilesetDepthTexture {{ name: \"猫\", columns: 0, rows: 0, is_2x: false, tiles: [], path: Ext_std__path__PathBuf {{ encoded: {:?} }} }}",
            bytes(texture.path())
        );
        fixture(
            &mut render,
            case,
            &[("exists", texture.path())],
            &format!(
                "    assert tile_depth__texture__TilesetDepthTexture_file_exists({state}) == {}",
                texture.file_exists()
            ),
        );
    }

    fs::write("猫", [])?;
    for (case, input) in ["missing", "game", "game/", "game//media", "猫", "猫/"]
        .iter()
        .enumerate()
    {
        let queries = [("is_dir", Path::new(input))];
        let expected = jfile::uri_path(input);
        fixture(
            &mut paths,
            case,
            if input.ends_with('/') { &[] } else { &queries },
            &format!("    assert uri_path({input:?}) == {expected:?}"),
        );
        let normalized = jfile::normalize(input);
        let path = Path::new(&normalized);
        fixture(
            &mut saves,
            case,
            &[("exists", path), ("is_dir", path)],
            &format!(
                "    assert exists_2({input:?}) == {}\n    assert is_directory({input:?}) == {}",
                savefile::exists(input),
                savefile::is_directory(input)
            ),
        );
    }
    for (name, tests) in [
        ("audio", audio),
        ("world", world),
        ("render", render),
        ("paths", paths),
        ("saves", saves),
    ] {
        fs::write(output.join(format!("metadata_{name}_test.blood")), tests)?;
    }
    Ok(())
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let output = output.canonicalize()?;
    let cwd = std::env::current_dir()?;
    let sandbox = output.join(format!("metadata-{}", std::process::id()));
    fs::create_dir(&sandbox)?;
    std::env::set_current_dir(&sandbox)?;
    let result = examples(&output).and_then(|()| super::pz_reads::generate(&output));
    std::env::set_current_dir(cwd)?;
    fs::remove_dir_all(sandbox)?;
    result
}
