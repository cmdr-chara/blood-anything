import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
use std::path::{Path, PathBuf};

pub fn generic<T>(x: &str, _: T) -> bool { Path::new(x).exists() }
pub fn wrapper(x: &str) -> bool { generic(x, 7u8) }
pub fn main(x: &str) -> bool { Path::new(&x.to_string()).is_dir() }
pub fn check(x: &PathBuf, calls: &mut u32) -> bool {
    ({ *calls += 1; Path::exists })({ *calls *= 2; x }) && x.is_file()
}
pub struct Wrapped(PathBuf);
impl std::ops::Deref for Wrapped {
    type Target = Path;
    fn deref(&self) -> &Path { panic!() }
}
impl AsRef<std::ffi::OsStr> for Wrapped {
    fn as_ref(&self) -> &std::ffi::OsStr { panic!() }
}
pub fn custom(x: &Wrapped) -> bool { x.exists() }
pub fn custom_os(x: &Wrapped) -> bool { Path::new(x).is_dir() }
"""

ORACLE = r"""
fn main() {
    let mut cases = vec!["".into(), "missing".into(), "a\0b".into(), "dir".into(),
                         "猫".into(), "dir/../猫".into(), "猫/".into()];
    #[cfg(unix)] {
        use std::os::unix::ffi::OsStringExt;
        cases.push(PathBuf::from(std::ffi::OsString::from_vec(vec![255, 47, 128])));
        cases.push("link".into());
        cases.push("broken".into());
    }
    for (i, path) in cases.into_iter().enumerate() {
        let mut count = 0;
        let file = check(&path, &mut count);
        let exists = path.exists();
        let dir = path.is_dir();
        let bytes = path.as_os_str().as_encoded_bytes();
        println!("layer Data{i}: BaPathMetadata {{");
        for (op, value) in [("exists", exists), ("is_file", file), ("is_dir", dir)] {
            println!("    fn {op}(path: [u8]) -> bool {{");
            if op == "is_file" && !exists {
                println!("        assert false");
            }
            println!("        assert path.len() == {}", bytes.len());
            for (n, b) in bytes.iter().enumerate() {
                println!("        assert path[{n}] == {b}");
            }
            println!("        {value}\n    }}");
        }
        println!("}}\ntest \"metadata {i}\" {{\n    provide {{ Data{i} }} {{");
        println!("        let p = Ext_std__path__PathBuf {{ encoded: {bytes:?} }}");
        println!("        let calls: u32 = 0");
        println!("        assert check(p, mut calls) == {file}");
        println!("        assert calls == {count}");
        if let Some(text) = path.to_str() {
            let arg = text.escape_unicode();
            println!("        assert generic<u8>(\"{arg}\", 7u8) == {}", generic(text, 7u8));
            println!("        assert generic__u8(\"{arg}\", 7u8) == {}", generic(text, 7u8));
            println!("        assert wrapper(\"{arg}\") == {}", wrapper(text));
            println!("        assert rust_main(\"{arg}\") == {}", input::main(text));
        }
        println!("    }}\n}}");
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PathMetadata(unittest.TestCase):
    def test_injected_metadata(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"] + report["instances"]}
            for name in ("custom", "custom_os"):
                self.assertTrue(items[name]["todo"])
            for name in ("generic", "generic__u8", "wrapper", "rust_main", "check"):
                self.assertIsNone(items[name]["todo"])
                self.assertEqual(items[name]["needs"], ["BaPathMetadata"])

            (root / "dir").mkdir()
            (root / "猫").touch()
            if os.name == "posix":
                (root / "link").symlink_to("猫")
                (root / "broken").symlink_to("missing")
            oracle = root / "oracle.rs"
            oracle.write_text("mod input;\nuse input::{check, generic, wrapper};\n"
                              "use std::path::PathBuf;\n" + ORACLE)
            exe = root / "run"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", "-Awarnings",
                            oracle, "-o", exe], check=True)
            cases = subprocess.check_output([exe], cwd=root, text=True)
            (port / "metadata_test.blood").write_text("namespace baport\n" + cases)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, env=env, check=True)
            out = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                           root / "test"], cwd=port, env=env, text=True)
            n = cases.count('test "metadata ')
            self.assertIn(f"executed={n} passed={n} failed=0 skipped=0 refused=0", out)
