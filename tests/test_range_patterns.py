import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

PROBE = '''pub fn probe_at_range(b: u8) -> u32 {
    match b {
        c @ b'1'..=b'9' => c as u32,
        _ => 0,
    }
}
pub fn probe_at_lit(b: u8) -> u32 {
    match b {
        c @ 42 => c as u32,
        _ => 0,
    }
}
pub fn probe_at_or(b: u8) -> u32 {
    match b {
        c @ (1..=4 | 8) => c as u32,
        _ => 0,
    }
}
pub fn probe_while_let(x: &[u8]) -> u32 {
    let mut i = 0usize;
    let mut sum = 0u32;
    while let c @ b'0'..=b'9' = x.get(i).copied().unwrap_or(0) {
        sum += c as u32;
        i += 1;
        if i >= x.len() { break }
    }
    sum
}
pub fn probe_if_let(b: u8) -> u32 {
    if let b'0'..=b'9' = b {
        100
    } else {
        200
    }
}
pub fn probe_if_let_at(x: u8) -> u32 {
    if let c @ 1..=9 = x {
        c as u32
    } else {
        0
    }
}
pub fn probe_effect(x: u8, log: &mut u32) -> u32 {
    *log += 1;
    if let c @ 1..=9 = { *log += 10; x } {
        *log += 100;
        c as u32
    } else {
        0
    }
}
'''

STRUCTURAL = '''#[derive(Clone, Copy)]
pub struct P { pub a: i32, pub b: i32 }
pub fn guarded(p: P, limit: i32) -> i32 {
    let q = P { a: 100, b: 100 };
    let r = match p { q @ P { a, .. } if q.b > limit => a, _ => -1 };
    r + q.a
}
pub fn conditional(p: P, other: P) -> i32 {
    match p {
        q @ P { a: 1, .. } => {
            if let k @ P { b: 5, .. } = other { k.a * 100 + q.b } else { 7 }
        }
        _ => 0,
    }
}
pub fn nested(p: P, other: P) -> i32 {
    match p {
        q @ P { a: 1, .. } => {
            let z = match other { k @ P { b: 5, .. } => k.a * 100 + q.b, _ => 7 };
            z + q.a
        }
        _ => 0,
    }
}
'''


class RangePatternTest(unittest.TestCase):
    def test_binding_at_range_and_conditional_desugar(self):
        root = tempfile.mkdtemp()
        src = os.path.join(root, "src")
        os.makedirs(src)
        open(os.path.join(root, "Cargo.toml"), "w").write(
            '[package]\nname="pp"\nversion="0.1.0"\nedition="2021"\n')
        open(os.path.join(src, "lib.rs"), "w").write(PROBE)
        out = os.path.join(root, "out")
        subprocess.run(
            [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
             os.path.join(root, "Cargo.toml"), out, "--rustc"],
            cwd=ROOT, capture_output=True)
        data = json.load(open(os.path.join(out, "translation.json")))
        names = {f["name"] for f in data["functions"] if not f.get("todo")}
        for want in ("probe_at_range", "probe_at_lit", "probe_at_or",
                     "probe_while_let", "probe_if_let", "probe_if_let_at",
                     "probe_effect"):
            self.assertIn(want, names)
        open(os.path.join(out, "port_test.blood"), "w").write('''namespace baport
test "at range patterns and conditional desugar" {
    assert probe_at_range(53) == 53
    assert probe_at_range(48) == 0
    assert probe_at_lit(42) == 42
    assert probe_at_lit(41) == 0
    assert probe_at_or(3) == 3
    assert probe_at_or(8) == 8
    assert probe_at_or(7) == 0
    assert probe_while_let([49, 50, 32]) == 99
    assert probe_while_let([]) == 0
    assert probe_while_let([122]) == 0
    assert probe_while_let([57]) == 57
    assert probe_if_let(53) == 100
    assert probe_if_let(20) == 200
    assert probe_if_let_at(5) == 5
    assert probe_if_let_at(0) == 0
    assert probe_if_let_at(10) == 0
    let log = 0
    assert probe_effect(5, mut log) == 5
    assert log == 111
    let log2 = 0
    assert probe_effect(0, mut log2) == 0
    assert log2 == 11
}
''')
        r = subprocess.run(["blood", "test"], cwd=out, capture_output=True)
        output = r.stdout + r.stderr
        self.assertIn(b"passed=1", output, output[-400:])
        self.assertIn(b"failed=0", output, output[-400:])
        self.assertIn(b"refused=0", output, output[-400:])

    def test_structural_binding_names_its_own_subject(self):
        with tempfile.TemporaryDirectory() as root:
            src = Path(root) / "lib.rs"
            src.write_text(STRUCTURAL)
            out = Path(root) / "out"
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(src), str(out)], cwd=ROOT, capture_output=True)
            data = json.loads((out / "translation.json").read_text())
            blocked = {f["name"] for f in data["functions"] if f.get("todo")}
            self.assertEqual(blocked, {"conditional"})
            (out / "port_test.blood").write_text('''namespace baport
test "structural bindings" {
    assert guarded(P { a: 3, b: 5 }, 2) == 103
    assert guarded(P { a: 3, b: 1 }, 2) == 99
    assert nested(P { a: 1, b: 3 }, P { a: 2, b: 5 }) == 204
    assert nested(P { a: 1, b: 3 }, P { a: 2, b: 4 }) == 8
    assert nested(P { a: 0, b: 3 }, P { a: 2, b: 5 }) == 0
}
''')
            result = subprocess.run(["blood", "test"], cwd=out, capture_output=True, text=True)
            self.assertIn("passed=1 failed=0 skipped=0 refused=0", result.stdout + result.stderr)

    def test_nested_constructor_and_field_ranges(self):
        with tempfile.TemporaryDirectory() as root:
            src = Path(root) / "lib.rs"
            src.write_text('''
pub struct Pair { pub a: u8, pub b: u8 }
fn digit2(b: Option<u8>) -> i32 {
    match b {
        Some(b'0'..=b'9' | b'-') => 1,
        _ => 0,
    }
}
pub fn probe_digit(n: u8) -> i32 { digit2(Some(n)) }
pub fn structfield(p: Pair) -> i32 {
    match p {
        Pair { a: 1..=9, b } => b as i32,
        _ => -1,
    }
}
pub fn tuple_nested(t: (u8, u8)) -> i32 {
    match t {
        (1..=3, x) => x as i32,
        _ => -1,
    }
}
pub fn neg_or(b: Option<u8>) -> i32 {
    match b {
        Some(b'0'..=b'9') | None => 1,
        _ => 0,
    }
}
''')
            out = Path(root) / "out"
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(src), str(out)], cwd=ROOT, capture_output=True)
            data = json.loads((out / "translation.json").read_text())
            items = {f["name"]: f for f in data["functions"]}
            for want in ("probe_digit", "structfield", "tuple_nested"):
                self.assertIsNone(items[want]["todo"], items[want]["todo"])
            # A range inside one alternative of an or-pattern cannot bind the
            # fresh name in the sibling alternatives, so it stays a todo
            # rather than emitting Blood the checker would reject.
            self.assertEqual(items["neg_or"]["todo"], "pattern")
            (out / "port_test.blood").write_text('''namespace baport
test "nested constructor and field ranges" {
    assert probe_digit(53) == 1
    assert probe_digit(45) == 1
    assert probe_digit(48) == 1
    assert probe_digit(57) == 1
    assert probe_digit(47) == 0
    assert probe_digit(58) == 0
    assert probe_digit(0) == 0
    assert structfield(Pair { a: 5, b: 7 }) == 7
    assert structfield(Pair { a: 1, b: 2 }) == 2
    assert structfield(Pair { a: 9, b: 3 }) == 3
    assert structfield(Pair { a: 0, b: 4 }) == -1
    assert structfield(Pair { a: 10, b: 4 }) == -1
    assert tuple_nested((2, 40)) == 40
    assert tuple_nested((3, 41)) == 41
    assert tuple_nested((4, 42)) == -1
    assert tuple_nested((0, 43)) == -1
}
''')
            result = subprocess.run(["blood", "test"], cwd=out, capture_output=True, text=True)
            self.assertIn("passed=1 failed=0 skipped=0 refused=0", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
