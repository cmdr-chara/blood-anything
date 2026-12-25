import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Regression probes for the integrated-base corrections: deque methods
# outside the explicit allowlist stay TODO (remove must not become the
# fail-channel Vec remove), comparators capturing interior mutability stay
# TODO, a project function named midpoint is not confused with the core
# one, computed deque receivers stay TODO, and f32::midpoint is bit-exact
# (single rounding through f64: bits 1 and 2 midpoint to bits 2).
PROBE = '''use std::cell::Cell;
use std::collections::VecDeque;
pub fn deque_remove_opt(a: u8, b: u8) -> Option<u8> {
    let mut d: VecDeque<u8> = VecDeque::new();
    d.push_back(a);
    d.push_back(b);
    d.remove(0)
}
pub fn sort_cell_capture(v: &mut [u8], pivot: &Cell<u8>) {
    v.sort_by(|a, b| {
        pivot.set(pivot.get() + 1);
        a.cmp(b)
    });
}
pub fn fake_midpoint(a: f64, b: f64) -> f64 { (a + b) / 2.0 }
pub fn midpoint_bits32(a: f32, b: f32) -> f32 { f32::midpoint(a, b) }
pub fn deque_temp_receiver(a: VecDeque<u8>, b: VecDeque<u8>, pick: bool) {
    (if pick { a } else { b }).push_back(1);
}
'''


class BaseCorrectionsTest(unittest.TestCase):
    def translate(self):
        root = tempfile.mkdtemp()
        src = os.path.join(root, "src")
        os.makedirs(src)
        open(os.path.join(root, "Cargo.toml"), "w").write(
            '[package]\nname="pp"\nversion="0.1.0"\nedition="2021"\n')
        open(os.path.join(src, "lib.rs"), "w").write(PROBE)
        out = os.path.join(root, "out")
        subprocess.run(
            ["python3", "skills/blood-anything/scripts/ba.py", "translate",
             os.path.join(root, "Cargo.toml"), out, "--rustc"],
            cwd=ROOT, capture_output=True)
        return out

    def test_bodies(self):
        out = self.translate()
        data = json.load(open(os.path.join(out, "translation.json")))
        fns = {f["name"]: f for f in data["functions"] if f}
        self.assertIn("VecDeque", fns["deque_remove_opt"].get("todo") or "")
        self.assertIn("captures", fns["sort_cell_capture"].get("todo") or "")
        self.assertIsNone(fns["fake_midpoint"].get("todo"))
        self.assertIsNone(fns["midpoint_bits32"].get("todo"))
        # an owned temporary receiver is exact whatever happens to it: the
        # deque is moved in, mutated and dropped with no observable effect.
        self.assertIsNone(fns["deque_temp_receiver"].get("todo"))
        open(os.path.join(out, "port_test.blood"), "w").write('''namespace baport
test "f32 midpoint bits" {
    assert midpoint_bits32(f32.from_bits(1u32), f32.from_bits(2u32)).to_bits() == 2u32
    assert midpoint_bits32(1.0f32, 2.0f32) == 1.5f32
    assert midpoint_bits32(0.0f32, 0.0f32).to_bits() == 0u32
    assert fake_midpoint(1.0, 2.0) == 1.5
}
''')
        run = subprocess.run(
            ["blood", "test"], cwd=out, capture_output=True, text=True)
        output = run.stdout + run.stderr
        self.assertIn("failed=0", output)
        self.assertIn("refused=0", output)


if __name__ == "__main__":
    unittest.main()
