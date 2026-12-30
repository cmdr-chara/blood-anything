//! Capture operations on real files in Rust and replay each result in Blood.
use super::{pz_bytes::check_items, pz_reads::input, pz_writes::outcome, view_record};
use pz_sqlite::Result;
use pz_world::save::chunk_file::chunk_path;
use std::{
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
};

include!("file_operations.rs");

struct Call {
    method: &'static str,
    path: Vec<u8>,
    second: Option<Vec<u8>>,
    result: String,
}

fn bytes(path: &Path) -> Vec<u8> {
    path.as_os_str().as_encoded_bytes().to_vec()
}

mod trace {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        pub(super) static CALLS: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) };
    }

    fn record(method: &'static str, path: &Path, second: Option<Vec<u8>>, result: String) {
        CALLS.with_borrow_mut(|log| {
            log.push(Call {
                method,
                path: bytes(path),
                second,
                result,
            })
        });
    }

    fn single(method: &'static str, path: &Path, result: io::Result<()>) -> io::Result<()> {
        record(method, path, None, outcome(result.as_ref().err()));
        result
    }

    pub fn exists(path: &Path) -> bool {
        let result = path.exists();
        record("exists", path, None, result.to_string());
        result
    }

    pub fn create_dir(path: &Path) -> io::Result<()> {
        single("create_dir", path, fs::create_dir(path))
    }

    pub fn create_dir_all(path: &Path) -> io::Result<()> {
        single("create_dir_all", path, fs::create_dir_all(path))
    }

    pub fn remove_dir(path: &Path) -> io::Result<()> {
        single("remove_dir", path, fs::remove_dir(path))
    }

    pub fn remove_file(path: &Path) -> io::Result<()> {
        single("remove_file", path, fs::remove_file(path))
    }

    pub fn write(path: PathBuf, contents: &str) -> io::Result<()> {
        let result = fs::write(&path, contents);
        record(
            "write",
            &path,
            Some(contents.as_bytes().to_vec()),
            outcome(result.as_ref().err()),
        );
        result
    }

    pub fn rename(src: &Path, dest: &Path) -> io::Result<()> {
        let result = fs::rename(src, dest);
        record(
            "rename",
            src,
            Some(bytes(dest)),
            outcome(result.as_ref().err()),
        );
        result
    }

    pub fn copy(src: &Path, dest: PathBuf) -> io::Result<u64> {
        let result = fs::copy(src, &dest);
        let reply = match &result {
            Ok(n) => format!(".Ok({n}u64)"),
            Err(e) => outcome(Some(e)),
        };
        record("copy", src, Some(bytes(&dest)), reply);
        result
    }
}

fn fixture(tests: &mut String, name: &str, services: &[&str], body: &str) {
    let calls = trace::CALLS.take();
    writeln!(
        tests,
        r#"
service Count{name} {{ fn calls() -> u64; }}
layer Replay{name}: {}, Count{name} {{
    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn calls() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}"#,
        services.join(", ")
    )
    .unwrap();
    for service in services {
        let methods: &[&str] = match *service {
            "BaPathMetadata" => &["exists", "is_dir", "is_file"],
            "BaDirectoryCreate" => &["create_dir", "create_dir_all"],
            "BaPathRemove" => &["remove_dir", "remove_file"],
            "BaPathRename" => &["rename"],
            "BaFileCopy" => &["copy"],
            "BaFileWrite" => &["write"],
            _ => unreachable!(),
        };
        for &method in methods {
            let second = matches!(method, "write" | "rename" | "copy");
            let extra = if second { ", data: [u8]" } else { "" };
            let ty = match method {
                "exists" | "is_dir" | "is_file" => "bool",
                "copy" => "std.Result<u64, BaIoError>",
                _ => "std.Result<(), BaIoError>",
            };
            writeln!(tests, "    fn {method}(path: [u8]{extra}) -> {ty} {{").unwrap();
            if calls.iter().any(|c| c.method == method) {
                tests.push_str(
                    "        let step = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)\n",
                );
            }
            for (index, call) in calls.iter().enumerate().filter(|(_, c)| c.method == method) {
                writeln!(tests, "        if step == {index} {{").unwrap();
                check_items(tests, "path", &call.path);
                if let Some(data) = &call.second {
                    check_items(tests, "data", data);
                }
                writeln!(tests, "            return {}\n        }}", call.result).unwrap();
            }
            tests.push_str("        assert false\n    }\n");
        }
    }
    writeln!(tests, "}}\ntest \"{name}\" {{\n    provide {{ Replay{name} }} {{\n{body}\n        assert Count{name}.calls() == {}\n    }}\n}}", calls.len()).unwrap();
}

fn folders(output: &Path) -> io::Result<()> {
    let types = fs::read_to_string(output.join("pz_core/mod.blood"))?;
    let mut tests = String::from("namespace ba_pz_core\n");
    for case in 0..4 {
        let cache = PathBuf::from(format!("cache{case}"));
        let mut state = SaveFolders {
            cache_dir: (case != 0).then(|| cache.clone()),
        };
        if case > 0 {
            fs::create_dir(&cache)?;
        }
        if case >= 2 {
            for name in ["Beginner", "Survival", "Tutorial"] {
                fs::create_dir(cache.join(name))?;
                fs::write(cache.join(name).join("file"), name)?;
            }
        }
        if case == 3 {
            fs::create_dir_all(cache.join("Saves/Survival"))?;
            fs::write(cache.join("Saves/Survival/keep"), "existing")?;
        }
        state.handle_new_save_folder_format();
        if case >= 2 {
            assert!(cache.join("Saves/Beginner/file").is_file());
            assert_eq!(cache.join("Saves/Tutorial/file").is_file(), case == 2);
        }
        let value = match state.cache_dir {
            None => ".None".into(),
            Some(p) => format!(
                ".Some(Ext_std__path__PathBuf {{ encoded: {:?} }})",
                bytes(&p)
            ),
        };
        let core = view_record(&types, "CoreView", &[("cache_dir", value)]);
        fixture(
            &mut tests,
            &format!("Folders{case}"),
            &[
                "BaDirectoryCreate",
                "BaPathMetadata",
                "BaPathRemove",
                "BaPathRename",
            ],
            &format!(
                "        let core = {core}\n        core__Core_handle_new_save_folder_format(mut core)"
            ),
        );
    }
    fs::write(output.join("folder_moves_test.blood"), tests)
}

fn backups(output: &Path) -> io::Result<()> {
    let mut tests = String::from("namespace ba_pz_world\n");
    for case in 0..5 {
        let save = PathBuf::from(format!("backup{case}"));
        let wx = -11;
        let wy = 32;
        let src = chunk_path(&save, wx, wy);
        let dest = save.join("blam/-11");
        let data = [0, 255, 128];
        if case > 0 {
            fs::create_dir_all(src.parent().unwrap())?;
            fs::write(&src, data)?;
        }
        match case {
            2 => fs::write(save.join("blam"), "blocked")?,
            3 => fs::create_dir_all(dest.join("32_error.txt"))?,
            4 => fs::create_dir_all(dest.join("32.bin"))?,
            _ => {}
        }
        let error = "bad λ\n";
        backup_blam(&save, wx, wy, error);
        if matches!(case, 1 | 3) {
            assert_eq!(fs::read(dest.join("32.bin"))?, data);
        }
        if matches!(case, 0 | 1 | 4) {
            assert_eq!(fs::read_to_string(dest.join("32_error.txt"))?, error);
        }
        fixture(
            &mut tests,
            &format!("Backup{case}"),
            &[
                "BaDirectoryCreate",
                "BaPathMetadata",
                "BaFileWrite",
                "BaFileCopy",
            ],
            &format!(
                "        backup_blam({}, {wx}, {wy}, {error:?})",
                input(&save)
            ),
        );
    }
    fs::write(output.join("backups_test.blood"), tests)
}

fn journals(output: &Path) -> io::Result<()> {
    let mut tests = String::from("namespace ba_pz_sqlite\n");
    fs::write("journal", [255])?;
    fs::create_dir("wrong_kind")?;
    for (case, name) in ["journal", "journal", "wrong_kind", "bad\0path"]
        .into_iter()
        .enumerate()
    {
        let path = Path::new(name);
        let call = format!("finish_journal({})", input(path));
        let body = match finish_journal(path) {
            Ok(()) => format!("        {call}?"),
            Err(pz_sqlite::Error::Io(e)) => format!(
                "        let err = match (try {call}) {{ .Ok(_) => {{ assert false }}, .Err(e) => e.value }}\n        let .Io {{ field0: cause }} = err else {{ assert false }}\n        assert cause.kind == BaIoErrorKind.{:?}\n        assert cause.message == {:?}",
                e.kind(),
                e.to_string()
            ),
            Err(e) => panic!("unexpected journal error {e}"),
        };
        fixture(
            &mut tests,
            &format!("Journal{case}"),
            &["BaPathRemove"],
            &body,
        );
    }
    fs::write(output.join("journals_test.blood"), tests)
}

pub fn generate(output: &Path) -> io::Result<()> {
    folders(output)?;
    backups(output)?;
    journals(output)
}
