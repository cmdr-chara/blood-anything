"""Cross-type PartialEq<T> witness dispatch on projection receivers.

Rust models `I::Item: PartialEq<T>` as an instantiation of the
parameterized trait distinct from the same-type one. The witness keeps
the type parameter so the cross-type operation dispatches to the impl
rustc selected; the reference blanket impl is transparent because its
only behavior is delegating to the pointee comparison.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
).group(1)


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


CROSS = r"""
use std::collections::VecDeque;

#[derive(Clone, Copy)]
pub struct Price(pub u64);

// Non-symmetric: only Price: PartialEq<u64> exists, never the reverse.
// The shifted semantics make direction confusion observable.
impl PartialEq<u64> for Price {
    fn eq(&self, other: &u64) -> bool {
        self.0 + 1 == *other
    }
}

#[derive(Clone, Copy)]
pub struct Wheel {
    pub index: u64,
    pub end: u64,
}

impl Iterator for Wheel {
    type Item = Price;
    fn next(&mut self) -> Option<Price> {
        if self.index < self.end {
            let v = Price(self.index * 10);
            self.index += 1;
            Some(v)
        } else {
            None
        }
    }
}

pub struct Pk<I: Iterator> {
    pub iter: I,
    pub buf: VecDeque<I::Item>,
}

impl<I: Iterator> Pk<I> {
    pub fn next_item(&mut self) -> Option<I::Item> {
        self.buf.pop_front().or_else(|| self.iter.next())
    }

    pub fn next_if<G: FnOnce(&I::Item) -> bool>(&mut self, func: G) -> Option<I::Item> {
        match self.next_item() {
            Some(item) if func(&item) => Some(item),
            Some(item) => {
                self.buf.push_front(item);
                None
            }
            _ => None,
        }
    }

    pub fn next_if_eq<T>(&mut self, expected: &T) -> Option<I::Item>
    where
        T: ?Sized,
        I::Item: PartialEq<T>,
    {
        self.next_if(|next| next == expected)
    }
}

pub fn drive() -> u64 {
    let mut p = Pk { iter: Wheel { index: 0, end: 3 }, buf: VecDeque::new() };
    let mut s = 0u64;
    let e1 = 1u64;
    if let Some(v) = p.next_if_eq(&e1) { s = s * 100 + v.0 + 50 } else { s = s * 100 + 99 }
    let e2 = 10u64;
    if let Some(v) = p.next_if_eq(&e2) { s = s * 100 + v.0 + 50 } else { s = s * 100 + 99 }
    let e3 = 11u64;
    if let Some(v) = p.next_if_eq(&e3) { s = s * 100 + v.0 + 50 } else { s = s * 100 + 99 }
    s
}
"""

ORACLE_MAIN = r"""
fn main() {
    println!("{}", drive());
}
"""


class CrossTypePartialEq(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-cross-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / f"{name}.rs"
        src.write_text(source)
        out = tmp / "port"
        result = subprocess.run(
            CLI + [str(src), str(out)],
            capture_output=True,
            text=True,
            env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-2000:])
        return out

    def rust_oracle(self, source, tail):
        tmp = Path(tempfile.mkdtemp(prefix="ba-cross-oracle-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / "oracle.rs"
        src.write_text(source + tail)
        binary = tmp / "oracle"
        build = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", str(src), "-o", str(binary)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-1500:])
        run = subprocess.run([str(binary)], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        return run.stdout

    def compare(self, port, source, count):
        test = port / "cross_test.blood"
        test.write_text("namespace baport\n" + source)
        env = blood_env()
        checked = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, text=True, env=env,
        )
        report = json.loads(checked)
        self.assertTrue(report["ok"])
        self.assertEqual(report["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )

    def test_cross_type_concrete_oracle(self):
        oracle = self.rust_oracle(CROSS, ORACLE_MAIN).strip()
        self.assertEqual(oracle, "509960")
        out = self.translate(CROSS)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Pk::<I>::next_if_eq"]["todo"])
        self.assertIsNone(items["Pk::<I>::next_if"]["todo"])
        self.assertIsNone(items["<Price as std::cmp::PartialEq<u64>>::eq"]["todo"])
        self.assertIsNone(items["drive"]["todo"])
        port = (out / "port.blood").read_text()
        self.assertIn("pub trait BaTrait_std_cmp_PartialEq<Rhs>", port)
        self.assertIn("I_Item: BaTrait_std_cmp_PartialEq<T>", port)
        self.compare(
            out,
            """
test "drive oracle" {
    assert drive() == 509960u64
}
""",
            1,
        )

    def test_generic_direct_with_handwritten_witness(self):
        out = self.translate(CROSS)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Pk::<I>::next_if_eq"]["todo"])
        # The direction is observable: the shifted non-symmetric impl only
        # exists as Price: PartialEq<u64>, never the reverse.
        self.compare(
            out,
            """
impl BaTrait_std_cmp_PartialEq<u64> for Price {
    fn eq_Rhs(arg0: Price, arg1: u64) -> bool { Price_eq(arg0, arg1) }
}

test "generic hit" {
    let p = Pk<Wheel, Price> { iter: Wheel { index: 0, end: 3 }, buf: [] }
    let r = Pk_I__next_if_eq<Price, Wheel, u64>(mut p, 1u64)
    assert match r { .Some(v) => v.field0, .None => 99u64 } == 0u64
}

test "generic miss then preserved" {
    let p = Pk<Wheel, Price> { iter: Wheel { index: 0, end: 3 }, buf: [] }
    let r0 = Pk_I__next_if_eq<Price, Wheel, u64>(mut p, 1u64)
    assert match r0 { .Some(v) => v.field0, .None => 99u64 } == 0u64
    let r1 = Pk_I__next_if_eq<Price, Wheel, u64>(mut p, 10u64)
    assert match r1 { .Some(v) => v.field0 + 50u64, .None => 99u64 } == 99u64
    let r2 = Pk_I__next_if_eq<Price, Wheel, u64>(mut p, 11u64)
    assert match r2 { .Some(v) => v.field0 + 50u64, .None => 99u64 } == 60u64
}
""",
            2,
        )

    def test_adversarial_distinct_reference_impls_blocked(self):
        # rustc oracle: dispatching to PartialEq<&u64> (always false) means
        # nothing is ever consumed, so both polls miss.
        oracle = self.rust_oracle(ADVERSARIAL, ADVERSARIAL_MAIN).strip()
        self.assertEqual(oracle, "9999")
        out = self.translate(ADVERSARIAL)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        # With two distinct concrete instantiations of PartialEq on the
        # same implementor, the crate-wide multi-instance gate disables
        # the parameter encoding and the generic is conservatively
        # refused: a wrong dispatch to the opposite impl would be a
        # soundness bug, so blocking is the required outcome here.
        self.assertIsNotNone(items["Pk::<I>::next_if_eq"]["todo"])


ADVERSARIAL = r"""
use std::collections::VecDeque;

#[derive(Clone, Copy)]
pub struct Price(pub u64);

// Opposite outcomes on purpose: the bare comparison always succeeds,
// the reference comparison always fails. The shared-reference blanket
// impl peels exactly one layer from both sides in lockstep, so the two
// instantiations are distinct and a mixup would be observable.
impl PartialEq<u64> for Price {
    fn eq(&self, _other: &u64) -> bool { true }
}
impl PartialEq<&u64> for Price {
    fn eq(&self, _other: &&u64) -> bool { false }
}

#[derive(Clone, Copy)]
pub struct Wheel {
    pub index: u64,
    pub end: u64,
}

impl Iterator for Wheel {
    type Item = Price;
    fn next(&mut self) -> Option<Price> {
        if self.index < self.end {
            let v = Price(self.index * 10);
            self.index += 1;
            Some(v)
        } else {
            None
        }
    }
}

pub struct Pk<I: Iterator> {
    pub iter: I,
    pub buf: VecDeque<I::Item>,
}

impl<I: Iterator> Pk<I> {
    pub fn next_item(&mut self) -> Option<I::Item> {
        self.buf.pop_front().or_else(|| self.iter.next())
    }

    pub fn next_if<G: FnOnce(&I::Item) -> bool>(&mut self, func: G) -> Option<I::Item> {
        match self.next_item() {
            Some(item) if func(&item) => Some(item),
            Some(item) => {
                self.buf.push_front(item);
                None
            }
            _ => None,
        }
    }

    pub fn next_if_eq<T>(&mut self, expected: &T) -> Option<I::Item>
    where
        T: ?Sized,
        I::Item: PartialEq<T>,
    {
        self.next_if(|next| next == expected)
    }
}

pub fn drive() -> u64 {
    let target: u64 = 5;
    let mut p = Pk { iter: Wheel { index: 0, end: 2 }, buf: VecDeque::new() };
    let mut s = 0u64;
    // T = &u64: the correct dispatch is PartialEq<&u64>, which always
    // fails. Nothing is consumed; the buffered item survives both polls.
    for _ in 0..2 {
        match p.next_if_eq(&&target) {
            Some(v) => s = s * 100 + v.0 + 50,
            None => s = s * 100 + 99,
        }
    }
    s
}
"""

ADVERSARIAL_MAIN = r"""
fn main() { println!("{}", drive()); }
"""

if __name__ == "__main__":
    unittest.main()
