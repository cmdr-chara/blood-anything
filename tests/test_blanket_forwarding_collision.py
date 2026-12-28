"""Unique-blanket forwarding collision: distinct rustc implementors erasing
to the same blood type must not receive forwarding witness impls.

`Wrap<u64>` and `Wrap<usize>` are distinct rustc types but erase to the same
blood implementor (`usize` erases to `u64`). Emitting a forwarding impl for
one would overlap the other, so both witness requirements are refused and
the callers stay untranslated. The non-colliding control implementor keeps
its forwarding impl and its caller translates.
"""
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

COLLISION_CRATE = """
pub trait Tools: Iterator {
    fn total(mut self) -> u32
    where
        Self: Sized,
    {
        let mut s = 0u32;
        while let Some(_) = self.next() { s += 1; }
        s
    }
}
impl<T: Iterator> Tools for T {}

pub struct Wrap<T> { pub pos: u32, pub len: u32, pub tag: T }
impl<T> Iterator for Wrap<T> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < self.len { self.pos += 1; Some(self.pos) } else { None }
    }
}

pub fn total_generic<I: Tools<Item = u32>>(it: I) -> u32 { it.total() }

pub fn drive_collision_u64(len: u32) -> u32 {
    total_generic(Wrap::<u64> { pos: 0, len, tag: 0 })
}

pub fn drive_collision_usize(len: u32) -> u32 {
    total_generic(Wrap::<usize> { pos: 0, len, tag: 0 })
}

pub struct Plain { pub pos: u32, pub len: u32 }
impl Iterator for Plain {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < self.len { self.pos += 1; Some(self.pos) } else { None }
    }
}

pub fn drive_control(len: u32) -> u32 {
    total_generic(Plain { pos: 0, len })
}
"""


def translate(source: str) -> str:
    cargo = shutil.which("cargo")
    if cargo is None:
        raise unittest.SkipTest("cargo toolchain unavailable")
    scratch = tempfile.TemporaryDirectory(prefix="ba-collision-")
    root = pathlib.Path(scratch.name)
    (root / "src").mkdir()
    (root / "Cargo.toml").write_text(
        "[package]\nname = \"coltest\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
    )
    (root / "src" / "lib.rs").write_text(source)
    check = subprocess.run(
        ["rustup", "run", "nightly-2026-10-01", "cargo", "check", "--quiet"],
        cwd=root, capture_output=True,
    )
    if check.returncode != 0:
        raise AssertionError(f"fixture does not compile: {check.stderr.decode()[-400:]}")
    target = root / "out"
    result = subprocess.run(
        ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
         "translate", "--rustc", str(root / "Cargo.toml"), str(target)],
        cwd=REPO, capture_output=True,
    )
    if result.returncode != 0:
        raise AssertionError(f"translation failed: {result.stderr.decode()[-400:]}")
    text = (target / "port.blood").read_text()
    scratch.cleanup()
    return text


class BlanketForwardingCollisionTest(unittest.TestCase):
    def test_colliding_instantiations_refused_control_forwarded(self):
        port = translate(COLLISION_CRATE)
        # Both rustc instances exist and erase to the same blood type.
        self.assertIn("pub fn total__Wrap_u64_(move this: Wrap<u64>) -> u32 {", port)
        self.assertIn("pub fn total__Wrap_usize_(move this: Wrap<u64>) -> u32 {", port)
        # Neither colliding implementor receives a forwarding witness impl.
        self.assertNotIn("impl BaTrait_Tools for Wrap<u64>", port)
        self.assertIn("TODO drive_collision_u64", port)
        self.assertIn("concrete trait witness", port)
        self.assertIn("TODO drive_collision_usize", port)
        # The non-colliding control keeps the forwarding impl and translates.
        self.assertIn("impl BaTrait_Tools for Plain {", port)
        self.assertIn("fn total(move arg0: Self) -> u32 { total__Plain(arg0) }", port)
        self.assertNotIn("TODO drive_control", port)
        self.assertIn("pub fn drive_control(len: u32) -> u32 {", port)


if __name__ == "__main__":
    unittest.main()
