"""Crate provenance for the entropy interception: user types whose names
contain "Rng" with their own random_range methods are ordinary user code,
never the rand crate service. The typed identity is the crate name plus
the method owner — not the spelling."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

LIB = '''
pub struct FakeRng {
    pub state: u64,
}
impl FakeRng {
    pub fn random_range(&mut self, range: std::ops::Range<u64>) -> u64 {
        self.state = self.state.wrapping_mul(31).wrapping_add(7);
        range.start + self.state % (range.end - range.start)
    }
}
pub fn use_fake(seed: u64) -> u64 {
    let mut r = FakeRng { state: seed };
    r.random_range(0..10)
}
'''


@unittest.skipUnless(shutil.which("cargo"), "cargo required")
class RandOmonyms(unittest.TestCase):
    def test_user_rng_type_not_intercepted(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "c"
        (crate / "src").mkdir(parents=True)
        (crate / "src/lib.rs").write_text(LIB)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "c"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        rep = json.loads((out / "translation.json").read_text())
        todos = {f["name"]: f.get("todo") for f in rep["functions"]}
        self.assertIsNone(todos.get("use_fake"), todos.get("use_fake"))
        self.assertIsNone(todos.get("FakeRng_random_range"), todos.get("FakeRng_random_range"))
        text = (out / "port.blood").read_text()
        self.assertNotIn("BaRandom", text, "user types must not reach the entropy service")
        self.assertNotIn("BaRngHandle", text)

    def test_empty_range_guard_shape(self):
        # the inverted/empty range guard is structural: the width assertion
        # traps in exactly the executions where the crate panics — verify
        # the emitted shape carries the guard before the draw
        real = pathlib.Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust"))
        if not real.exists():
            self.skipTest("pinned clone missing")
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(real / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        text = (out / "port.blood").read_text()
        import re
        draws = re.findall(r"let baRandWidth\d+: u64 = baRandRange\d+\.1 - baRandRange\d+\.0\n\s+assert baRandWidth\d+ > 0u64\n\s+baRandRange\d+\.0 \+ BaRandom\.next_below_u64", text)
        self.assertTrue(draws, "every draw must compute width, assert positive, then draw")


if __name__ == "__main__":
    unittest.main()
