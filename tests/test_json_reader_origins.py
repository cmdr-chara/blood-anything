"""Compare the pinned JSON readers with their native Blood translation."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
JSON = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))
NIGHTLY = "nightly-2026-10-01"

SKIPS = [
    (b"", 0, True),
    (b"a" * 8, 0, True),
    (b"a" * 9, 0, True),
    (b"a" * 18 + b"\\", 1, True),
    (b"a" * 15 + b'"aaaa', 1, True),
    (b"a" * 8 + b"\x01" + b"a" * 10, 0, True),
    (b"a" * 8 + b'\x01"' + b"a" * 10, 0, False),
    (b'a\\"', 1, True),
    (b"a" * 12 + b'\x1f\\"', 3, True),
    (b"a" * 30 + b'"', 4, False),
]
STRINGS = [
    b'"', b'hello"', b'abc\\n"', b'abc\\u0123"', b"", b"abc",
    b'ab\\k"', b'a\\u0x00"', b"1234567890123456789\x01", b"\\u123",
]
HEX = [b"00af", b"F00D", b"xx00", b"ff"]


def reader_oracle(root):
    # The scanning method is private. Compile a probe in a temporary copy
    # of the Rust module, leaving the checkout used by the translator intact.
    shutil.copytree(JSON / "src", root / "src")
    for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
        if (JSON / name).is_file():
            shutil.copy2(JSON / name, root / name)
    with (root / "src/lib.rs").open("a") as lib:
        lib.write("\n#[doc(hidden)] pub use read::probe;\n")
    with (root / "src/read.rs").open("a") as read:
        read.write("""
/// Run the reader cases against the original methods.
pub fn probe() {
    use std::println;
    fn strings<'a>(mut r: impl Read<'a>) {
        let ok = r.ignore_str().is_ok();
        println!("{} {}", ok, r.byte_offset());
    }
    fn hex<'a>(mut r: impl Read<'a>) {
        let value = r.decode_hex_escape().map(u32::from).unwrap_or(65536);
        println!("{} {}", value, r.byte_offset());
    }
""")
        for data, start, control in SKIPS:
            read.write(f"""
    let mut r = SliceRead::new(&{list(data)});
    r.index = {start};
    r.skip_to_escape({str(control).lower()});
    println!("{{}}", r.index);
""")
        for reader in ("SliceRead", "StrRead"):
            for method, inputs in (("strings", STRINGS), ("hex", HEX)):
                for data in inputs:
                    value = f"&{list(data)}"
                    if reader == "StrRead":
                        value = f"core::str::from_utf8({value}).unwrap()"
                    read.write(f"    {method}({reader}::new({value}));\n")
        read.write("}\n")
    (root / "src/main.rs").write_text("fn main() { serde_json::probe(); }\n")
    return subprocess.check_output(
        ["cargo", f"+{NIGHTLY}", "run", "--quiet", "--bin", "serde_json"],
        cwd=root, text=True,
    ).splitlines()


@unittest.skipUnless((JSON / "Cargo.toml").is_file() and shutil.which("blood"),
                     "requires pinned serde_json and native Blood")
@unittest.skipUnless((SKILL / "rustc/src/lower/byte_search.rs").is_file(),
                     "requires the verified memchr lowering")
class JsonReaders(unittest.TestCase):
    def test_native_readers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc",
                 JSON / "Cargo.toml", port],
                check=True, stdout=subprocess.PIPE,
            )
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["read__SliceRead__a__skip_to_escape"])
            for reader in ("SliceRead", "StrRead"):
                for method in ("ignore_str", "decode_hex_escape"):
                    self.assertIsNone(todos[f"read__{reader}__a__{method}"])

            lines = reader_oracle(root)
            self.assertEqual(len(lines), 38)
            results = iter(lines)
            tests = ["namespace baport"]
            for i, (data, start, control) in enumerate(SKIPS):
                tests.append(f"""
test "scan {i}" {{
    let r = SliceRead {{ slice: {list(data)}, index: {start} }}
    read__SliceRead__a__skip_to_escape(mut r, {str(control).lower()})
    assert r.index == {next(results)}
}}
""")
            for reader in ("SliceRead", "StrRead"):
                for method, inputs in (("ignore_str", STRINGS), ("decode_hex_escape", HEX)):
                    for i, data in enumerate(inputs):
                        expected, position = next(results).split()
                        value = f"SliceRead {{ slice: {list(data)}, index: 0 }}"
                        field = "r.index"
                        if reader == "StrRead":
                            value = f"StrRead {{ delegate: {value} }}"
                            field = "r.delegate.index"
                        if method == "ignore_str":
                            ty, arms = "bool", ".Ok(_) => true, .Err(_) => false"
                        else:
                            ty, arms = "u32", ".Ok(v) => v.to_u32(), .Err(_) => 65536"
                        tests.append(f"""
test "{reader} {method} {i}" {{
    let r = {value}
    let value: {ty} = match (try read__{reader}__a__{method}(mut r)) {{ {arms} }}
    assert value == {expected}
    assert {field} == {position}
}}
""")
            (port / "reader_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors"], cwd=port, env=env,
                text=True, capture_output=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
            native = subprocess.run(
                ["blood", "test", "--engine", "native"], cwd=port, env=env,
                text=True, capture_output=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("executed=38 passed=38 failed=0", output, output)
