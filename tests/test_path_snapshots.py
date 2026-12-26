import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
use std::path::{Path, PathBuf};

pub struct Cache { dir: PathBuf }
impl Cache {
    pub fn set(&mut self, dir: impl Into<PathBuf>) { self.dir = dir.into(); }
    pub fn path(&self) -> &Path { &self.dir }
}

pub fn replace(c: &mut Cache, dir: PathBuf) -> PathBuf {
    std::mem::replace(&mut c.dir, dir)
}
pub fn view(dir: &PathBuf) -> &Path { dir }
pub fn mutable(dir: &mut PathBuf) -> &mut Path { dir }
pub fn join(dir: &Path) -> PathBuf { dir.join("x") }
pub struct Wrapped(PathBuf);
impl std::ops::Deref for Wrapped {
    type Target = Path;
    fn deref(&self) -> &Path { self.0.as_path() }
}
pub fn custom(p: &Wrapped) -> &Path { p }
"""

ORACLE = r"""
fn main() {
    let mut inputs = vec!["".into(), "/".into(), "a//../b/".into(), "λ/猫".into(), "a\0b".into()];
    #[cfg(unix)] {
        use std::os::unix::ffi::OsStringExt;
        inputs.push(PathBuf::from(std::ffi::OsString::from_vec(vec![255, 47, 128])));
    }
    for (i, p) in inputs.into_iter().enumerate() {
        let mut c = Cache { dir: "old".into() };
        println!("test \"snapshot {i}\" {{");
        println!("    let c = Cache {{ dir: Ext_std__path__PathBuf {{ encoded: [111, 108, 100] }} }}");
        println!("    let p = Ext_std__path__PathBuf {{ encoded: {:?} }}", p.as_os_str().as_encoded_bytes());
        c.set(p);
        println!("    Cache_set<Ext_std__path__PathBuf>(mut c, move p)");
        println!("    let before = Cache_path(c)");
        let before = c.path().to_owned();
        let old = replace(&mut c, "new".into());
        println!("    let old = replace(mut c, Ext_std__path__PathBuf {{ encoded: [110, 101, 119] }})");
        println!("    let after = Cache_path(c)");
        for (var, path) in [("before", before.as_path()), ("view(old)", view(&old)), ("after", c.path())] {
            let bytes = path.as_os_str().as_encoded_bytes();
            println!("    assert {var}.encoded.len() == {}", bytes.len());
            for (j, byte) in bytes.iter().enumerate() {
                println!("    assert {var}.encoded[{j}] == {byte}");
            }
        }
        println!("}}");
    }
}
"""

IMPL = """namespace baport
impl BaTrait_std_convert_Into<Ext_std__path__PathBuf> for Ext_std__path__PathBuf {
    fn into_T(move arg0: Self) -> Ext_std__path__PathBuf { move arg0 }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PathSnapshots(unittest.TestCase):
    def test_generic_setter_and_shared_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "paths.rs"
            source.write_text(SOURCE)
            port = Path(tmp) / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("mutable", "join", "custom"):
                self.assertTrue(todos[name], name)
            self.assertEqual(todos["custom"], "custom Path coercion")
            source.write_text(SOURCE + ORACLE)
            exe = Path(tmp) / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                            source, "-o", exe], check=True)
            cases = subprocess.check_output([exe], text=True)
            (port / "paths_test.blood").write_text(IMPL + cases)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)
