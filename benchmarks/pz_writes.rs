//! Record Rust file output, then check each byte at the Blood service boundary.
use super::pz_bytes::check_items;
use super::pz_reads::{check_error, input};
use pz_core::config::{ConfigFile, ConfigOption};
use pz_core::save_trackers::{AlarmSave, HelicopterSave, MetaTracker};
use pz_popman::native::stream::DataOutput;
use pz_worldgen::params::WorldGenParams;
use std::fmt::Write;
use std::fs;
use std::io;
use std::path::Path;

include!("save_writers.rs");

pub(super) fn outcome(error: Option<&io::Error>) -> String {
    match error {
        None => ".Ok(())".into(),
        Some(e) => format!(
            ".Err(BaIoError {{ kind: BaIoErrorKind.{:?}, message: {:?} }})",
            e.kind(),
            e.to_string()
        ),
    }
}

enum Before<'a> {
    SkipDirectory,
    Directory(&'a Path, Option<&'a io::Error>),
    Log(&'a str),
}

// None for payload means that the write must be skipped entirely.
fn fixture(
    tests: &mut String,
    case: usize,
    path: &Path,
    payload: Option<&[u8]>,
    error: Option<&io::Error>,
    before: Option<Before<'_>>,
    body: &str,
) {
    let step = "seen.fetch_add(1u64, std.sync.Ordering.AcqRel)";
    let mut methods = String::new();
    let mut providers = String::new();
    let mut extra = "";
    let mut offset = 0;
    match before {
        Some(Before::SkipDirectory) => {
            extra = ", BaDirectoryCreate";
            methods.push_str("    fn create_dir(path: [u8]) -> std.Result<(), BaIoError> { assert false }\n    fn create_dir_all(path: [u8]) -> std.Result<(), BaIoError> { assert false }\n");
        }
        Some(Before::Directory(dir, failure)) => {
            offset = 1;
            extra = ", BaDirectoryCreate";
            writeln!(
                methods,
                "    fn create_dir(path: [u8]) -> std.Result<(), BaIoError> {{ assert false }}
    fn create_dir_all(path: [u8]) -> std.Result<(), BaIoError> {{
        assert {step} == 0"
            )
            .unwrap();
            check_items(&mut methods, "path", dir.as_os_str().as_encoded_bytes());
            writeln!(methods, "        {}\n    }}", outcome(failure)).unwrap();
        }
        Some(Before::Log(message)) => {
            writeln!(
                tests,
                r#"service Logs{case} {{ fn count() -> u64; }}
layer Log{case}: BaStderr, Logs{case} {{
    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn count() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}
    fn write(text: str) {{
        assert {step} == 0
        assert text == {message:?}
    }}
}}"#
            )
            .unwrap();
            providers = format!(", Log{case}");
        }
        None => {}
    }
    writeln!(
        methods,
        "    fn write(path: [u8], contents: [u8]) -> std.Result<(), BaIoError> {{"
    )
    .unwrap();
    if let Some(bytes) = payload {
        writeln!(methods, "        assert {step} == {offset}").unwrap();
        check_items(&mut methods, "path", path.as_os_str().as_encoded_bytes());
        check_items(&mut methods, "contents", bytes);
        writeln!(methods, "        {}", outcome(error)).unwrap();
    } else {
        methods.push_str("        assert false\n");
    }
    let count = offset + usize::from(payload.is_some());
    writeln!(
        tests,
        r#"
service Writes{case} {{ fn total() -> u64; }}
layer Writer{case}: BaFileWrite, Writes{case}{extra} {{
    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn total() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}
{methods}    }}
}}
test "save file {case}" {{
    provide {{ Writer{case}{providers} }} {{
{body}
        assert Writes{case}.total() == {count}
    }}
}}"#
    )
    .unwrap();
}

fn save(
    tests: &mut String,
    case: usize,
    path: &Path,
    bytes: Option<&[u8]>,
    result: io::Result<()>,
    call: &str,
) -> io::Result<()> {
    let mut body = String::new();
    match result {
        Ok(()) => {
            if let Some(data) = bytes {
                assert_eq!(fs::read(path)?, data);
            } else {
                assert!(!path.exists());
            }
            writeln!(body, "        {call}?").unwrap();
            fixture(tests, case, path, bytes, None, None, &body);
        }
        Err(e) => {
            assert_eq!(e.kind(), io::ErrorKind::NotFound);
            check_error(&mut body, call, &e);
            fixture(tests, case, path, bytes, Some(&e), None, &body);
        }
    }
    Ok(())
}

pub fn generate(output: &Path) -> io::Result<()> {
    fs::create_dir("saved")?;
    let mut core = String::from("namespace ba_pz_core\n");
    let mut world = String::from("namespace ba_pz_worldgen\n");
    let mut pop = String::from("namespace ba_pz_popman\n");
    let mut lua = String::from("namespace ba_pz_lua_api\n");
    let meta = MetaTracker {
        helicopter: HelicopterSave {
            active: true,
            state: 3,
            x: -1.25,
            y: 2.5,
        },
        alarms: vec![AlarmSave {
            x: -9,
            y: 20,
            end_game_time: 4.25,
        }],
    };
    let params = WorldGenParams::new("seed猫");
    for (case, dir) in ["saved", "missing", "disabled"].into_iter().enumerate() {
        let root = Path::new(dir);
        let skip = dir == "disabled";
        let dest = input(root);
        save(
            &mut core,
            case,
            &root.join("metadata.bin"),
            (!skip).then_some(&meta.save_bytes()),
            meta.save_file(root, skip),
            &format!(
                "save_trackers__MetaTracker_save_file(MetaTracker {{ helicopter: HelicopterSave {{ active: true, state: 3, x: -1.25, y: 2.5 }}, alarms: [AlarmSave {{ x: -9, y: 20, end_game_time: 4.25 }}] }}, {dest}, {skip})"
            ),
        )?;
        save(
            &mut world,
            case,
            &root.join("map_worldgen.bin"),
            (!skip).then_some(&params.save_bytes()),
            params.save_file(root, skip),
            &format!(
                "params__WorldGenParams_save_file(params__WorldGenParams_new(\"seed猫\"), {dest}, {skip})"
            ),
        )?;
    }
    // Reuse the successful output paths to verify truncation to zero bytes.
    for (case, (dir, bytes)) in [
        ("saved", vec![0, 1, 128, 255]),
        ("missing", vec![0, 1, 128, 255]),
        ("saved", vec![]),
    ]
    .into_iter()
    .enumerate()
    {
        let stream = DataOutput { buf: bytes };
        let parent = Path::new(dir);
        let path = parent.join("stream");
        save(
            &mut pop,
            case,
            &path,
            Some(&stream.buf),
            stream.save(&path),
            &format!(
                "native__stream__DataOutput_save(DataOutput {{ buf: {:?} }}, {})",
                stream.buf,
                input(&path)
            ),
        )?;
        let path = parent.join("猫.bin");
        save(
            &mut lua,
            case,
            &path,
            Some(&stream.buf),
            write(parent, "猫.bin", &stream.buf),
            &format!("write({}, \"猫.bin\", {:?})", input(parent), stream.buf),
        )?;
    }
    config(&mut core)?;
    server(&mut lua)?;
    monitors(&mut lua)?;
    for (name, tests) in [
        ("core", core),
        ("world", world),
        ("stream", pop),
        ("lua", lua),
    ] {
        fs::write(output.join(format!("writes_{name}_test.blood")), tests)?;
    }
    Ok(())
}

fn config(tests: &mut String) -> io::Result<()> {
    for (case, version) in [0, 42, -1].into_iter().enumerate() {
        let mut cfg = ConfigFile::new();
        let tips = version < 0;
        cfg.set_write_tooltips(tips);
        let a = ConfigOption::string_max("Name", "猫", -1);
        let b = ConfigOption::string_max("Empty", "", -1);
        let options = if version == 0 { vec![] } else { vec![&a, &b] };
        let opts = if version == 0 {
            "[]"
        } else {
            r#"[config__ConfigOption_string_max("Name", "猫", -1), config__ConfigOption_string_max("Empty", "", -1)]"#
        };
        let path = Path::new("saved/output.ini");
        fs::write(path, [255; 64])?;
        assert!(cfg.write(path, version, &options));
        let bytes = fs::read(path)?;
        for (index, p) in [path, Path::new("missing/output.ini")]
            .into_iter()
            .enumerate()
        {
            let ok = cfg.write(p, version, &options);
            let err = fs::write(p, &bytes).err();
            assert_eq!(ok, err.is_none());
            let body = format!(
                "        let cfg = config__ConfigFile_new()\n        config__ConfigFile_set_write_tooltips(mut cfg, {tips})\n        assert config__ConfigFile_write(cfg, {}, {version}, {opts}) == {ok}",
                input(p)
            );
            fixture(
                tests,
                3 + 2 * case + index,
                p,
                Some(&bytes),
                err.as_ref(),
                None,
                &body,
            );
        }
    }
    Ok(())
}

fn server(tests: &mut String) -> io::Result<()> {
    for (case, name) in ["saved/猫.ini", "missing/server.ini"]
        .into_iter()
        .enumerate()
    {
        let text = "mode=猫\n";
        let ok = write_file(name, text.into());
        if ok {
            assert_eq!(fs::read(name)?, text.as_bytes());
        }
        let error = fs::write(name, text).err();
        assert_eq!(ok, error.is_none());
        let id = case + 3;
        let body = format!(
            "        assert write_file({name:?}, {text:?}) == {ok}\n        assert Logs{id}.count() == 1"
        );
        fixture(
            tests,
            id,
            Path::new(name),
            Some(text.as_bytes()),
            error.as_ref(),
            Some(Before::Log(&format!("LOG  : writing {name}\n"))),
            &body,
        );
    }
    Ok(())
}

fn monitors(tests: &mut String) -> io::Result<()> {
    let mut bytes = Vec::new();
    for (case, name) in ["monitor", "empty", "blocked", "unwritable"]
        .into_iter()
        .enumerate()
    {
        let monitor = Monitor {
            monitor_id: 12,
            recipe_name: "A/猫_X".into(),
            recipe_lines: vec!["Water".into(), "Salt".into()],
            lines: if name == "empty" {
                vec![]
            } else {
                vec!["step 猫".into()]
            },
            save_dir: name.into(),
        };
        let root = &monitor.save_dir;
        let path = root.join("recipe_log_12_A___X.txt");
        if name == "blocked" {
            fs::write(root, [])?;
        }
        if name == "unwritable" {
            fs::create_dir_all(&path)?;
        }
        monitor.save_to_file();
        let body = format!(
            r#"        bind_monitors__RecipeMonitorState_save_to_file(RecipeMonitorStateView {{ enabled: true, suspended: false, monitor_id: 12, tab: 0, recipe_name: "A/猫_X", recipe_lines: ["Water", "Salt"], lines: {:?}, colors: [], save_dir: Ext_std__path__PathBuf {{ encoded: {:?} }} }})"#,
            monitor.lines,
            name.as_bytes()
        );
        if name == "empty" {
            assert!(!root.exists());
            fixture(
                tests,
                case + 5,
                &path,
                None,
                None,
                Some(Before::SkipDirectory),
                &body,
            );
            continue;
        }
        if name == "monitor" {
            bytes = fs::read(&path)?;
        }
        let dir_error = fs::create_dir_all(root).err();
        let payload = dir_error.is_none().then_some(bytes.as_slice());
        let error = payload.and_then(|data| fs::write(&path, data).err());
        assert_eq!(error.is_some(), name == "unwritable");
        fixture(
            tests,
            case + 5,
            &path,
            payload,
            error.as_ref(),
            Some(Before::Directory(root, dir_error.as_ref())),
            &body,
        );
    }
    Ok(())
}
