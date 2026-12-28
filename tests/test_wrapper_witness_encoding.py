"""Blood-level proof of the wrapper witness encoding for parametric
error types.

The bare visitor cannot carry the method-level error parameter E, so a
witness row parametric in E is inexpressible for it. The encoding verified
here - the foundation of the lifted-witness translation - wraps the
visitor in Wit<V, E> whose type mentions E through a zero-sized Tag<E>
that is constructible without any E value. Per-visitor rows then forward
to each visitor's own method: the test proves the dispatch never merges
distinct visitors (sum vs product) and the whole chain executes natively."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path

ENV = {
    "PATH": str(Path.home() / ".local/ba-tools") + ":/usr/bin:/bin",
    "BLOOD_NO_VERDICT_CACHE": "1",
}

PORT = """
pub trait VisTrait<Val, E> {
    fn visit_i128(move this: Self, hi: u64, lo: u64) -> std.Result<Val, E>
}

pub struct NumVisitor {}
pub struct StrVisitor {}

pub fn num_visit_i128<E>(move this: NumVisitor, hi: u64, lo: u64) -> std.Result<u64, E> {
    std.Result.Ok(hi + lo)
}
pub fn str_visit_i128<E>(move this: StrVisitor, hi: u64, lo: u64) -> std.Result<u64, E> {
    std.Result.Ok(hi * lo)
}

pub struct Tag<E> {}

pub struct Wit<V, E> {
    pub inner: V,
    pub tag: Tag<E>,
}

impl<E> VisTrait<u64, E> for Wit<NumVisitor, E> {
    fn visit_i128(move this: Self, hi: u64, lo: u64) -> std.Result<u64, E> {
        num_visit_i128<E>(move this.inner, hi, lo)
    }
}
impl<E> VisTrait<u64, E> for Wit<StrVisitor, E> {
    fn visit_i128(move this: Self, hi: u64, lo: u64) -> std.Result<u64, E> {
        str_visit_i128<E>(move this.inner, hi, lo)
    }
}

pub fn deserialize_any<E, V: VisTrait<u64, E>>(move visitor: V) -> std.Result<u64, E> {
    VisTrait.visit_i128(move visitor, 3u64, 4u64)
}

pub struct MyErr {}

pub fn use_num(x: u64) -> u64 {
    let w = Wit<NumVisitor, MyErr> { inner: NumVisitor {}, tag: Tag {} }
    match deserialize_any<MyErr, Wit<NumVisitor, MyErr>>(move w) {
        .Ok(v) => v,
        .Err(_) => 0u64,
    }
}
pub fn use_str(x: u64) -> u64 {
    let w = Wit<StrVisitor, MyErr> { inner: StrVisitor {}, tag: Tag {} }
    match deserialize_any<MyErr, Wit<StrVisitor, MyErr>>(move w) {
        .Ok(v) => v,
        .Err(_) => 0u64,
    }
}
"""

PACKAGE = """Package {
    name: "wtest"
    version: "0.1.0"
    toolchain: "0.0.23"
}
"""

DIFF = """namespace wtest
test "chain" {
    assert use_num(0u64) == 7u64
    assert use_str(0u64) == 12u64
}
"""


class WrapperWitnessEncoding(unittest.TestCase):
    def test_per_visitor_rows_execute(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "package.blood").write_text(PACKAGE)
            (root / "port.blood").write_text(PORT)
            (root / "diff.blood").write_text(DIFF)
            check = subprocess.run(
                ["blood", "check", "port.blood"], cwd=root, capture_output=True, env=ENV,
            )
            self.assertEqual(check.returncode, 0, check.stderr.decode()[-300:])
            db = root / "db"
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", str(db), "diff.blood"],
                cwd=root, capture_output=True, env=ENV,
            )
            self.assertEqual(run.returncode, 0, run.stderr.decode()[-300:])
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["listed"], 0)
            self.assertEqual(result["picked"], 1)
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["cached"], 0)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["skipped"], 0)
            self.assertEqual(result["refused"], 0)

    def test_unbound_parametric_row_refused(self):
        # The bare visitor row parametric in E must stay inexpressible:
        # blood rejects it because the implementor does not carry E. This
        # pin is the reason the wrapper exists at all.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "package.blood").write_text(PACKAGE)
            # Blood accepts the bare row at declaration time; the refusal
            # fires exactly where the instantiation would need it.
            (root / "bad.blood").write_text("""
pub trait VisTrait<Val, E> {
    fn visit_i128(move this: Self, hi: u64, lo: u64) -> std.Result<Val, E>
}
pub struct NumVisitor {}
impl<E> VisTrait<u64, E> for NumVisitor {
    fn visit_i128(move this: Self, hi: u64, lo: u64) -> std.Result<u64, E> {
        std.Result.Ok(hi + lo)
    }
}
pub fn deserialize_any<E, V: VisTrait<u64, E>>(move visitor: V) -> std.Result<u64, E> {
    VisTrait.visit_i128(move visitor, 3u64, 4u64)
}
pub struct MyErr {}
pub fn use_num(x: u64) -> u64 {
    match deserialize_any<MyErr, NumVisitor>(move NumVisitor {}) {
        .Ok(v) => v,
        .Err(_) => 0u64,
    }
}
""")
            check = subprocess.run(
                ["blood", "check", "bad.blood"], cwd=root, capture_output=True, env=ENV,
            )
            self.assertNotEqual(check.returncode, 0, "unbound row unexpectedly accepted")
            self.assertIn(
                "unbound_impl_param", check.stderr.decode() + check.stdout.decode()
            )


if __name__ == "__main__":
    unittest.main()
