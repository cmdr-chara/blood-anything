import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
use std::path::PathBuf;

pub struct Counter { pub value: u32 }

fn source(counter: &mut Counter, text: &str) -> String {
    counter.value += 1;
    text.to_string()
}

pub fn from_string(s: String) -> PathBuf { PathBuf::from(s) }
pub fn from_ref_string(s: &String) -> PathBuf { PathBuf::from(s) }
pub fn from_str(s: &str) -> PathBuf { PathBuf::from(s) }
pub fn into_owned(s: String) -> PathBuf { s.into() }
pub fn media_like(media: &String, sub: &str) -> PathBuf { PathBuf::from(media).join(sub) }
pub fn effect(counter: &mut Counter, text: &str) -> PathBuf { PathBuf::from(source(counter, text)) }

pub struct Custom;
impl AsRef<std::ffi::OsStr> for Custom {
    fn as_ref(&self) -> &std::ffi::OsStr { panic!() }
}
pub fn custom(c: &Custom) -> PathBuf { PathBuf::from(c) }
'''

ORACLE = SOURCE + r'''
fn bytes(p: &PathBuf) -> String {
    format!("{:?}", p.as_os_str().as_encoded_bytes())
}

fn main() {
    for (i, text) in ["", "/", "a//../b/", "λ/猫", "a\0b", "a\\b"].iter().enumerate() {
        println!("test \"path conversion {i}\" {{");
        for name in ["from_string", "from_ref_string", "from_str", "into_owned"] {
            let value = match name {
                "from_string" => from_string(text.to_string()),
                "from_ref_string" => from_ref_string(&text.to_string()),
                "from_str" => from_str(text),
                _ => into_owned(text.to_string()),
            };
            println!("    assert {name}(\"{}\").encoded == {}", text.escape_unicode(), bytes(&value));
        }
        let joined = media_like(&text.to_string(), "child/λ");
        println!("    assert media_like(\"{}\", \"child/λ\").encoded == {}", text.escape_unicode(), bytes(&joined));
        println!("}}");
    }
    let mut counter = Counter { value: 0 };
    let value = effect(&mut counter, "effect/λ");
    println!("test \"path conversion effect\" {{");
    println!("    let counter = Counter {{ value: 0u32 }}");
    println!("    assert effect(mut counter, \"effect/λ\").encoded == {}", bytes(&value));
    println!("    assert counter.value == {}", counter.value);
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
@unittest.skipUnless(os.name == "posix", "requires Unix path encoding")
class PathFromText(unittest.TestCase):
    def test_unix_pathbuf_from_text_matches_rust_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            source = tmp / "input.rs"
            source.write_text(SOURCE)
            port = tmp / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ["from_string", "from_ref_string", "from_str", "into_owned", "media_like", "effect"]:
                self.assertIsNone(todos[name], name)
            self.assertTrue(todos["custom"], "custom AsRef must not be captured")

            oracle_src = tmp / "oracle.rs"
            oracle_src.write_text(ORACLE)
            oracle_bin = tmp / "oracle"
            compile_result = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_src, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
            generated = subprocess.check_output([oracle_bin], text=True)
            (port / "path_from_text_test.blood").write_text("namespace baport\n" + generated)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", tmp / "native.db", "path_from_text_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=7 executed=7 passed=7", native.stdout + native.stderr)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", tmp / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
