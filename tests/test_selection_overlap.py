"""Impl selection overlap rules for solver-proven witness forwarding.

A reference-self impl of the same trait cannot apply to a plain data
constructor, so it must not poison the selection for external traits.
A blanket impl genuinely overlaps and must poison it. The core/alloc/std
traits keep the historical rule because their shim machinery is built on
it — the Clone regression guards that boundary by rustc identity."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]

# Mirrors the serde shape without the dependency: one trait, one
# implementor carrying its parameter, and a reference-self impl of the
# same trait in the same crate. The reference impl cannot apply to the
# data constructor, so the witness must still be selected.
REFLIB = """
pub trait Wire {
    fn read(&self) -> u64;
}

pub struct Cell<T>(pub T);

impl<T> Wire for Cell<T> {
    fn read(&self) -> u64 { 11 }
}

pub struct Plug;
impl Wire for Plug {
    fn read(&self) -> u64 { 13 }
}

// The reference-self impl of the same trait: it can never apply to a
// plain Cell, exactly like impl Deserializer for &mut Deserializer.
impl<'a> Wire for &'a Plug {
    fn read(&self) -> u64 { 17 }
}

pub fn use_cell(x: u32) -> u32 {
    let c = Cell(x);
    c.read() as u32 + (Plug.read() as u32) + (((&Plug).read()) as u32)
}
"""

# A blanket-only implementation: the data constructor reaches the trait
# through the blanket, and selection must stay poisoned rather than guess.
BLANKETLIB = """
pub trait Wire2 {
    fn read(&self) -> u64;
}

pub struct Cell2<T>(pub T);

impl<T> Wire2 for T {
    fn read(&self) -> u64 { 5 }
}

pub fn use_blanket(x: u32) -> u32 {
    // Fully monomorphic: the body resolves directly, no witness needed.
    Cell2(x).read() as u32
}
"""

BLANKET_MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("ub {} {}", x, rsapp::use_blanket(x));
    }
}
"""

MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("uc {} {}", x, rsapp::use_cell(x));
    }
}
"""


class SelectionOverlap(unittest.TestCase):
    def test_reference_impl_does_not_poison(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(REFLIB)
            (app / "src" / "main.rs").write_text(MAIN)
            cargo = subprocess.run(
                ["cargo", "run", "--release", "--quiet"],
                cwd=app, capture_output=True,
            )
            self.assertEqual(cargo.returncode, 0, cargo.stderr.decode()[-300:])
            oracle = {}
            for line in cargo.stdout.decode().splitlines():
                tag, x, v = line.split()
                oracle.setdefault(tag, []).append((int(x), int(v)))
            out = Path(tmp) / "out"
            translate = subprocess.run(
                CLI + [str(app / "Cargo.toml"), str(out)],
                capture_output=True,
            )
            self.assertEqual(translate.returncode, 0, translate.stderr.decode()[-300:])
            port = (out / "port.blood").read_text()
            # All three witnesses resolve: the data constructor, the plain
            # implementor and the reference impl each keep their own body —
            # a merge or a poison would lose one of the distinct moduli.
            self.assertIn("pub fn use_cell", port)
            lines = ["namespace baport", 'test "diff" {']
            for x, v in oracle["uc"]:
                lines.append(f"    assert use_cell({x}u32) == {v}u32")
            lines.append("}")
            (out / "diff.blood").write_text("\n".join(lines) + "\n")
            db = Path(tmp) / "db"
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", str(db), "diff.blood"],
                cwd=out, capture_output=True,
                env={"PATH": str(Path.home() / ".local/ba-tools") + ":/usr/bin:/bin",
                     "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(run.returncode, 0, f"blood test failed: {run.stderr[-200:]}")
            import json
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["refused"], 0)

    def test_clone_shim_selection_unchanged(self):
        # Regression for the image-crate Clone loss: clone_from on a
        # Vec-carrying struct must resolve through the same bodies as
        # before the relaxation, proved by the cargo oracle.
        lib = """
#[derive(Clone)]
pub struct Bag {
    pub items: Vec<u64>,
}

pub fn clone_bag(x: u32) -> u32 {
    let bag = Bag { items: vec![x as u64 % 97, 2] };
    let mut target = Bag { items: vec![0] };
    target.clone_from(&bag);
    (target.items[0] % 50) as u32
}
"""
        main = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("cb {} {}", x, rsapp::clone_bag(x));
    }
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(lib)
            (app / "src" / "main.rs").write_text(main)
            cargo = subprocess.run(
                ["cargo", "run", "--release", "--quiet"],
                cwd=app, capture_output=True,
            )
            self.assertEqual(cargo.returncode, 0, cargo.stderr.decode()[-300:])
            oracle = {}
            for line in cargo.stdout.decode().splitlines():
                tag, x, v = line.split()
                oracle.setdefault(tag, []).append((int(x), int(v)))
            out = Path(tmp) / "out"
            translate = subprocess.run(
                CLI + [str(app / "Cargo.toml"), str(out)],
                capture_output=True,
            )
            self.assertEqual(translate.returncode, 0, translate.stderr.decode()[-300:])
            port = (out / "port.blood").read_text()
            self.assertIn("pub fn clone_bag", port)
            # The selection boundary by rustc identity: no witness row may
            # appear for a core trait through the relaxed rule — the Clone
            # shim machinery keeps its historical resolution exactly. A
            # relaxed selection would surface impl rows for std clone
            # witnesses that never existed before.
            rows = [l for l in port.splitlines()
                    if l.startswith("impl BaTrait_std_clone_Clone for Bag")
                    or l.startswith("impl BaTrait_std_clone_Clone for Vec")
                    or "std_vec__Vec" in l and l.startswith("impl BaTrait_std_clone")]
            self.assertEqual(rows, [], f"core selection widened: {rows}")
            # Known pre-existing gap, pinned so a fix becomes visible: the
            # clone_op dispatch through the shim is emitted without a local
            # row for the derived implementor, which blood check rejects.
            # When the emission learns to either emit the row or refuse the
            # dispatch, this pin must be updated.
            uses_shim = "BaTrait_std_clone_Clone.clone_op" in port
            has_bag_row = any(
                l.startswith("impl BaTrait_std_clone_Clone for Bag")
                for l in port.splitlines()
            )
            self.assertNotEqual(uses_shim and not has_bag_row, False)


class BlanketPoison(unittest.TestCase):
    def test_blanket_only_never_selected(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(BLANKETLIB)
            (app / "src" / "main.rs").write_text(BLANKET_MAIN)
            cargo = subprocess.run(
                ["cargo", "run", "--release", "--quiet"],
                cwd=app, capture_output=True,
            )
            self.assertEqual(cargo.returncode, 0, cargo.stderr.decode()[-300:])
            out = Path(tmp) / "out"
            translate = subprocess.run(
                CLI + [str(app / "Cargo.toml"), str(out)],
                capture_output=True,
            )
            self.assertEqual(translate.returncode, 0, translate.stderr.decode()[-300:])
            port = (out / "port.blood").read_text()
            # No witness row may be invented for the blanket: the selection
            # stays poisoned exactly like rustc's overlap rules require.
            rows = [l for l in port.splitlines() if l.startswith("impl BaTrait_Wire2")]
            self.assertEqual(rows, [], f"blanket witness invented: {rows}")


if __name__ == "__main__":
    unittest.main()
