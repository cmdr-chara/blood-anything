"""Impl selection overlap rules for solver-proven witness forwarding.

A reference-self impl of the same trait cannot apply to a plain data
constructor, so it must not poison the selection for external traits.
The core/alloc/std traits keep the historical rule because their shim
machinery is built on it.

Honesty note on coverage: the monomorphic chains here cannot isolate
selected_parametric_impl — rustc statically resolves every call and the
witness rows never engage. Minimal fixtures with surviving generic
bodies (never instantiated, two-crate, generic methods) are dropped or
monomorphized before the path engages. The end-to-end proof that the
relaxation is load-bearing is the serde_json measurement itself: the
six deserialize_any/map/str bodies of I128/U128Deserializer exist only
because impl<'de, R> Deserializer for &mut Deserializer<R> no longer
poisons the selection; reverting that commit removes exactly those six — verified by
measurement: at 5054aa3b (its parent) json translates 927/1009, at
6d6e114a it translates 933/1015 with the six new external bodies.
What IS proven here by execution against the cargo oracle: the three
implementors of one trait keep their distinct bodies through the
translation (a merge or a poison breaking the static resolution would
lose one of the distinct moduli), the reference impl is reachable
through UFCS with its own body, blanket-only traits never invent
witness rows, and the Clone shim boundary is unwidened with a positive
scalar execution control."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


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
// plain Cell, exactly like impl Deserializer for &mut Deserializer in
// serde_json. Its body is distinct (17) so a merged resolution fails
// the oracle.
impl<'a> Wire for &'a Plug {
    fn read(&self) -> u64 { 17 }
}

pub fn use_cell(x: u32) -> u32 {
    let c = Cell(x);
    // UFCS is required: method syntax on &Plug auto-derefs to Plug.
    // The weights make every implementor distinguishable: a swap of any
    // two bodies changes the result, which a plain sum could not.
    let reference = <&Plug as Wire>::read(&&Plug);
    c.read() as u32 + (Plug.read() as u32) * 1024 + (reference as u32) * 65536
}
"""

REFMAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("uc {} {}", x, rsapp::use_cell(x));
    }
}
"""

BLANKETLIB = """
pub trait Wire2 {
    fn read(&self) -> u64;
}

pub struct Cell2<T>(pub T);

impl<T> Wire2 for T {
    fn read(&self) -> u64 { 5 }
}

pub fn use_blanket(x: u32) -> u32 {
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

CLONE_LIB = """
#[derive(Clone)]
pub struct Pair {
    pub a: u32,
    pub b: u32,
}

pub fn clone_pair(x: u32) -> u32 {
    let pair = Pair { a: x % 97, b: 2 };
    let copied = pair.clone();
    (copied.a % 50) + copied.b
}

pub fn clone_scalar(x: u32) -> u32 {
    let v = x % 89;
    let copied = v.clone();
    copied % 50
}
"""

CLONE_MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("cp {} {}", x, rsapp::clone_pair(x));
        println!("cs {} {}", x, rsapp::clone_scalar(x));
    }
}
"""


def build_app(tmp, lib, main):
    app = Path(tmp) / "app"
    (app / "src").mkdir(parents=True)
    (app / "Cargo.toml").write_text(
        '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (app / "src" / "lib.rs").write_text(lib)
    (app / "src" / "main.rs").write_text(main)
    return app


def cargo_oracle(app):
    cargo = subprocess.run(
        ["cargo", "run", "--release", "--quiet"],
        cwd=app, capture_output=True,
    )
    assert cargo.returncode == 0, cargo.stderr.decode()[-300:]
    oracle = {}
    for line in cargo.stdout.decode().splitlines():
        tag, x, v = line.split()
        oracle.setdefault(tag, []).append((int(x), int(v)))
    return oracle


def translate(app, tmp):
    out = Path(tmp) / "out"
    result = subprocess.run(
        CLI + [str(app / "Cargo.toml"), str(out)],
        capture_output=True,
    )
    assert result.returncode == 0, result.stderr.decode()[-300:]
    return out


def blood_run(out, fn_name, rows, tmp):
    lines = ["namespace baport", 'test "diff" {']
    for x, v in rows:
        lines.append(f"    assert {fn_name}({x}u32) == {v}u32")
    lines.append("}")
    (out / "diff.blood").write_text("\n".join(lines) + "\n")
    db = Path(tmp) / "db"
    run = subprocess.run(
        ["blood", "test", "--engine", "native", "--json", "--db", str(db), "diff.blood"],
        cwd=out, capture_output=True, env=blood_env(),
    )
    assert run.returncode == 0, f"blood test failed: {run.stderr[-200:]}"
    result = json.loads(run.stdout.decode().strip().splitlines()[-1])
    return result


def exact_counters(result):
    assert result["listed"] == 0, result  # nonzero only in --list mode
    assert result["picked"] == 1, result
    assert result["executed"] == 1, result
    assert result["passed"] == 1, result
    assert result["cached"] == 0, result
    assert result["failed"] == 0, result
    assert result["skipped"] == 0, result
    assert result["refused"] == 0, result


class SelectionOverlap(unittest.TestCase):
    def test_reference_impl_distinct_bodies(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = build_app(tmp, REFLIB, REFMAIN)
            oracle = cargo_oracle(app)
            out = translate(app, tmp)
            port = (out / "port.blood").read_text()
            self.assertIn("pub fn use_cell", port)
            result = blood_run(out, "use_cell", oracle["uc"], tmp)
            exact_counters(result)


class BlanketPoison(unittest.TestCase):
    def test_blanket_only_never_selected(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = build_app(tmp, BLANKETLIB, BLANKET_MAIN)
            cargo_oracle(app)
            out = translate(app, tmp)
            port = (out / "port.blood").read_text()
            rows = [l for l in port.splitlines() if l.startswith("impl BaTrait_Wire2")]
            self.assertEqual(rows, [], f"blanket witness invented: {rows}")


class CloneShimBoundary(unittest.TestCase):
    def test_clone_positive_control_executes(self):
        # Positive control: scalar and plain-struct Clone execute against
        # the cargo oracle with exact counters, proving the shim machinery
        # itself is intact.
        with tempfile.TemporaryDirectory() as tmp:
            app = build_app(tmp, CLONE_LIB, CLONE_MAIN)
            oracle = cargo_oracle(app)
            out = translate(app, tmp)
            port = (out / "port.blood").read_text()
            self.assertIn("pub fn clone_pair", port)
            self.assertIn("pub fn clone_scalar", port)
            for tag, fn in (("cp", "clone_pair"), ("cs", "clone_scalar")):
                result = blood_run(out, fn, oracle[tag], tmp)
                exact_counters(result)

    def test_clone_selection_not_widened(self):
        # The boundary by rustc identity: the relaxation must never apply
        # to core traits, so no Clone witness rows may materialize through
        # the relaxed rule. Documented pre-existing gap, pinned so a fix
        # becomes visible: a derive on a Vec-carrying struct emits the
        # clone_op dispatch without a local row, which blood check rejects
        # — execution of that shape is impossible until the emission
        # either emits the row or refuses the dispatch.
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
            app = build_app(tmp, lib, main)
            cargo_oracle(app)
            out = translate(app, tmp)
            port = (out / "port.blood").read_text()
            self.assertIn("pub fn clone_bag", port)
            widened = [l for l in port.splitlines()
                       if l.startswith("impl BaTrait_std_clone_Clone for Bag")
                       or l.startswith("impl BaTrait_std_clone_Clone for Vec")]
            self.assertEqual(widened, [], f"core selection widened: {widened}")
            uses_shim = "BaTrait_std_clone_Clone.clone_op" in port
            has_bag_row = any(
                l.startswith("impl BaTrait_std_clone_Clone for Bag")
                for l in port.splitlines()
            )
            # Pinned gap: dispatch without row. When the emission learns to
            # emit the row or refuse the dispatch this pin must flip.
            self.assertTrue(uses_shim and not has_bag_row)


if __name__ == "__main__":
    unittest.main()
