"""End-to-end differential for method-level lifted witness parameters on
real serde 1.0.219: two visitors (i128 override, u128), two error types,
the direct generic call with the visitor as a type parameter and two
levels of callers above it. The oracle is the cargo-compiled crate;
every blood counter is checked exactly."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]

LIB = """use serde::de::value::I128Deserializer;
use serde::de::{Deserializer, Error as DeError, Visitor};
use std::fmt;

pub struct NumError;
impl core::fmt::Debug for NumError {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str("num")
    }
}
impl fmt::Display for NumError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("num")
    }
}
impl DeError for NumError {
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        NumError
    }
}

struct NumVisitor;
impl<'de> Visitor<'de> for NumVisitor {
    type Value = u64;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a number")
    }
    fn visit_i128<E>(self, v: i128) -> Result<u64, E> {
        Ok((v as u64) % 97)
    }
}

pub fn probe(x: u32) -> u32 {
    let de = I128Deserializer::<NumError>::new((x % 100) as i128);
    match de.deserialize_any(NumVisitor) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}

// Exact serde_json shape: the error type stays parametric.
pub fn generic_visit<E: DeError>(x: i128) -> Result<u64, E> {
    let de = I128Deserializer::<E>::new(x);
    match de.deserialize_any(NumVisitor) {
        Ok(v) => Ok(v),
        Err(e) => Err(e),
    }
}

pub fn probe_generic(x: u32) -> u32 {
    match generic_visit::<NumError>((x % 100) as i128) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}

// The full serde_json body shape: Deserialize::deserialize static dispatch
// plus Result::map.
pub struct Num(pub u64);

impl<'de> serde::Deserialize<'de> for Num {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Num, D::Error> {
        let v = deserializer.deserialize_any(NumVisitor)?;
        Ok(Num(v))
    }
}

pub fn full_visit<E: DeError>(x: i128) -> Result<u64, E> {
    let de = I128Deserializer::<E>::new(x);
    <Num as serde::Deserialize>::deserialize(de).map(|n| n.0)
}

pub fn probe_full(x: u32) -> u32 {
    match full_visit::<NumError>((x % 100) as i128) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}


pub struct NumError2;
impl core::fmt::Debug for NumError2 {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str("num2")
    }
}
impl fmt::Display for NumError2 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("num2")
    }
}
impl DeError for NumError2 {
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        NumError2
    }
}

pub fn probe_full2(x: u32) -> u32 {
    match full_visit::<NumError2>((x % 100) as i128) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}

use serde::de::value::U128Deserializer;

struct NumVisitorU;
impl<'de> Visitor<'de> for NumVisitorU {
    type Value = u64;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a number")
    }
    fn visit_u128<E>(self, v: u128) -> Result<u64, E> {
        Ok((v as u64) % 89)
    }
}

pub fn probe_u(x: u32) -> u32 {
    let de = U128Deserializer::<NumError>::new((x % 100) as u128);
    match de.deserialize_any(NumVisitorU) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}

// Direct generic call shape: the visitor arrives as a type parameter, so
// the witness bound is carried through the whole chain.
pub fn parametric_visit<'de, E, V>(x: i128, visitor: V) -> Result<u64, E>
where
    E: DeError,
    V: Visitor<'de, Value = u64>,
{
    let de = I128Deserializer::<E>::new(x);
    de.deserialize_any(visitor)
}

pub fn probe_parametric(x: u32) -> u32 {
    match parametric_visit::<NumError, NumVisitor>((x % 100) as i128, NumVisitor) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}

// The integer deserializers forward deserialize_str and deserialize_map
// to deserialize_any. With a visitor implementing the matching visit
// method the value round-trips through the forwarding chain; the default
// method fallback of the visitor trait is a separate documented wall.
pub fn probe_str_branch(x: u32) -> u32 {
    let de = I128Deserializer::<NumError>::new((x % 100) as i128);
    match de.deserialize_str(NumVisitor) {
        Ok(v) => (v % 50) as u32 + 100,
        Err(_) => 7,
    }
}

struct MapVisitor;
impl<'de> Visitor<'de> for MapVisitor {
    type Value = u64;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a map")
    }
    fn visit_i128<E>(self, v: i128) -> Result<u64, E> {
        Ok((v as u64) % 61)
    }
    fn visit_u128<E>(self, v: u128) -> Result<u64, E> {
        Ok((v as u64) % 61)
    }
}

pub fn probe_map_branch(x: u32) -> u32 {
    let de = U128Deserializer::<NumError>::new((x % 100) as u128);
    match de.deserialize_map(MapVisitor) {
        Ok(v) => (v % 50) as u32 + 100,
        Err(_) => 9,
    }
}

// Two levels of callers above the direct generic call.
pub fn caller_mid(x: u32) -> u32 {
    probe_parametric(x) + 1
}

pub fn caller_top(x: u32) -> u32 {
    caller_mid(x) + 2
}
"""
MAIN = """fn main() {
    for x in [0u32, 1, 3, 5, 7, 50, 99, 100, 150, 255, 1000, 65535, 4294967295] {
        println!("pf {} {}", x, rsapp::probe_full(x));
        println!("pf2 {} {}", x, rsapp::probe_full2(x));
        println!("pp {} {}", x, rsapp::probe_parametric(x));
        println!("cm {} {}", x, rsapp::caller_mid(x));
        println!("ct {} {}", x, rsapp::caller_top(x));
        println!("pu {} {}", x, rsapp::probe_u(x));
        println!("p {} {}", x, rsapp::probe(x));
        println!("pg {} {}", x, rsapp::probe_generic(x));
        println!("psb {} {}", x, rsapp::probe_str_branch(x));
        println!("pmb {} {}", x, rsapp::probe_map_branch(x));
    }
}
"""

PROBES = {
    "pf": "probe_full",
    "pf2": "probe_full2",
    "pp": "probe_parametric",
    "cm": "caller_mid",
    "ct": "caller_top",
    "pu": "probe_u",
    "p": "probe",
    "pg": "probe_generic",
    "psb": "probe_str_branch",
    "pmb": "probe_map_branch",
}


class SerdeLiftedVisitor(unittest.TestCase):
    def test_differential(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
                "\n[dependencies]\n"
                'serde = { version = "1.0.219", default-features = false }\n'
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
            self.assertEqual(sorted(oracle), sorted(PROBES))
            out = Path(tmp) / "out"
            translate = subprocess.run(
                CLI + [str(app / "Cargo.toml"), str(out)],
                capture_output=True,
            )
            self.assertEqual(translate.returncode, 0, translate.stderr.decode()[-300:])
            port = (out / "port.blood").read_text()
            # Every probe translates, including the direct generic call and
            # both caller levels; the concrete-in-concrete shape is refused.
            for fn in PROBES.values():
                self.assertIn(f"pub fn {fn}(", port)
            self.assertIn("TODO generic_visit", port)
            # The synthetic trait carries the lifted error parameter and the
            # propagated caller bound completes it positionally.
            self.assertIn("pub trait BaTrait_serde_de_Visitor<Self_Value, E>", port)
            lines = ["namespace baport", 'test "diff" {']
            total = 0
            for tag, fn in PROBES.items():
                for x, v in oracle[tag]:
                    lines.append(f"    assert {fn}({x}u32) == {v}u32")
                    total += 1
            lines.append("}")
            self.assertEqual(total, 130)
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


if __name__ == "__main__":
    unittest.main()
