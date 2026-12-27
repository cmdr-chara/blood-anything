//! Replay real file reads through BaFileRead and compare the caller's state.
use super::pz_bytes::check_items;
use super::{config_service, view_record};
use pz_core::config::ConfigFile;
use pz_fs::mods::read_active_mods;
use pz_popman::native::stream::DataInput;
use pz_radio::data::RadioTranslationData;
use pz_render::tile_depth::TileDepthTextureAssignments;
use std::fmt::Write;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

include!("save_version.rs");
include!("read_db_extracted.rs");

pub(super) fn input(path: &Path) -> String {
    format!(
        "Ext_std__path__Path {{ encoded: {:?} }}",
        path.as_os_str().as_encoded_bytes()
    )
}

pub(super) fn check_error(body: &mut String, call: &str, err: &io::Error) {
    writeln!(
        body,
        "    let err = match (try {call}) {{ .Ok(_) => {{ assert false }}, .Err(e) => e.value }}"
    )
    .unwrap();
    writeln!(
        body,
        "    assert err.kind == BaIoErrorKind.{:?}",
        err.kind()
    )
    .unwrap();
    writeln!(body, "    assert err.message == {:?}", err.to_string()).unwrap();
}

fn fixture(tests: &mut String, case: usize, path: &Path, body: &str, extra: &str, reads: usize) {
    let result = match fs::read(path) {
        Ok(bytes) => format!(".Ok({bytes:?})"),
        Err(e) => format!(
            ".Err(BaIoError {{ kind: BaIoErrorKind.{:?}, message: {:?} }})",
            e.kind(),
            e.to_string()
        ),
    };
    let mut checks = String::new();
    check_items(&mut checks, "path", path.as_os_str().as_encoded_bytes());
    writeln!(
        tests,
        r#"
service Reads{case} {{ fn total() -> u64; }}
layer Reader{case}: BaFileRead, Reads{case} {{
    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn total() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}
    fn read(path: [u8]) -> std.Result<Vec<u8>, BaIoError> {{
        assert seen.fetch_add(1u64, std.sync.Ordering.AcqRel) == 0
{checks}
        {result}
    }}
    fn read_to_string(path: [u8]) -> std.Result<str, BaIoError> {{ assert false }}
}}
test "file read {case}" {{
    provide {{ Reader{case}{extra} }} {{
{body}
        assert Reads{case}.total() == {reads}
    }}
}}"#
    )
    .unwrap();
}

fn binary(output: &Path) -> io::Result<()> {
    let mut tests = String::from("namespace ba_pz_popman\n");
    let mut versions = String::from("namespace ba_pz_engine\n");
    let dir = Path::new("save");
    fs::create_dir(dir)?;
    let path = dir.join("map_ver.bin");
    let save = Save {
        save_dir: dir.into(),
    };
    let world = world_view(output, dir)?;
    for (case, bytes) in [
        None,
        Some(&[][..]),
        Some(&[1, 2, 3]),
        Some(&[0, 1, 2, 3]),
        Some(&[128, 0, 0, 5, 255]),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(data) = bytes {
            fs::write(&path, data)?;
        }
        let call = format!("native__stream__DataInput_open({})", input(&path));
        let mut body = String::new();
        match DataInput::open(&path) {
            Ok(mut stream) => {
                let mut data = Vec::new();
                while let Ok(byte) = stream.read_byte() {
                    data.push(byte as u8);
                }
                writeln!(body, "    let stream = {call}?\n    assert stream.pos == 0").unwrap();
                check_items(&mut body, "stream.data", &data);
            }
            Err(e) => check_error(&mut body, &call, &e),
        }
        fixture(&mut tests, case, &path, &body, "", 1);
        let expected = save.read_world_version();
        let body = format!(
            "    let world = {world}\n    assert iso_world__IsoWorld_read_world_version(world) == {expected}"
        );
        fixture(&mut versions, case, &path, &body, "", 1);
    }
    fs::write(output.join("reads_stream_test.blood"), tests)?;
    fs::write(output.join("reads_version_test.blood"), versions)
}

// Supply zero values for unrelated fields of the generated view. Nested
// records from other targets need their namespace at the construction site.
fn world_view(output: &Path, dir: &Path) -> io::Result<String> {
    let engine = fs::read_to_string(output.join("pz_engine/mod.blood"))?;
    let mut fields = vec![(
        "save_dir",
        format!(
            "Ext_std__path__PathBuf {{ encoded: {:?} }}",
            dir.as_os_str().as_encoded_bytes()
        ),
    )];
    for (module, members) in [
        (
            "world",
            &[
                ("save_settings", "SaveSettings"),
                ("fix2x", "Fix2xTable"),
                ("meta_world", "MetaWorldView"),
                ("spawned_zones", "SpawnedZombieZones"),
                ("uuids", "ClockUuids"),
                ("object_ids", "ObjectIDManager"),
                ("important_areas", "ImportantAreaManager"),
                ("fire", "IsoFireManager"),
            ][..],
        ),
        (
            "core",
            &[
                ("instance_tracker", "InstanceTracker"),
                ("statistics", "Statistics"),
            ],
        ),
        ("inventory", &[("item_configurator", "ItemConfigurator")]),
        ("characters", &[("action_groups", "ActionGroups")]),
    ] {
        let defs = fs::read_to_string(output.join(format!("pz_{module}/mod.blood")))?;
        for &(field, name) in members {
            let value = super::qualified_record(&defs, &format!("ba_pz_{module}."), name, &[]);
            fields.push((field, value));
        }
    }
    Ok(view_record(&engine, "IsoWorldView", &fields))
}

fn config(output: &Path) -> io::Result<()> {
    let mut tests = String::from("namespace ba_pz_core\n");
    let defs = fs::read_to_string(output.join("pz_core/mod.blood"))?;
    writeln!(tests, "layer Silent: {} {{\n    fn borrow() -> bool {{ false }}\n    fn invoke(message: str) {{ assert false }}\n    fn release() {{ }}\n}}", config_service(&defs)).unwrap();
    let path = Path::new("settings.ini");
    let seed = Path::new("seed.ini");
    fs::write(seed, "Version=42\nold=x")?;
    for (case, data) in [
        None,
        Some(&b"Version=7\r\n#note\r\nname=a=b\nbad\ncolor=blue"[..]),
        Some(b"Version=2\nok=yes\n=\nlate=no"),
        Some(b"bad=\xff"),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(data) = data {
            fs::write(path, data)?;
        }
        let mut state = ConfigFile::new();
        assert!(state.read(seed));
        let result = state.read(path);
        let mut body = format!(
            "    let cfg = config__ConfigFile_new()\n    cfg.version = 42\n    cfg.options.push(config__ConfigOption_string_max(\"old\", \"x\", 2))\n    assert config__ConfigFile_read(mut cfg, {}) == {result}\n    assert cfg.version == {}\n    assert cfg.options.len() == {}\n",
            input(path),
            state.get_version(),
            state.get_options().len()
        );
        for (i, item) in state.get_options().iter().enumerate() {
            writeln!(body,"    assert cfg.options[{i}].name == {:?}\n    assert config__ConfigOption_get_string(cfg.options[{i}]) == {:?}",item.name(),item.get_string()).unwrap();
        }
        fixture(&mut tests, case, path, &body, ", Silent", 1);
    }
    fs::write(output.join("reads_config_test.blood"), tests)
}

fn mods(output: &Path) -> io::Result<()> {
    let path = Path::new("mods.txt");
    let mut tests = String::from("namespace ba_pz_fs\n");
    for (case, data) in [
        None,
        Some(""),
        Some("VERSION = 1,\nmods { mod = A, mod = 猫, }\nmaps { map = Z, map = Y, }"),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(data) = data {
            fs::write(path, data)?;
        }
        let mut body = format!("    let result = read_active_mods({})\n", input(path));
        if let Some(active) = read_active_mods(path) {
            body.push_str(
                "    let active = match result { .Some(m) => m, .None => { assert false } }\n",
            );
            check_items(&mut body, "active.mods", &active.mods);
            check_items(&mut body, "active.map_order", &active.map_order);
        } else {
            body.push_str("    assert result.is_none()\n");
        }
        fixture(&mut tests, case, path, &body, "", 1);
    }
    fs::write(output.join("reads_mods_test.blood"), tests)
}

fn tiles(output: &Path) -> io::Result<()> {
    let mut tests = String::from("namespace ba_pz_render\n");
    let dir = Path::new("tiles");
    fs::create_dir(dir)?;
    let path = dir.join("tileDepthTextureAssignments.txt");
    for (case, data) in [
        None,
        Some(""),
        Some("tiles { VERSION = 3, }"),
        Some("tiles { VERSION = 1, a = b, c = d, }"),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(data) = data {
            fs::write(&path, data)?;
        }
        let mut state = TileDepthTextureAssignments::new();
        state.assign_tile_name("old", "value");
        let mut body = String::from(
            "    let tiles = tile_depth__assignments__TileDepthTextureAssignments_new()\n    tile_depth__assignments__TileDepthTextureAssignments_assign_tile_name(mut tiles, \"old\", \"value\")\n",
        );
        let call = format!(
            "tile_depth__assignments__TileDepthTextureAssignments_load(mut tiles, {})",
            input(dir)
        );
        match state.load(dir) {
            Ok(()) => writeln!(body, "    {call}?").unwrap(),
            Err(e) => check_error(&mut body, &call, &e),
        }
        writeln!(
            body,
            "    assert tiles.version == {}\n    assert tiles.assignments.len() == {}",
            state.version,
            state.len()
        )
        .unwrap();
        for key in ["old", "VERSION", "a", "c"] {
            let call = format!(
                "tile_depth__assignments__TileDepthTextureAssignments_assigned_tile_name(tiles, {key:?})"
            );
            check_text(&mut body, &call, state.assigned_tile_name(key));
        }
        fixture(&mut tests, case, &path, &body, "", 1);
    }
    fs::write(output.join("reads_tiles_test.blood"), tests)
}

fn check_text(body: &mut String, call: &str, value: Option<&str>) {
    let expected = match value {
        Some(s) => format!("Option<str>.Some({s:?})"),
        None => "Option<str>.None".into(),
    };
    writeln!(body, "    assert {call} == {expected}").unwrap();
}

fn radio(output: &Path) -> io::Result<()> {
    let mut tests = String::from("namespace ba_pz_radio\n");
    let path = Path::new("radio.txt");
    let full = "[Translations]\na=x=y\n[Collection]\nmember=b\nmember=c\ntext=猫\n[/Collection]\n[/Translations]";
    for (case, (data, lang)) in [
        (None, "en"),
        (Some(full), "it"),
        (Some(full), "en"),
        (Some("[Translations]\na=partial"), "en"),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(data) = data {
            fs::write(path, data)?;
        }
        let mut state = RadioTranslationData::default();
        state.file_path = "radio.txt".into();
        state.language_enum = Some("en".into());
        let ok = state.load_translations(lang);
        let mut checks = String::new();
        check_items(&mut checks, "path", path.as_os_str().as_encoded_bytes());
        writeln!(
            tests,
            r#"
layer File{case}: BaPathMetadata {{
    fn is_dir(path: [u8]) -> bool {{ assert false }}
    fn exists(path: [u8]) -> bool {{ assert false }}
    fn is_file(path: [u8]) -> bool {{
        assert {}
{checks}
        {}
    }}
}}"#,
            lang == "en",
            path.is_file()
        )
        .unwrap();
        let mut body = format!(
            "    let state = RadioTranslationData {{ file_path: \"radio.txt\", guid: .None, language: .None, language_enum: .Some(\"en\"), version: 0, translators: [], translations: Map.new() }}\n    assert data__RadioTranslationData_load_translations(mut state, {lang:?}) == {ok}\n    assert state.translations.len() == {}",
            state.translation_count()
        );
        body.push('\n');
        for key in ["a", "b", "c"] {
            check_text(
                &mut body,
                &format!("data__RadioTranslationData_translation(state, {key:?})"),
                state.translation(key),
            );
        }
        fixture(
            &mut tests,
            case,
            path,
            &body,
            &format!(", File{case}"),
            usize::from(lang == "en" && path.is_file()),
        );
    }
    fs::write(output.join("reads_radio_test.blood"), tests)
}

fn string_fixture(tests: &mut String, case: usize, path: &Path, body: &str) {
    let result = match fs::read_to_string(path) {
        Ok(text) => format!(".Ok({text:?})"),
        Err(e) => format!(
            ".Err(BaIoError {{ kind: BaIoErrorKind.{:?}, message: {:?} }})",
            e.kind(),
            e.to_string()
        ),
    };
    let mut checks = String::new();
    check_items(&mut checks, "path", path.as_os_str().as_encoded_bytes());
    writeln!(
        tests,
        r#"
service StringReads{case} {{ fn total() -> u64; }}
layer StringReader{case}: BaFileRead, StringReads{case} {{
    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn total() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}
    fn read(path: [u8]) -> std.Result<Vec<u8>, BaIoError> {{ assert false }}
    fn read_to_string(path: [u8]) -> std.Result<str, BaIoError> {{
        assert seen.fetch_add(1u64, std.sync.Ordering.AcqRel) == 0
{checks}
        {result}
    }}
}}
test "gamecontroller db lines {case}" {{
    provide {{ StringReader{case} }} {{
{body}
        assert StringReads{case}.total() == 1
    }}
}}"#
    )
    .unwrap();
}

fn gamepads(output: &Path) -> io::Result<()> {
    let mut tests = String::from("namespace ba_pz_input\n");
    let path = Path::new("gamecontrollerdb.txt");
    for (case, data) in [
        None,
        Some(&b""[..]),
        Some(&b"#comment\nline1\n\n#last\n"[..]),
        Some(&b"#c\r\na\r\nb\r"[..]),
        Some("猫\n#x\n".as_bytes()),
        Some(&b"bad=\xff"[..]),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(data) = data {
            fs::write(path, data)?;
        } else {
            let _ = fs::remove_file(path);
        }
        let expected = read_db(path);
        let call = format!("read_db({})", input(path));
        let body = match expected {
            Some(text) => {
                format!("    assert match {call} {{ .Some(v) => v == {text:?}, .None => false }}\n")
            }
            None => format!("    assert {call}.is_none()\n"),
        };
        string_fixture(&mut tests, case, path, &body);
    }
    fs::write(output.join("reads_gamepads_test.blood"), tests)
}

pub fn generate(output: &Path) -> io::Result<()> {
    binary(output)?;
    config(output)?;
    mods(output)?;
    tiles(output)?;
    radio(output)?;
    gamepads(output)
}
