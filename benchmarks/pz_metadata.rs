//! Exercise the Rust filesystem in a fresh directory. Only relative names
//! enter the generated fixtures so the files reproduce in another checkout.
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use pz_fs::jfile;
use pz_lua_api::savefile;
use pz_lua_api::savefile::exists;
use pz_render::tile_depth::TilesetDepthTexture;
use pz_world::{LotHeader, MapFiles};

// Run the private method on the real MapFiles without reading a directory.
trait HeaderParser {
    fn create_lot_header(&mut self, fixed2x: bool, file_name: &str) -> Option<LotHeader>;
}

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

fn absolute_paths(tests: &mut String) {
    for (case, (path, cwd)) in [
        ("", "/keep//"),
        ("/", "/ignored"),
        ("///a//b/", "/other"),
        ("a//b/", "/base///"),
        (".././file", "/"),
        ("猫/λ", "/家"),
        ("a\0b", ""),
        (r"C:\folder", "/base"),
    ]
    .into_iter()
    .enumerate()
    {
        let expected = jfile::absolute(path, cwd);
        writeln!(tests, "test \"absolute path {case}\" {{\n    assert absolute({path:?}, {cwd:?}) == {expected:?}\n}}").unwrap();
    }
}

fn lot_headers(tests: &mut String) {
    for (x, y) in [(0, 0), (-23, 17), (i32::MAX, -1)] {
        let h = pz_world::LotHeader::new(x, y);
        writeln!(
            tests,
            "test \"lot header {x} {y}\" {{\n    let h = map_files__LotHeader_new({x}, {y})"
        )
        .unwrap();
        for (field, value) in [
            ("cell_x", h.cell_x),
            ("cell_y", h.cell_y),
            ("width", h.width),
            ("height", h.height),
            ("min_level", h.min_level),
            ("max_level", h.max_level),
            ("version", h.version),
        ] {
            writeln!(tests, "    assert h.{field} == {value}").unwrap();
        }
        writeln!(tests, "    assert h.fixed2x == {}", h.fixed2x).unwrap();
        writeln!(tests, "    assert h.map_files == {}", h.map_files).unwrap();
        writeln!(tests, "    assert h.file_name == {:?}", h.file_name).unwrap();
        writeln!(
            tests,
            "    assert h.tiles_used.len() == {}",
            h.tiles_used.len()
        )
        .unwrap();
        super::pz_bytes::check_items(
            tests,
            "h.absolute_file_path.encoded",
            bytes(&h.absolute_file_path),
        );
        super::pz_bytes::check_items(tests, "h.adjacent_cells", &h.adjacent_cells);
        let first = h.get_zombie_intensity(0);
        assert!((1..1024).all(|i| h.get_zombie_intensity(i) == first));
        writeln!(tests, "    for i in 0u64..1024u64 {{\n        assert map_files__LotHeader_get_zombie_intensity(h, i) == {first}\n    }}\n}}").unwrap();
    }
}

fn parsed_headers(output: &Path) -> std::io::Result<()> {
    let root = PathBuf::from("maps/猫");
    let mut files = MapFiles::new("map", root.clone(), 3, 7);
    let mut tests =
        String::from("namespace ba_pz_world\ntest \"lot header bounds after each filename\" {\n");
    writeln!(
        tests,
        "    let root = Ext_std__path__PathBuf {{ encoded: {:?} }}",
        bytes(&root)
    )
    .unwrap();
    tests.push_str("    let files = map_files__MapFiles_new(\"map\", move root, 3, 7)\n");
    for (i, name) in [
        "invalid",
        "7",
        "1_x.lotheader",
        "-3_7.lotheader",
        " 5 _ -8.lotheader",
        "99_2147483648.lotheader",
        "0_0_extra",
        "-12_23.lotheader",
        "1_2.lotheader",
    ]
    .iter()
    .enumerate()
    {
        let fixed = i % 2 == 0;
        let result = files.create_lot_header(fixed, name);
        writeln!(tests, "    let parsed{i} = map_files__MapFiles_create_lot_header(mut files, {fixed}, {name:?})").unwrap();
        if let Some(h) = result {
            writeln!(
                tests,
                "    assert match parsed{i} {{ .None => false, .Some(h{i}) => {{"
            )
            .unwrap();
            writeln!(
                tests,
                "    assert h{i}.cell_x == {} && h{i}.cell_y == {}",
                h.cell_x, h.cell_y
            )
            .unwrap();
            writeln!(
                tests,
                "    assert h{i}.fixed2x == {} && h{i}.map_files == {}",
                h.fixed2x, h.map_files
            )
            .unwrap();
            writeln!(tests, "    assert h{i}.file_name == {:?}", h.file_name).unwrap();
            super::pz_bytes::check_items(
                &mut tests,
                &format!("h{i}.absolute_file_path.encoded"),
                bytes(&h.absolute_file_path),
            );
            tests.push_str("    true\n    } }\n");
        } else {
            writeln!(tests, "    assert parsed{i}.is_none()").unwrap();
        }
        writeln!(
            tests,
            "    assert files.min_x == {} && files.max_x == {}",
            files.min_x, files.max_x
        )
        .unwrap();
        writeln!(
            tests,
            "    assert files.min_y == {} && files.max_y == {}",
            files.min_y, files.max_y
        )
        .unwrap();
    }
    tests.push_str("}\n");
    fs::write(output.join("parsed_headers_test.blood"), tests)
}

fn examples(output: &Path) -> std::io::Result<()> {
    parsed_headers(output)?;
    let mut audio = String::from("namespace ba_pz_audio\n");
    let mut world = String::from("namespace ba_pz_world\n");
    let mut render = String::from("namespace ba_pz_render\n");
    let mut paths = String::from("namespace ba_pz_fs\n");
    let mut saves = String::from("namespace ba_pz_lua_api\n");
    absolute_paths(&mut paths);
    lot_headers(&mut world);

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

// Replay the ordered effects. mkdirs queries existence and ignores the
// creation error, whereas ensure_subdirectories_exist propagates it.
fn directory_case(
    tests: &mut String,
    case: usize,
    lookup: Option<(&Path, bool)>,
    paths: &[PathBuf],
    error: Option<&std::io::Error>,
    body: &str,
) {
    let op = "seen.fetch_add(1u64, std.sync.Ordering.AcqRel)";
    let mut checks = String::new();
    let mut metadata = "";
    if let Some((path, exists)) = lookup {
        metadata = ", BaPathMetadata";
        writeln!(
            checks,
            "    fn is_file(path: [u8]) -> bool {{ assert false }}
    fn is_dir(path: [u8]) -> bool {{ assert false }}
    fn exists(path: [u8]) -> bool {{
        assert {op} == 0"
        )
        .unwrap();
        super::pz_bytes::check_items(&mut checks, "path", bytes(path));
        writeln!(checks, "        {exists}\n    }}").unwrap();
    }
    let offset = usize::from(lookup.is_some());
    let count = paths.len() + offset;
    writeln!(
        tests,
        r#"
service Steps{case} {{ fn total() -> u64; }}
layer Directories{case}: BaDirectoryCreate, Steps{case}{metadata} {{
    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn total() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}
{checks}
    fn create_dir(path: [u8]) -> std.Result<(), BaIoError> {{ assert false }}
    fn create_dir_all(path: [u8]) -> std.Result<(), BaIoError> {{
        let step = {op}"#
    )
    .unwrap();
    for (index, path) in paths.iter().enumerate() {
        writeln!(tests, "        if step == {} {{", index + offset).unwrap();
        super::pz_bytes::check_items(tests, "path", bytes(path));
        if let Some(e) = error.filter(|_| index + 1 == paths.len()) {
            writeln!(tests,"            return std.Result<(), BaIoError>.Err(BaIoError {{ kind: BaIoErrorKind.{:?}, message: {:?} }})", e.kind(),e.to_string()).unwrap();
        } else {
            tests.push_str("            return std.Result<(), BaIoError>.Ok(())\n");
        }
        tests.push_str("        }\n");
    }
    writeln!(
        tests,
        r#"        assert false
    }}
}}
test "save directories {case}" {{
    provide {{ Directories{case} }} {{
{body}
        assert Steps{case}.total() == {count}
    }}
}}"#
    )
    .unwrap();
}

fn directories(output: &Path) -> std::io::Result<()> {
    let mut tests = String::from("namespace ba_pz_lua_api\n");
    fs::write("regular", [])?;
    for (case, name) in ["owner//猫", "owner/猫", "regular", "regular/child"]
        .into_iter()
        .enumerate()
    {
        let path = PathBuf::from(jfile::normalize(name));
        let exists = savefile::exists(name);
        mkdirs(name);
        let paths = if exists {
            &[][..]
        } else {
            std::slice::from_ref(&path)
        };
        let error = if !exists && !path.is_dir() {
            Some(fs::create_dir_all(&path).unwrap_err())
        } else {
            None
        };
        directory_case(
            &mut tests,
            case,
            Some((&path, exists)),
            paths,
            error.as_ref(),
            &format!("        mkdirs({name:?})"),
        );
    }

    let children = ["apop", "chunkdata", "map", "zpop", "metagrid"];
    for (case, blocked) in [None, Some(0), Some(2), Some(4)].into_iter().enumerate() {
        let root = PathBuf::from(format!("world{case}"));
        if let Some(index) = blocked {
            fs::create_dir(&root)?;
            fs::write(root.join(children[index]), [])?;
        }
        let result = pz_lua_api::world_save::ensure_subdirectories_exist(&root);
        assert_eq!(result.is_err(), blocked.is_some());
        let completed = blocked.unwrap_or(children.len());
        let mut paths = Vec::new();
        for (index, child) in children.iter().enumerate() {
            let path = root.join(child);
            assert_eq!(path.is_dir(), index < completed);
            if index <= completed {
                paths.push(path);
            }
        }
        let call = format!(
            "ensure_subdirectories_exist(Ext_std__path__Path {{ encoded: {:?} }})",
            bytes(&root)
        );
        let body = match &result {
            Ok(()) => format!("        {call}?"),
            Err(e) => format!("        let err = match (try {call}) {{ .Ok(_) => {{ assert false }}, .Err(e) => e.value }}
        assert err.kind == BaIoErrorKind.{:?}
        assert err.message == {:?}",e.kind(),e.to_string()),
        };
        directory_case(
            &mut tests,
            case + 4,
            None,
            &paths,
            result.as_ref().err(),
            &body,
        );
    }
    fs::write(output.join("save_dirs_test.blood"), tests)
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let output = output.canonicalize()?;
    let cwd = std::env::current_dir()?;
    let sandbox = output.join(format!("metadata-{}", std::process::id()));
    fs::create_dir(&sandbox)?;
    std::env::set_current_dir(&sandbox)?;
    let result = examples(&output)
        .and_then(|()| directories(&output))
        .and_then(|()| super::pz_reads::generate(&output))
        .and_then(|()| super::pz_writes::generate(&output))
        .and_then(|()| super::pz_operations::generate(&output));
    std::env::set_current_dir(cwd)?;
    fs::remove_dir_all(sandbox)?;
    result
}
