import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
NIGHTLY = "nightly-2026-10-01"

SOURCE = """
pub struct Window<'a> { pub data: &'a [u8], pub cursor: usize }

pub fn search(w: &mut Window, width: usize) {
    let rest = &w.data[w.cursor..];
    w.cursor = 0;
    for group in rest.chunks_exact(width) {
        for j in 0..group.len() {
            if group[j] < 32 || group[j] == 34 || group[j] == 92 {
                w.cursor = unsafe { group.as_ptr().offset_from(w.data.as_ptr()) } as usize + j;
                return;
            }
        }
    }
    w.cursor = w.data.len() - rest.len() % width;
    while w.cursor < w.data.len() && w.data[w.cursor] >= 32
            && w.data[w.cursor] != 34 && w.data[w.cursor] != 92 {
        w.cursor += 1;
    }
}

pub fn offset(data: &[u8], start: usize, width: usize) -> isize {
    let tail = &data[start..];
    for chunk in tail.chunks_exact(width) {
        if chunk[0] == 34 {
            return unsafe { chunk.as_ptr().offset_from(data.as_ptr()) };
        }
    }
    -1
}

pub unsafe fn different(data: &[u8], other: &[u8]) -> isize {
    let tail = &data[1..];
    for chunk in tail.chunks_exact(1) {
        return unsafe { chunk.as_ptr().offset_from(other.as_ptr()) };
    }
    -1
}

pub fn replaced(w: &mut Window) -> isize {
    let tail = &w.data[1..];
    w.data = &w.data[1..];
    for group in tail.chunks_exact(2) {
        return unsafe { group.as_ptr().offset_from(w.data.as_ptr()) };
    }
    -1
}

pub fn changed(mut data: &[u8]) -> isize {
    let tail = &data[1..];
    data = &data[1..];
    for chunk in tail.chunks_exact(1) {
        return unsafe { chunk.as_ptr().offset_from(data.as_ptr()) };
    }
    -1
}

pub fn reassigned(data: &[u8]) -> isize {
    let mut tail = &data[1..];
    if data.len() > 4 { tail = &data[2..]; }
    for chunk in tail.chunks_exact(2) {
        return unsafe { chunk.as_ptr().offset_from(data.as_ptr()) };
    }
    -1
}
"""

CASES = [
    ([], 0, 1),
    ([34], 1, 1),
    ([34, 97, 97], 0, 2),
    ([97, 34, 97, 97], 1, 2),
    ([97] * 8 + [34, 97, 97, 97], 4, 4),
    ([97] * 9 + [34], 1, 1),
    ([97] * 7 + [92], 1, 8),
    ([97] * 9 + [31], 2, 8),
    ([97] * 14 + [34], 1, 4),
    ([97] * 15, 3, 4),
    ([97] * 20 + [1] + [97] * 6, 2, 8),
]


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup") and NIGHTLY in
    subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires native Blood and pinned rustc-dev",
)
class ChunkOrigins(unittest.TestCase):
    def test_tail_offsets(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "source.rs", root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("search", "offset"):
                self.assertIsNone(todos[name], todos[name])
            for name in ("different", "replaced", "changed", "reassigned"):
                self.assertTrue(todos[name], name)

            oracle = root / "oracle"
            rust = [SOURCE, "fn main() {"]
            for data, start, width in CASES:
                rust.append(f"""
    let mut w = Window {{ data: &{data}, cursor: {start} }};
    search(&mut w, {width});
    println!("{{}} {{}}", w.cursor, offset(&{data}, {start}, {width}));
""")
            rust.append("""
    std::panic::set_hook(Box::new(|_| {}));
    assert!(std::panic::catch_unwind(|| offset(&[0], 2, 1)).is_err());
    assert!(std::panic::catch_unwind(|| offset(&[], 0, 0)).is_err());
}
""")
            source.write_text("\n".join(rust))
            subprocess.run(["rustc", f"+{NIGHTLY}", source, "-o", oracle], check=True)
            expected = subprocess.check_output([oracle], text=True).splitlines()
            checks = ["namespace baport"]
            for (data, start, width), line in zip(CASES, expected, strict=True):
                cursor, distance = line.split()
                checks.append(f"""
test "search {len(data)} from {start} width {width}" {{
    let w = Window {{ data: {data}, cursor: {start} }}
    search(mut w, {width})
    assert w.cursor == {cursor}
    assert offset({data}, {start}, {width}) == {distance}
}}
""")
            (port / "offset_test.blood").write_text("\n".join(checks))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors"], cwd=port, env=env,
                capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
            native = subprocess.run(
                ["blood", "test", "--engine", "native"], cwd=port, env=env,
                capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            count = len(CASES)
            self.assertEqual(native.returncode, 0, output)
            self.assertIn(f"executed={count} passed={count} failed=0", output, output)
            (port / "offset_test.blood").write_text("""
namespace baport
test "tail starts past end" {
    let result = offset([0], 2, 1)
    assert result == result
}
test "zero width on empty tail" {
    let result = offset([], 0, 0)
    assert result == result
}
""")
            traps = subprocess.run(
                ["blood", "test", "--engine", "native"], cwd=port, env=env,
                capture_output=True, text=True,
            )
            output = traps.stdout + traps.stderr
            self.assertNotEqual(traps.returncode, 0, output)
            self.assertIn("executed=2 passed=0 failed=2", output, output)
