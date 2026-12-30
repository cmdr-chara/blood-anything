import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
use std::{fs, io, path::Path};

pub fn bytes<T>(path: &Path, _: T) -> io::Result<Vec<u8>> { fs::read(path) }
pub fn wrapper(path: &Path) -> io::Result<Vec<u8>> { bytes(path, 1u8) }
pub fn selected(path: &str, calls: &mut u32) -> io::Result<String> {
    ({ *calls += 1; fs::read_to_string })({ *calls *= 2; path })
}
pub fn maybe(path: &Path) -> Option<Vec<u8>> { fs::read(path).ok() }
pub fn present(path: &Path) -> bool { fs::read(path).is_ok() }
pub fn owned(path: String, skip: bool) -> io::Result<String> {
    fs::read_to_string(if skip { return Ok(path); } else { path })
}
pub struct Custom;
impl AsRef<Path> for Custom { fn as_ref(&self) -> &Path { panic!() } }
pub fn custom() -> io::Result<Vec<u8>> { fs::read(Custom) }
"""

ORACLE = r"""
fn error(e: &io::Error) -> String {
    format!("BaIoError {{ kind: BaIoErrorKind.{:?}, message: \"{}\" }}", e.kind(), e.to_string().escape_unicode())
}

fn main() {
    fs::write("empty", []).unwrap();
    fs::write("text", "猫\n\0xyz").unwrap();
    fs::write("raw", [0, 128, 255]).unwrap();
    let mut cases: Vec<std::path::PathBuf> = ["missing", "text", "raw", "empty", "a\0b"].map(Into::into).into();
    #[cfg(unix)] {
        use std::os::unix::ffi::OsStringExt;
        let name = std::ffi::OsString::from_vec(vec![0xff]);
        // APFS rejects invalid UTF-8 filenames (EILSEQ); the read is still
        // tested against the real Rust result, including that error.
        match fs::write(&name, [1, 0]) {
            Ok(()) => (),
            Err(e) if cfg!(target_os = "macos") && e.raw_os_error() == Some(92) => (),
            Err(e) => panic!("cannot prepare byte-path fixture: {e}"),
        }
        cases.push(name.into());
        use std::os::unix::fs::PermissionsExt;
        fs::write("denied", []).unwrap();
        fs::set_permissions("denied", fs::Permissions::from_mode(0)).unwrap();
        if fs::read("denied").is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied) {
            cases.push("denied".into());
        }
    }
    for (i, path) in cases.iter().enumerate() {
        let expected = wrapper(path);
        let encoded = path.as_os_str().as_encoded_bytes();
        let mut calls = 0;
        let text = path.to_str().map(|s| selected(s, &mut calls));
        println!("layer Sample{i}: BaFileRead {{");
        for (name, ty) in [("read","Vec<u8>"), ("read_to_string","str")] {
            println!("    fn {name}(path: [u8]) -> std.Result<{ty}, BaIoError> {{");
            println!("        assert path.len() == {}", encoded.len());
            for (j,b) in encoded.iter().enumerate() {
                println!("        assert path[{j}] == {b}");
            }
            if name == "read" {
                match &expected {
                    Ok(v) => println!("        .Ok({v:?})"),
                    Err(e) => println!("        .Err({})", error(e)),
                }
            } else {
                match &text {
                    None => println!("        assert false"),
                    Some(Ok(s)) => println!("        .Ok(\"{}\")", s.escape_unicode()),
                    Some(Err(e)) => println!("        .Err({})", error(e)),
                }
            }
            println!("    }}");
        }
        println!("}}\ntest \"read {i}\" {{\n    provide {{ Sample{i} }} {{");
        println!("        let p = Ext_std__path__Path {{ encoded: {encoded:?} }}");
        println!("        assert present(p) == {}", present(path));
        println!("        assert maybe(p).is_none() == {}", maybe(path).is_none());
        for (j, call) in ["bytes<u8>(p, 1u8)", "bytes__u8(p, 1u8)", "wrapper(p)"].iter().enumerate() {
            match &expected {
                Ok(v) => {
                    println!("        let v{j} = {call}?");
                    println!("        assert v{j}.len() == {}", v.len());
                    for (k, b) in v.iter().enumerate() {
                        println!("        assert v{j}[{k}] == {b}");
                    }
                }
                Err(e) => {
                    println!("        let err{j} = match (try {call}) {{ .Ok(_) => {{ assert false }}, .Err(e) => e.value }}");
                    println!("        assert err{j}.kind == BaIoErrorKind.{:?}", e.kind());
                    println!("        assert err{j}.message == \"{}\"", e.to_string().escape_unicode());
                }
            }
        }
        if let Some(result) = text {
            println!("        let calls: u32 = 0");
            let arg = path.to_str().unwrap().escape_unicode();
            let call = format!("selected(\"{arg}\", mut calls)");
            println!("        assert owned(\"{arg}\", true)? == \"{arg}\"");
            match result {
                Ok(s) => {
                    println!("        assert {call}? == \"{}\"", s.escape_unicode());
                    println!("        assert owned(\"{arg}\", false)? == \"{}\"", s.escape_unicode());
                }
                Err(e) => {
                    println!("        let err = match (try {call}) {{ .Ok(_) => {{ assert false }}, .Err(e) => e.value }}");
                    println!("        assert err.kind == BaIoErrorKind.{:?}", e.kind());
                    println!("        assert err.message == \"{}\"", e.to_string().escape_unicode());
                }
            }
            println!("        assert calls == {calls}");
        }
        println!("    }}\n}}");
    }
}
"""


DIR_SOURCE = r"""
use std::{fs, io, path::Path};
pub fn one<T>(path: &Path, _: T) -> io::Result<()> { fs::create_dir(path) }
pub fn wrapper(path: &Path) -> io::Result<()> { one(path, 0u8) }
pub fn all(path: &str, n: &mut u32) -> io::Result<()> {
    ({ *n += 1; fs::create_dir_all })({ *n *= 2; path })
}
pub fn ignored(path: String) { let _ = fs::create_dir_all(path); }
pub struct Custom;
impl AsRef<Path> for Custom { fn as_ref(&self) -> &Path { panic!() } }
pub fn custom() -> io::Result<()> { fs::create_dir_all(Custom) }
"""

DIR_ORACLE = r"""
fn main() {
    fs::create_dir("exists").unwrap();
    fs::write("file", []).unwrap();
    for (i, name) in ["", "exists", "file", "file/x", "nested/猫", "new", "a\0b"].iter().enumerate() {
        let path = Path::new(name);
        let single = wrapper(path);
        if single.is_ok() { fs::remove_dir(path).unwrap(); }
        let mut calls = 2;
        let recursive = all(name, &mut calls);
        println!("service Count{i} {{ fn calls() -> u64; }}");
        println!("layer Directories{i}: BaDirectoryCreate, Count{i} {{");
        println!("    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)");
        println!("    fn calls() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}");
        for (method, result) in [("create_dir", &single), ("create_dir_all", &recursive)] {
            println!("    fn {method}(path: [u8]) -> std.Result<(), BaIoError> {{");
            println!("        let n = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)");
            println!("        assert {}", if method == "create_dir" { "n < 3" } else { "n >= 3" });
            println!("        assert path.len() == {}", name.len());
            for (j,b) in name.bytes().enumerate() {
                println!("        assert path[{j}] == {b}");
            }
            match result {
                Ok(()) => println!("        .Ok(())"),
                Err(e) => println!("        .Err(BaIoError {{ kind: BaIoErrorKind.{:?}, message: \"{}\" }})", e.kind(),e.to_string().escape_unicode()),
            }
            println!("    }}");
        }
        println!("}}\ntest \"directories {i}\" {{\n    provide {{ Directories{i} }} {{");
        println!("        let p = Ext_std__path__Path {{ encoded: {:?} }}", name.as_bytes());
        println!("        let n: u32 = 2");
        let arg = name.escape_unicode();
        let deep = format!("all(\"{arg}\", mut n)");
        for (j, call) in ["one<u8>(p, 0u8)", "one__u8(p, 0u8)", "wrapper(p)", &deep].iter().enumerate() {
            match if j == 3 { &recursive } else { &single } {
                Ok(()) => println!("        {call}?"),
                Err(e) => {
                    println!("        let err{j} = match (try {call}) {{ .Ok(_) => {{ assert false }}, .Err(e) => e.value }}");
                    println!("        assert err{j}.kind == BaIoErrorKind.{:?}", e.kind());
                    println!("        assert err{j}.message == \"{}\"", e.to_string().escape_unicode());
                }
            }
        }
        println!("        assert n == {calls}");
        println!("        ignored(\"{arg}\")");
        println!("        assert Count{i}.calls() == 5");
        println!("    }}\n}}");
    }
}
"""


WRITE_SOURCE = r"""
use std::{fs, io, path::Path};
pub fn save<T>(path: &Path, bytes: &[u8], _: T) -> io::Result<()> { fs::write(path, bytes) }
pub fn wrapper(path: &Path, bytes: &[u8]) -> io::Result<()> { save(path, bytes, 0u8) }
pub fn selected(path: &str, bytes: &Vec<u8>, n: &mut u32) -> io::Result<()> {
    ({ *n += 1; fs::write })({ *n *= 2; path }, { *n += 3; bytes })
}
pub fn text(path: String, text: String) -> bool { fs::write(path, text).is_ok() }
pub fn array(path: &str, bytes: [u8; 3]) -> bool { fs::write(path, bytes).is_ok() }
pub fn early(path: &str, n: &mut u32) -> bool {
    fs::write({ *n += 1; path }, { if *n > 0 { return false; } "text" }).is_ok()
}
pub struct Custom;
impl AsRef<[u8]> for Custom { fn as_ref(&self) -> &[u8] { panic!() } }
pub fn custom() -> io::Result<()> { fs::write("file", Custom) }
"""

WRITE_ORACLE = r"""
fn main() {
    fs::create_dir("dir").unwrap();
    let binary = vec![0u8, 128, 255];
    let string = "猫\0\n";
    for (i, name) in ["file", "dir", "missing/sub", "dir/猫", "a\0b"].into_iter().enumerate() {
        let path = Path::new(name);
        let mut n = 1;
        let result = selected(name, &binary, &mut n);
        if result.is_ok() { assert_eq!(fs::read(path).unwrap(), binary); }
        let ok = text(name.into(), string.into());
        if ok { assert_eq!(fs::read(path).unwrap(), string.as_bytes()); }
        let array_ok = array(name, [0,128,255]);
        let mut stopped = 0;
        let skipped = early(name, &mut stopped);
        println!("service Count{i} {{ fn calls() -> u64; }}");
        println!("layer Writes{i}: BaFileWrite, Count{i} {{");
        println!("    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)");
        println!("    fn calls() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}");
        println!("    fn write(path: [u8], contents: [u8]) -> std.Result<(), BaIoError> {{");
        println!("        let step = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)");
        println!("        assert path.len() == {}", name.len());
        for (j,b) in name.bytes().enumerate() {
            println!("        assert path[{j}] == {b}");
        }
        for (cond, data) in [("step == 4", string.as_bytes()), ("step != 4", &binary)] {
            println!("        if {cond} {{");
            println!("            assert contents.len() == {}", data.len());
            for (j,b) in data.iter().enumerate() {
                println!("            assert contents[{j}] == {b}");
            }
            println!("        }}");
        }
        match &result {
            Ok(()) => println!("        .Ok(())"),
            Err(e) => println!("        .Err(BaIoError {{ kind: BaIoErrorKind.{:?}, message: \"{}\" }})", e.kind(),e.to_string().escape_unicode()),
        }
        println!("    }}\n}}\ntest \"write {i}\" {{\n    provide {{ Writes{i} }} {{");
        println!("        let p = Ext_std__path__Path {{ encoded: {:?} }}", name.as_bytes());
        println!("        let n: u32 = 1\n        let bytes: Vec<u8> = {binary:?}");
        let arg = name.escape_unicode();
        let last = format!("selected(\"{arg}\", bytes, mut n)");
        for (j, call) in ["save<u8>(p, bytes, 0u8)", "save__u8(p, bytes, 0u8)", "wrapper(p, bytes)", &last].iter().enumerate() {
            match &result {
                Ok(()) => println!("        {call}?"),
                Err(e) => {
                    println!("        let err{j} = match (try {call}) {{ .Ok(_) => {{ assert false }}, .Err(e) => e.value }}");
                    println!("        assert err{j}.kind == BaIoErrorKind.{:?}", e.kind());
                    println!("        assert err{j}.message == \"{}\"", e.to_string().escape_unicode());
                }
            }
        }
        println!("        assert n == {n}");
        println!("        assert text(\"{arg}\", \"{}\") == {ok}",string.escape_unicode());
        println!("        assert array(\"{arg}\", {binary:?}) == {array_ok}");
        println!("        let m: u32 = 0");
        println!("        assert early(\"{arg}\", mut m) == {skipped}");
        println!("        assert m == {stopped}");
        println!("        assert Count{i}.calls() == 6");
        println!("    }}\n}}");
    }
}
"""


PATH_OPS = r"""
use std::{fs, io, path::Path};

pub fn duplicate<T>(a: &Path, b: &str, _: T) -> io::Result<u64> { fs::copy(a, b) }
pub fn wrapper(a: &Path, b: &str) -> io::Result<u64> { duplicate(a, b, 0u8) }
pub fn change(a: &Path, b: &str, n: &mut u32) -> io::Result<()> {
    ({ *n += 1; fs::rename })({ *n *= 2; a }, { *n += 3; b })
}
pub fn remove(a: &Path) -> io::Result<()> { fs::remove_file(a) }
pub fn directory(a: &Path) -> io::Result<()> { fs::remove_dir(a) }
pub fn early(a: &Path, b: &str, n: &mut u32) -> bool {
    fs::copy({ *n += 1; a }, { if *n > 0 { return false; } b }).is_ok()
}
pub struct Custom;
impl AsRef<Path> for Custom { fn as_ref(&self) -> &Path { panic!() } }
pub fn custom() -> io::Result<u64> { fs::copy("a", Custom) }
"""

PATH_OPS_ORACLE = r"""
fn method<T: std::fmt::Debug>(name: &str, a: &str, b: Option<&str>, ty: &str, result: &io::Result<T>) {
    let dest = if b.is_some() { ", destination: [u8]" } else { "" };
    println!("    fn {name}(source: [u8]{dest}) -> std.Result<{ty}, BaIoError> {{");
    println!("        let step = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)");
    let condition = match name {
        "copy" => "step < 3",
        "rename" => "step == 3",
        "remove_file" => "step == 4",
        _ => "step == 5",
    };
    println!("        assert {condition}");
    for (arg, value) in [("source", Some(a)), ("destination", b)] {
        if let Some(path) = value {
            println!("        assert {arg}.len() == {}", path.len());
            for (j, byte) in path.bytes().enumerate() {
                println!("        assert {arg}[{j}] == {byte}");
            }
        }
    }
    match result {
        Ok(v) => println!("        .Ok({v:?})"),
        Err(e) => println!("        .Err(BaIoError {{ kind: BaIoErrorKind.{:?}, message: \"{}\" }})",
                          e.kind(), e.to_string().escape_unicode()),
    }
    println!("    }}");
}

fn check(i: usize, call: &str, result: Result<Option<u64>, &io::Error>) {
    match result {
        Ok(None) => println!("        {call}?"),
        Ok(Some(v)) => println!("        assert ({call}?) == {v}"),
        Err(e) => {
            println!("        let err{i} = match (try {call}) {{ .Ok(_) => {{ assert false }}, .Err(e) => e.value }}");
            println!("        assert err{i}.kind == BaIoErrorKind.{:?}", e.kind());
            println!("        assert err{i}.message == \"{}\"", e.to_string().escape_unicode());
        }
    }
}

fn main() {
    for (i, (a,b)) in [
        ("猫", "copy"), ("empty", "missing/x"), ("missing", "file"),
        ("a\0b", "copy"), ("dir", "moved"), ("file", "dir"), ("file", "b\0c"),
    ].into_iter().enumerate() {
        fs::create_dir(i.to_string()).unwrap();
        std::env::set_current_dir(i.to_string()).unwrap();
        fs::create_dir("dir").unwrap();
        fs::write("file", [0,128,255]).unwrap();
        fs::write("猫", [0,128,255]).unwrap();
        fs::write("empty", []).unwrap();
        let path = Path::new(a);
        let copied = wrapper(path, b);
        if copied.is_ok() { assert_eq!(fs::read(path).unwrap(), fs::read(b).unwrap()); }
        let mut n = 1;
        let moved = change(path, b, &mut n);
        let removed = remove(Path::new(b));
        let dir = directory(Path::new(b));
        let skip = early(path, b, &mut n);
        println!("service Count{i} {{ fn calls() -> u64; }}");
        println!("layer Ops{i}: BaFileCopy, BaPathRename, BaPathRemove, Count{i} {{");
        println!("    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)");
        println!("    fn calls() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}");
        method("copy", a, Some(b), "u64", &copied);
        method("rename", a, Some(b), "()", &moved);
        method("remove_file", b, None, "()", &removed);
        method("remove_dir", b, None, "()", &dir);
        println!("}}\ntest \"path operations {i}\" {{\n    provide {{ Ops{i} }} {{");
        println!("        let a = Ext_std__path__Path {{ encoded: {:?} }}", a.as_bytes());
        println!("        let b = \"{}\"", b.escape_unicode());
        println!("        let p = Ext_std__path__Path {{ encoded: {:?} }}", b.as_bytes());
        println!("        let n: u32 = 1");
        let expected = copied.as_ref().copied().map(Some);
        check(0, "duplicate<u8>(a, b, 0u8)", expected);
        check(1, "duplicate__u8(a, b, 0u8)", expected);
        check(2, "wrapper(a, b)", expected);
        check(3, "change(a, b, mut n)", moved.as_ref().map(|_| None));
        check(4, "remove(p)", removed.as_ref().map(|_| None));
        check(5, "directory(p)", dir.as_ref().map(|_| None));
        println!("        assert early(a, b, mut n) == {skip}");
        println!("        assert n == {n}");
        println!("        assert Count{i}.calls() == 6\n    }}\n}}");
        std::env::set_current_dir("..").unwrap();
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FilesystemCalls(unittest.TestCase):
    def test_bytes_text_and_errors(self):
        names = ("bytes", "bytes__u8", "wrapper", "present", "maybe", "selected", "owned")
        self.check_service(SOURCE, ORACLE, "BaFileRead", names)

    def test_individual_and_recursive_creation(self):
        names = ("one", "one__u8", "wrapper", "all", "ignored")
        self.check_service(DIR_SOURCE, DIR_ORACLE, "BaDirectoryCreate", names)

    def test_writes(self):
        names = ("save", "save__u8", "wrapper", "selected", "text", "array", "early")
        self.check_service(WRITE_SOURCE, WRITE_ORACLE, "BaFileWrite", names)

    def test_path_operations(self):
        expected = {
            "BaFileCopy": ("duplicate", "duplicate__u8", "wrapper", "early"),
            "BaPathRename": ("change",),
            "BaPathRemove": ("remove", "directory"),
        }
        self.check_services(PATH_OPS, PATH_OPS_ORACLE, expected)

    def check_service(self, functions, oracle, service, names):
        self.check_services(functions, oracle, {service: names})

    def check_services(self, functions, oracle, expected):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "files.rs"
            source.write_text(functions)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"] + report["instances"]}
            self.assertTrue(items["custom"]["todo"])
            for service, names in expected.items():
                for name in names:
                    self.assertIsNone(items[name]["todo"], name)
                    self.assertEqual(items[name]["needs"], [service])
            source.write_text(functions + oracle)
            exe = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                            source, "-o", exe], check=True)
            cases = subprocess.check_output([exe], cwd=root, text=True)
            self.assertIn("BaIoErrorKind.NotFound", cases)
            if "BaFileRead" in expected:
                self.assertIn("BaIoErrorKind.InvalidData", cases)
            if (root / "denied").exists() and not os.access(root / "denied", os.R_OK):
                self.assertIn("BaIoErrorKind.PermissionDenied", cases)
            (port / "files_test.blood").write_text("namespace baport\n" + cases)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, env=env, check=True)
            out = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                           root / "test"], cwd=port, env=env, text=True)
            n = cases.count('test "')
            self.assertGreaterEqual(n, 5)
            self.assertIn(f"executed={n} passed={n} failed=0 skipped=0 refused=0", out)
