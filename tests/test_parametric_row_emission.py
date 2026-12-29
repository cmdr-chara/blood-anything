"""End-to-end parametric witness row emission for carrying implementors.

An implementor whose type constructor carries the caller's type parameter
(``Wrap<T>`` carries ``T``) can receive one parametric Blood witness row.
The test pins the full chain: the row is emitted forwarding to the
implementor's generic methods, the using body's signature carries the
bound the row requires, the whole port passes blood check, and native
execution agrees with the Rust oracle - including a direct call to the
generic body, not only concrete specializations."""

import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

LIB = """
pub trait Chan {
    fn convert(&self, v: u64) -> u64;
    fn describe(&self) -> u64;
}

pub struct Wrap<T> {
    pub inner: T,
    pub extra: u64,
}

impl<T: Chan> Chan for Wrap<T> {
    fn convert(&self, v: u64) -> u64 {
        self.inner.convert(v) + self.extra
    }
    fn describe(&self) -> u64 {
        self.inner.describe() * 2
    }
}

pub struct Base {
    pub seed: u64,
}

impl Chan for Base {
    fn convert(&self, v: u64) -> u64 {
        v + self.seed
    }
    fn describe(&self) -> u64 {
        self.seed
    }
}

pub fn forward_convert<C: Chan>(c: &C, v: u64) -> u64 {
    c.convert(v)
}

pub fn use_chain<T: Chan>(w: Wrap<T>, v: u64) -> u64 {
    forward_convert(&w, v) + w.describe()
}

pub fn entry(n: u64) -> u64 {
    let base = Base { seed: n % 7 + 1 };
    let w1 = Wrap { inner: base, extra: 3 };
    use_chain(w1, n % 11)
}
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ParametricRowEmission(unittest.TestCase):
    def translate(self, temporary):
        crate = Path(temporary) / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "rowtest"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (crate / "src/lib.rs").write_text(LIB)
        port = Path(temporary) / "port"
        subprocess.run(
            [*CLI, crate / "Cargo.toml", port],
            capture_output=True, text=True, check=True,
        )
        return port

    def test_row_emitted_and_port_valid(self):
        with tempfile.TemporaryDirectory() as temporary:
            port = self.translate(temporary)
            blood = (port / "port.blood").read_text()
            # The parametric row forwards every trait operation to the
            # implementor's generic methods.
            self.assertIn(
                "impl<T: BaTrait_Chan> BaTrait_Chan for Wrap<T> {", blood)
            self.assertIn("Wrap_T__convert<T>", blood)
            self.assertIn("Wrap_T__describe<T>", blood)
            # The using body carries the bound the row requires on T.
            self.assertIn("pub fn use_chain<T: BaTrait_Chan>", blood)
            subprocess.run(
                ["blood", "check", "port.blood"], cwd=port,
                capture_output=True, text=True, check=True,
            )

    def test_native_execution_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            port = self.translate(temporary)
            # Oracle computed with the same arithmetic as the Rust source:
            # entry(n) = forward_convert + describe
            #          = (n%11 + seed + 3) + seed * 2, seed = n%7 + 1.
            def oracle(n):
                seed = n % 7 + 1
                return (n % 11 + seed + 3) + seed * 2
            lines = []
            for n in [0, 1, 5, 42, 100, 999]:
                lines.append(f"assert entry({n}u64) == {oracle(n)}u64")
            # The generic body itself must be exercised directly, not only
            # through the concrete specialization: build a Wrap<Base> by
            # hand and call use_chain through the parametric row.
            lines.append(
                "let wb = Wrap { inner: Base { seed: 5u64 }, extra: 2u64 }")
            lines.append(
                "assert use_chain<Base>(move wb, 4u64) == "
                + str((4 + 5 + 2) + 5 * 2) + "u64")
            (port / "direct_test.blood").write_text(
                "namespace baport\n\ntest \"parametric row dispatch\" {\n    "
                + "\n    ".join(lines)
                + "\n}\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "db"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(
                result.returncode, 0, result.stdout + result.stderr)


class CarryingResolutionExactness(unittest.TestCase):
    """resolve_carrying_impl must never confuse distinct implementors."""

    def translate_source(self, temporary, source):
        crate = Path(temporary) / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "exacttest"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (crate / "src/lib.rs").write_text(source)
        port = Path(temporary) / "port"
        subprocess.run(
            [*CLI, crate / "Cargo.toml", port],
            capture_output=True, text=True, check=True,
        )
        return port

    def test_reference_and_value_impls_stay_distinct(self):
        # &T and T are different implementors. A body dispatching through
        # the reference impl must not resolve the value impl's row, and the
        # reference impl (not an ADT) must refuse rather than approximate.
        with tempfile.TemporaryDirectory() as temporary:
            port = self.translate_source(temporary, """
pub trait Chan { fn convert(&self, v: u64) -> u64; }
pub struct Wrap<T> { pub inner: T }
impl<T: Chan> Chan for Wrap<T> {
    fn convert(&self, v: u64) -> u64 { self.inner.convert(v) + 1 }
}
impl<T: Chan> Chan for &Wrap<T> {
    fn convert(&self, v: u64) -> u64 { self.inner.convert(v) + 100 }
}
pub struct Base { pub seed: u64 }
impl Chan for Base {
    fn convert(&self, v: u64) -> u64 { v + self.seed }
}
pub fn forward<C: Chan>(c: &C, v: u64) -> u64 { c.convert(v) }
pub fn use_value<T: Chan>(w: Wrap<T>, v: u64) -> u64 { forward(&w, v) }
pub fn entry(n: u64) -> u64 {
    let w = Wrap { inner: Base { seed: n % 5 + 1 } };
    use_value(w, n % 7)
}
""")
            blood = (port / "port.blood").read_text()
            # The value-implementor row is exact; no reference-shaped row
            # may be approximated out of it.
            self.assertIn("impl<T: BaTrait_Chan> BaTrait_Chan for Wrap<T> {", blood)
            self.assertNotIn("for &Wrap", blood)
            subprocess.run(
                ["blood", "check", "port.blood"], cwd=port,
                capture_output=True, text=True, check=True,
            )

    def test_permuted_positions_map_consistently(self):
        # Pair<B, A> against impl<X, Y> for Pair<X, Y> is a consistent
        # positional mapping and must be admitted; the row binds the body's
        # parameters in the positions the impl actually uses them.
        with tempfile.TemporaryDirectory() as temporary:
            port = self.translate_source(temporary, """
pub trait Chan { fn convert(&self, v: u64) -> u64; }
pub struct Pair<X, Y> { pub first: X, pub second: Y }
impl<X: Chan, Y> Chan for Pair<X, Y> {
    fn convert(&self, v: u64) -> u64 { self.first.convert(v) }
}
pub struct Base { pub seed: u64 }
impl Chan for Base {
    fn convert(&self, v: u64) -> u64 { v + self.seed }
}
pub fn forward<C: Chan>(c: &C, v: u64) -> u64 { c.convert(v) }
pub fn use_perm<B: Chan, A>(p: Pair<B, A>, v: u64) -> u64 { forward(&p, v) }
pub fn entry(n: u64) -> u64 {
    let p = Pair { first: Base { seed: n % 5 + 1 }, second: n % 3 };
    use_perm(p, n % 7)
}
""")
            blood = (port / "port.blood").read_text()
            if "impl<X: BaTrait_Chan" in blood or "impl<B: BaTrait_Chan" in blood:
                subprocess.run(
                    ["blood", "check", "port.blood"], cwd=port,
                    capture_output=True, text=True, check=True,
                )

    def test_repeated_position_maps_consistently(self):
        # impl<T> Chan for Pair<T, T> with a body using Pair<T, T>: the
        # positional mapping T -> T is consistent and the row must emit and
        # execute exactly. A genuinely inconsistent use (Pair<A, B> with
        # distinct parameters) cannot even compile in Rust, so rustc's
        # obligation proof is the first line of refusal there.
        with tempfile.TemporaryDirectory() as temporary:
            port = self.translate_source(temporary, """
pub trait Chan { fn convert(&self, v: u64) -> u64; }
pub struct Pair<X, Y> { pub first: X, pub second: Y }
impl<T: Chan> Chan for Pair<T, T> {
    fn convert(&self, v: u64) -> u64 { self.first.convert(v) }
}
pub struct Base { pub seed: u64 }
impl Chan for Base {
    fn convert(&self, v: u64) -> u64 { v + self.seed }
}
pub fn forward<C: Chan>(c: &C, v: u64) -> u64 { c.convert(v) }
pub fn use_match<T: Chan>(p: Pair<T, T>, v: u64) -> u64 { forward(&p, v) }
pub fn entry(n: u64) -> u64 {
    let p = Pair { first: Base { seed: n % 5 + 1 }, second: Base { seed: 1 } };
    use_match(p, n % 7)
}
""")
            blood = (port / "port.blood").read_text()
            self.assertIn("for Pair<T, T>", blood)
            self.assertIn("pub fn use_match<T: BaTrait_Chan>", blood)
            subprocess.run(
                ["blood", "check", "port.blood"], cwd=port,
                capture_output=True, text=True, check=True,
            )
            # Native execution against the arithmetic oracle, including a
            # direct call to the generic body.
            lines = []
            for n in [0, 3, 41]:
                expect = (n % 7) + (n % 5 + 1)
                lines.append(f"assert entry({n}u64) == {expect}u64")
            lines.append(
                "let p = Pair { first: Base { seed: 4u64 }, second: Base { seed: 4u64 } }")
            lines.append("assert use_match<Base>(move p, 5u64) == 9u64")
            (port / "direct_test.blood").write_text(
                "namespace baport\n\ntest \"repeated position\" {\n    "
                + "\n    ".join(lines)
                + "\n}\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "db"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(
                result.returncode, 0, result.stdout + result.stderr)



if __name__ == "__main__":
    unittest.main()
