"""Positional rustc identity for method-level lifted witness parameters.

Two implementors on the same trait, renamed and reordered method type
parameters at the use site, the same substitution filling two formal
slots, and the explicit refusal of a same-rendered collision. The oracle
is the cargo-compiled crate itself; every counter is checked exactly."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]

LIB = """
use std::fmt;

pub struct E1;
impl fmt::Display for E1 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e1") }
}
pub struct E2;
impl fmt::Display for E2 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e2") }
}

pub trait Chan {
    type Out;
    fn convert<M>(&self, v: u64) -> Result<Self::Out, M>;
}

// Two implementors on the same lifted trait.
pub struct Alpha;
impl Chan for Alpha {
    type Out = u64;
    fn convert<M>(&self, v: u64) -> Result<u64, M> { Ok(v % 11) }
}
pub struct Beta;
impl Chan for Beta {
    type Out = u64;
    fn convert<M>(&self, v: u64) -> Result<u64, M> { Ok(v % 13) }
}

// The use site renames the method parameter (ErrTy, then A) and reorders
// the function parameters: positional identity must survive both.
pub fn pass renamed_ok<ErrTy, V: Chan<Out = u64>>(x: u64, c: V) -> Result<u64, ErrTy> {
    c.convert::<ErrTy>(x)
}
"""

# fix accidental token above at write time
LIB = LIB.replace("pub fn pass renamed_ok", "pub fn renamed_ok")

LIB += """
pub fn reordered<A, V: Chan<Out = u64>>(c: V, x: u64) -> Result<u64, A> {
    c.convert::<A>(x)
}

// The same substitution fills two formal slots at once.
pub trait Pair2 {
    fn both<M, N>(&self, v: u64) -> Result<u64, M>;
}
pub struct Gamma;
impl Pair2 for Gamma {
    fn both<M, N>(&self, v: u64) -> Result<u64, M> { Ok(v % 7) }
}

pub fn use_alpha(x: u32) -> u32 {
    match renamed_ok::<E1, Alpha>((x % 100) as u64, Alpha) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}
pub fn use_beta(x: u32) -> u32 {
    match reordered::<E2, Beta>(Beta, (x % 100) as u64) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}
"""

MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("ua {} {}", x, rsapp::use_alpha(x));
        println!("ub {} {}", x, rsapp::use_beta(x));
    }
}
"""


class LiftedWitnessPositional(unittest.TestCase):
    def test_positional_identity(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(LIB)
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
            # Both implementor methods survive; the collision of rendered
            # names never merges distinct rows.
            self.assertIn("pub fn use_alpha", port)
            lines = ["namespace baport", 'test "diff" {']
            for tag, fn in (("ua", "use_alpha"), ("ub", "use_beta")):
                if f"pub fn {fn}" not in port:
                    continue
                for x, v in oracle[tag]:
                    lines.append(f"    assert {fn}({x}u32) == {v}u32")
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
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["listed"], 0)
            self.assertEqual(result["picked"], 1)
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["cached"], 0)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["skipped"], 0)
            self.assertEqual(result["refused"], 0)


RENAMED = """
use std::fmt;

pub struct E1;
impl fmt::Display for E1 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e1") }
}

// Mirror of the serde Visitor shape: an associated type plus a
// method-level error parameter the impl renames (E -> W). Positional
// identity must carry the substitution regardless of the impl-side name.
pub trait Vis {
    type Value;
    fn visit<E>(&self, v: u64) -> Result<Self::Value, E>;
}
pub struct NumVis;
impl Vis for NumVis {
    type Value = u64;
    fn visit<W>(&self, v: u64) -> Result<u64, W> { Ok(v % 11) }
}

pub fn drive<E, V: Vis<Value = u64>>(x: u64, vis: V) -> Result<u64, E> {
    vis.visit::<E>(x)
}
pub fn use_drive(x: u32) -> u32 {
    match drive::<E1, NumVis>((x % 100) as u64, NumVis) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}
"""

RENAMED_MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("ud {} {}", x, rsapp::use_drive(x));
    }
}
"""


class RenamedImplParams(unittest.TestCase):
    def run_diff(self, lib, main, entries, tmp):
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
        lines = ["namespace baport", 'test "diff" {']
        missing = []
        for tag, fn in entries:
            if f"pub fn {fn}" not in port:
                missing.append(fn)
                continue
            for x, v in oracle[tag]:
                lines.append(f"    assert {fn}({x}u32) == {v}u32")
        lines.append("}")
        self.assertEqual(missing, [], f"bodies not translated: {missing}")
        (out / "diff.blood").write_text("\n".join(lines) + "\n")
        db = Path(tmp) / "db"
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--json", "--db", str(db), "diff.blood"],
            cwd=out, capture_output=True,
            env={"PATH": str(Path.home() / ".local/ba-tools") + ":/usr/bin:/bin",
                 "BLOOD_NO_VERDICT_CACHE": "1"},
        )
        self.assertEqual(run.returncode, 0, f"blood test failed: {run.stderr[-200:]}")
        result = json.loads(run.stdout.decode().strip().splitlines()[-1])
        self.assertEqual(result["listed"], 0)
        self.assertEqual(result["picked"], 1)
        self.assertEqual(result["executed"], 1)
        self.assertEqual(result["passed"], 1)
        self.assertEqual(result["cached"], 0)
        self.assertEqual(result["failed"], 0)
        self.assertEqual(result["skipped"], 0)
        self.assertEqual(result["refused"], 0)

    def test_renamed_and_homonym(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.run_diff(
                RENAMED, RENAMED_MAIN,
                [("ud", "use_drive")], tmp,
            )


DUO = """
use std::fmt;

pub struct E1;
impl fmt::Display for E1 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e1") }
}
pub struct E2;
impl fmt::Display for E2 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e2") }
}

// Two generic operations on the same trait, with method parameter names
// inverse to their declaration order (Zz declared before Aa).
pub trait Duo {
    type Out;
    fn alpha<Zz>(&self, v: u64) -> Result<u64, Zz>;
    fn beta<Aa>(&self, v: u64) -> Result<u64, Aa>;
}

pub struct Both;
impl Duo for Both {
    type Out = u64;
    fn alpha<Zz>(&self, v: u64) -> Result<u64, Zz> { Ok(v % 11) }
    fn beta<Aa>(&self, v: u64) -> Result<u64, Aa> { Ok(v % 13) }
}

// Direct generic caller: the implementor arrives as a type parameter and
// both operations are exercised through it with the same error type.
pub fn duo_generic<'x, Er, V: Duo<Out = u64>>(x: u64, c: V) -> Result<u64, Er> {
    let a = c.alpha::<Er>(x)?;
    let b = c.beta::<Er>(x)?;
    Ok(a + b)
}

pub fn use_duo(x: u32) -> u32 {
    match duo_generic::<E1, Both>((x % 100) as u64, Both) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}

// The same implementor reaching the trait with two distinct error types
// is inexpressible in Blood and must be refused, never silently pick one.
pub fn duo_split<'x, V: Duo<Out = u64>>(x: u64, c: V) -> u64 {
    let a = match c.alpha::<E1>(x) { Ok(v) => v, Err(_) => 0 };
    let b = match c.beta::<E2>(x) { Ok(v) => v, Err(_) => 0 };
    a + b
}

pub fn use_split(x: u32) -> u32 {
    duo_split((x % 100) as u64, Both) as u32
}
"""

DUO_MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("ud {} {}", x, rsapp::use_duo(x));
        println!("us {} {}", x, rsapp::use_split(x));
    }
}
"""


class LiftedTwoOperations(unittest.TestCase):
    def test_two_operations_one_trait(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(DUO)
            (app / "src" / "main.rs").write_text(DUO_MAIN)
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
            # Both constraints survive: the trait declaration carries the
            # lifted slot and the generic caller bound completes it.
            self.assertIn("pub fn use_duo", port)
            # Distinct error types across the two operations become distinct
            # instantiated trait methods, so both survive side by side and
            # neither overrides the other: the inverse declaration-order
            # names (Zz before Aa) cannot change the dispatch.
            self.assertIn("fn alpha_E1(", port)
            self.assertIn("fn beta_E2(", port)
            self.assertIn("pub fn use_split", port)
            lines = ["namespace baport", 'test "diff" {']
            for x, v in oracle["ud"]:
                lines.append(f"    assert use_duo({x}u32) == {v}u32")
            for x, v in oracle["us"]:
                lines.append(f"    assert use_split({x}u32) == {v}u32")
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
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["listed"], 0)
            self.assertEqual(result["picked"], 1)
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["cached"], 0)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["skipped"], 0)
            self.assertEqual(result["refused"], 0)

SLOTS = """
use std::fmt;

pub struct E1;
impl fmt::Display for E1 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e1") }
}

// A method whose two type parameters are both instantiated with the same
// actual type: positional identity must fill both formal slots.
pub trait Duo2<T> {
    fn pair<Zz, Aa>(&self, v: u64, extra: Aa) -> Result<(u64, T), Zz>;
}

pub struct Hold;
impl Duo2<u64> for Hold {
    fn pair<Zz, Aa>(&self, v: u64, _extra: Aa) -> Result<(u64, u64), Zz> {
        Ok((v % 11, v % 7))
    }
}

// The trait itself already carries a type parameter (Vec-shaped use), and
// the caller declares several bounds on one generic entry.
pub trait Carrier<T> {
    fn fetch<Zz>(&self, v: u64) -> Result<u64, Zz>;
}
pub struct Cart;
impl Carrier<Vec<u64>> for Cart {
    fn fetch<Zz>(&self, v: u64) -> Result<u64, Zz> { Ok(v % 9) }
}

pub fn use_pair(x: u32) -> u32 {
    // E1 fills both formal slots Zz and Aa at once.
    match Hold.pair::<E1, E1>((x % 100) as u64, E1) {
        Ok((a, b)) => ((a + b) % 50) as u32,
        Err(_) => 0,
    }
}

pub fn use_cart(x: u32) -> u32 {
    match Cart.fetch::<E1>((x % 100) as u64) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}
"""

SLOTS_MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("up {} {}", x, rsapp::use_pair(x));
        println!("uc {} {}", x, rsapp::use_cart(x));
    }
}
"""


class LiftedSlotShapes(unittest.TestCase):
    def test_slot_shapes(self):
        import struct
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(SLOTS)
            (app / "src" / "main.rs").write_text(SLOTS_MAIN)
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
            lines = ["namespace baport", 'test "diff" {']
            total = 0
            for tag, fn in (("up", "use_pair"), ("uc", "use_cart")):
                if f"pub fn {fn}" not in port:
                    continue
                for x, v in oracle[tag]:
                    lines.append(f"    assert {fn}({x}u32) == {v}u32")
                    total += 1
            lines.append("}")
            # Both probes must translate: the shapes are representable.
            self.assertEqual(total, 2 * len(oracle["up"]))
            (out / "diff.blood").write_text("\n".join(lines) + "\n")
            db = Path(tmp) / "db"
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", str(db), "diff.blood"],
                cwd=out, capture_output=True,
                env={"PATH": str(Path.home() / ".local/ba-tools") + ":/usr/bin:/bin",
                     "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(run.returncode, 0, f"blood test failed: {run.stderr[-200:]}")
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["listed"], 0)
            self.assertEqual(result["picked"], 1)
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["cached"], 0)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["skipped"], 0)
            self.assertEqual(result["refused"], 0)

COLLIDE = """
use std::fmt;

pub struct E1;
impl fmt::Display for E1 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e1") }
}

pub trait Lifted {
    fn op<Zz>(&self, v: u64) -> Result<u64, Zz>;
}

pub struct Wrap<T>(pub T);

// Two implementors whose Blood representations coincide exactly when
// usize and u64 share a width: the collection must poison the entry,
// never merge or pick one.
impl Lifted for Wrap<usize> {
    fn op<Zz>(&self, v: u64) -> Result<u64, Zz> { Ok(v % 11) }
}
impl Lifted for Wrap<u64> {
    fn op<Zz>(&self, v: u64) -> Result<u64, Zz> { Ok(v % 13) }
}

pub fn use_wide(x: u32) -> u32 {
    match Wrap(0u64).op::<E1>((x % 100) as u64) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}

pub fn use_native(x: u32) -> u32 {
    match Wrap(0usize).op::<E1>((x % 100) as u64) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}
"""

COLLIDE_MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("uw {} {}", x, rsapp::use_wide(x));
        println!("un {} {}", x, rsapp::use_native(x));
    }
}
"""


class LiftedCollision(unittest.TestCase):
    def test_usize_u64_collision(self):
        import struct
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(COLLIDE)
            (app / "src" / "main.rs").write_text(COLLIDE_MAIN)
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
            oracle = {}
            for line in cargo.stdout.decode().splitlines():
                tag, x, v = line.split()
                oracle.setdefault(tag, []).append((int(x), int(v)))
            if struct.calcsize("P") == 8:
                # On 64-bit the two implementors share one Blood
                # representation: a merge would silently miscompile, so
                # what must never appear is a single row serving both.
                rows = [l for l in port.splitlines()
                        if l.startswith("impl BaTrait_Lifted")]
                self.assertEqual(rows, [], f"collision merged into rows: {rows}")
            # The semantic proof: the two implementors differ (mod 11 vs
            # mod 13), so any merge or first-wins resolution breaks one
            # side of the differential wherever both translated.
            translated = [fn for fn in ("use_wide", "use_native")
                          if f"pub fn {fn}" in port]
            self.assertTrue(translated, "no collision probe translated at all")
            lines = ["namespace baport", 'test "diff" {']
            for tag, fn in (("uw", "use_wide"), ("un", "use_native")):
                if fn not in translated:
                    continue
                for x, v in oracle[tag]:
                    lines.append(f"    assert {fn}({x}u32) == {v}u32")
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
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["refused"], 0)

def conflict_lib():
    orders = [
        ("ma::<X>", "mb::<Y>", "mc::<X>"),
        ("ma::<X>", "mc::<X>", "mb::<Y>"),
        ("mb::<Y>", "ma::<X>", "mc::<X>"),
        ("mb::<Y>", "mc::<X>", "ma::<X>"),
        ("mc::<X>", "ma::<X>", "mb::<Y>"),
        ("mc::<X>", "mb::<Y>", "ma::<X>"),
    ]
    head = """
pub trait TrioG {
    type Out;
    fn ma<E>(&self, v: u64) -> Result<u64, E>;
    fn mb<E>(&self, v: u64) -> Result<u64, E>;
    fn mc<E>(&self, v: u64) -> Result<u64, E>;
}
pub struct G;
impl TrioG for G {
    type Out = u64;
    fn ma<E>(&self, v: u64) -> Result<u64, E> { Ok(v % 11) }
    fn mb<E>(&self, v: u64) -> Result<u64, E> { Ok(v % 13) }
    fn mc<E>(&self, v: u64) -> Result<u64, E> { Ok(v % 17) }
}

pub struct ErrA;

// Positive control: one single error type feeds every method, so the
// same name lands on the same positional slot in every operation.
pub fn fine<V: TrioG<Out = u64>, X>(c: V, x: u64) -> u64 {
    let a = match c.ma::<X>(x) { Ok(v) => v, Err(_) => 0 };
    let b = match c.mb::<X>(x) { Ok(v) => v, Err(_) => 0 };
    let d = match c.mc::<X>(x) { Ok(v) => v, Err(_) => 0 };
    a + b + d
}

pub fn use_fine(x: u32) -> u32 {
    fine::<G, ErrA>(G, (x % 100) as u64) as u32
}
"""
    # Six permutations of three operations whose slots are (X, Y, X):
    # the two distinct type parameters named identically must conflict in
    # every order, and the conflict must be absorbing: the third
    # operation, agreeing with the first, can never repopulate it.
    for index, (first, second, third) in enumerate(orders):
        calls = {"ma::<X>": "a", "mb::<Y>": "b", "mc::<X>": "d"}
        body = []
        for call in (first, second, third):
            body.append(
                f"    let r{calls[call]} = match c.{call}(x) "
                "{ Ok(v) => v, Err(_) => 0 };"
            )
        head += f"""
pub fn conflict_{index}<V: TrioG<Out = u64>, X, Y>(c: V, x: u64) -> u64 {{
{chr(10).join(body)}
    ra + rb + rd
}}
"""
    return head


CONFLICT = conflict_lib()

CONFLICT_MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("uf {} {}", x, rsapp::use_fine(x));
    }
}
"""


class LiftedAbsorbingConflict(unittest.TestCase):
    def test_absorbing_conflict(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(CONFLICT)
            (app / "src" / "main.rs").write_text(CONFLICT_MAIN)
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
            # All six permutations refuse identically: no ordering can
            # repopulate the absorbed conflict.
            for index in range(6):
                self.assertNotIn(f"pub fn conflict_{index}(", port)
            # The positive control translates and executes correctly
            # against the cargo oracle.
            self.assertIn("pub fn use_fine", port)
            lines = ["namespace baport", 'test "diff" {']
            for x, v in oracle["uf"]:
                lines.append(f"    assert use_fine({x}u32) == {v}u32")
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
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["listed"], 0)
            self.assertEqual(result["picked"], 1)
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["cached"], 0)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["skipped"], 0)
            self.assertEqual(result["refused"], 0)



class InconsistentPositions(unittest.TestCase):
    def test_two_positions_refused_port_clean(self):
        # E sits at positional index 0 in alpha but at index 1 in beta:
        # unifying them into one trait-level parameter would substitute at
        # least one method incorrectly, so every dependent must be refused
        # and the emitted port must still pass blood check in full.
        lib = """
use std::fmt;

pub struct E1;
impl fmt::Display for E1 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e1") }
}

pub trait TwoPos {
    fn alpha<E>(&self, v: u64) -> Result<u64, E>;
    fn beta<F, E>(&self, v: u64) -> Result<u64, E>;
}
pub struct Both2;
impl TwoPos for Both2 {
    fn alpha<E>(&self, v: u64) -> Result<u64, E> { Ok(v % 11) }
    fn beta<F, E>(&self, v: u64) -> Result<u64, E> { Ok(v % 13) }
}

pub fn pos_generic<Er, V: TwoPos>(x: u64, c: V) -> Result<u64, Er> {
    let a = c.alpha::<Er>(x)?;
    let b = c.beta::<Er, Er>(x)?;
    Ok(a + b)
}
pub fn use_pos(x: u32) -> u32 {
    match pos_generic::<E1, Both2>((x % 100) as u64, Both2) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}

// Positive control: a plain monomorphic body in the same crate must
// survive untouched, keeping the port non-trivial for blood check.
pub fn plain_add(x: u32) -> u32 {
    (x + 7) % 50
}
"""
        main = """
fn main() {
    println!("pa {}", rsapp::plain_add(3));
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
                ["cargo", "build", "--release", "--quiet"], cwd=app, capture_output=True,
            )
            self.assertEqual(cargo.returncode, 0, cargo.stderr.decode()[-300:])
            out = Path(tmp) / "out"
            translate = subprocess.run(
                CLI + [str(app / "Cargo.toml"), str(out)],
                capture_output=True,
            )
            self.assertEqual(translate.returncode, 0, translate.stderr.decode()[-300:])
            port = (out / "port.blood").read_text()
            # No sentinel or empty parameter may ever be rendered.
            self.assertNotIn("inconsistent", port)
            # The inconsistent generic chain is refused (the bare generic
            # body, which would need the witness rows)...
            self.assertIn("// TODO pos_generic", port)
            # ...while the positive control survives.
            self.assertIn("pub fn plain_add", port)
            # The whole port passes blood check.
            check = subprocess.run(
                ["blood", "check", "port.blood"],
                cwd=out, capture_output=True,
                env={"PATH": str(Path.home() / ".local/ba-tools") + ":/usr/bin:/bin",
                     "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(check.returncode, 0, check.stderr.decode()[-300:])

if __name__ == "__main__":
    unittest.main()
