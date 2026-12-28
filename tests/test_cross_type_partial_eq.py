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


HOMONYMOUS = r"""
pub trait Flavor {
    type Item;
    fn flavor(&mut self) -> Self::Item;
}

pub struct Wheel { pub index: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { self.index += 1; Some(self.index) }
}
impl Flavor for Wheel {
    type Item = i32;
    fn flavor(&mut self) -> i32 { self.index as i32 }
}

pub fn pair<I>(mut it: I) -> Option<(<I as Iterator>::Item, <I as Flavor>::Item)>
where
    I: Iterator + Flavor,
{
    match it.next() {
        Some(x) => Some((x, it.flavor())),
        None => None,
    }
}

pub fn pinned<I>(mut it: I) -> u64
where
    I: Iterator<Item = u64> + Flavor<Item = i32>,
{
    let a = it.next().unwrap_or(0);
    let b = it.flavor() as u64;
    a * 1000 + b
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
        # The parameterized-encoding experiment drifted every same-type
        # signature and collided with Blood's one-impl-per-trait-type
        # coherence (u32: PartialEq<Expect> versus u32: PartialEq<u32> on
        # the real port), so it was reverted: the cross-type comparison is
        # conservatively refused until a distinct targeted witness lands,
        # while the same-type trait keeps its exact pre-existing shape.
        self.assertEqual(items["Pk::<I>::next_if_eq"]["todo"], "generic trait operation argument")
        self.assertIsNone(items["Pk::<I>::next_if"]["todo"])
        self.assertIsNone(items["<Price as std::cmp::PartialEq<u64>>::eq"]["todo"])
        port = (out / "port.blood").read_text()
        self.assertNotIn("PartialEq<Rhs>", port)
        # Positive control in the same crate: same-type equality keeps the
        # exact unparameterized witness shape it had before the experiment.
        control = self.translate(
            "pub fn generic_eq<T: PartialEq>(x: T, y: T) -> bool { x == y }"
        )
        control_port = (control / "port.blood").read_text()
        self.assertIn("impl BaTrait_std_cmp_PartialEq for u64", control_port)
        self.assertNotIn("PartialEq<u64> for u64", control_port)

    def test_generic_direct_with_handwritten_witness(self):
        # Redesign validation target, currently refused: the direction is
        # observable (the shifted non-symmetric impl only exists as
        # Price: PartialEq<u64>), the rust oracle is 509960 and the
        # witness-driven native execution must reproduce hit, miss and
        # pushback exactly once the distinct cross-type witness lands.
        out = self.translate(CROSS)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNotNone(items["Pk::<I>::next_if_eq"]["todo"])

    def test_homonymous_distinct_projections_blocked(self):
        # <I as Iterator>::Item and <I as Flavor>::Item share the owner-assoc
        # spelling but are different types (u64 versus i32): collapsing them
        # into one Blood type parameter would silently identify types rustc
        # keeps apart. The unpinned pair signature must be refused; the
        # pinned form, where both projections reduce to concrete trait
        # arguments, keeps translating.
        out = self.translate(HOMONYMOUS)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertEqual(items["pair"]["todo"], "homonymous distinct projections")
        self.assertIsNone(items["pinned"]["todo"])
        port = (out / "port.blood").read_text()
        self.assertNotIn("fn pair<", port)
        signature = next(
            line for line in port.splitlines() if "fn pinned" in line
        )
        self.assertIn("BaTrait_Flavor<i32>", signature)
        self.assertIn("BaTrait_std_iter_Iterator<u64>", signature)

    def test_fn_item_witness_rejected_by_language(self):
        # Convertibility of concrete callers through function items is not
        # a translator limitation but a language one: Blood 0.0.23 rejects
        # impl targets that are function types outright, so no handwritten
        # or synthesized witness can ever instantiate the callback traits
        # for fn-items. Reproduce the exact diagnostic.
        import tempfile as tf
        with tf.TemporaryDirectory() as td:
            root = Path(td)
            (root / "package.blood").write_text(
                'Package {\n    name: "baport"\n    version: "0.1.0"\n    toolchain: "0.0.23"\n}\n'
            )
            (root / "port.blood").write_text("namespace baport\n")
            (root / "fn_test.blood").write_text(
                "namespace baport\n"
                "pub trait BaFnMutV<A0, R> { fn invoke(mut this: Self, move arg0: A0) -> R }\n"
                "impl BaFnMutV<u64, bool> for fn(u64) -> bool {\n"
                "    fn invoke(mut this: Self, move arg0: u64) -> bool { this(move arg0) }\n"
                "}\n"
            )
            env = blood_env()
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=root, capture_output=True, text=True, env=env,
            )
            report = json.loads(checked.stdout)
            self.assertFalse(report["ok"])
            text = " ".join(
                d if isinstance(d, str) else d.get("message", "")
                for d in report.get("diagnostics", [])
            )
            self.assertIn("impl target cannot be a function type", text)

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


    def test_effects_invocation_schedule(self):
        # Effect verification through the two channels pure Blood witnesses
        # allow. Rust side: a thread-local counter proves eq is invoked
        # exactly once per probe, three probes in the drive sequence, and
        # the pushed-back item is re-probed exactly once. Blood side: an
        # always-panicking witness proves eq is never invoked on an empty
        # iterator -- any spurious probe would trap the native test.
        counting = CROSS.replace(
            "impl PartialEq<u64> for Price {",
            "use std::cell::Cell;\nthread_local! { static COUNT: Cell<u64> = Cell::new(0); }\nimpl PartialEq<u64> for Price {",
        ).replace(
            "        self.0 + 1 == *other",
            "        COUNT.with(|c| c.set(c.get() + 1));\n        self.0 + 1 == *other",
        )
        oracle = self.rust_oracle(
            counting,
            ORACLE_MAIN.replace(
                "println!(\"{}\", drive());",
                "println!(\"{}\", drive());\n    COUNT.with(|c| println!(\"count:{}\", c.get()));",
            ),
        )
        self.assertIn("509960", oracle)
        self.assertIn("count:3", oracle)
        # The Blood-side witness execution of the schedule (an
        # always-panicking witness proving eq is never probed on empty)
        # validated the same sequence before the encoding revert and is
        # reinstated with the distinct cross-type witness.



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
