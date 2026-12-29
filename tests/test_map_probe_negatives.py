"""Negative limits for the Map witness architecture, pinned as executable
tests: the rejected blood shapes must keep failing the checker, and the
verified struct shape must keep passing. Probes live as literals here so
the suite never carries invalid .blood files."""
import os
import shutil
import subprocess
import tempfile
import unittest

BLOOD = shutil.which("blood")
HAVE_BLOOD = BLOOD is not None

ENV = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}

PACKAGE = 'Package {\n    name: "probe"\n    version: "0.1.0"\n    toolchain: "0.0.23"\n}\n'

PRELUDE = """pub trait BaTrait_std_iter_Iterator<Self_Item> {
    fn next(mut arg0: Self) -> Option<Self_Item>
}

pub trait BaTrait_ops_FnMut<A, B> {
    fn call(mut arg0: Self, move arg1: A) -> B
}

pub struct Ext_std__iter__Map<I, F> { iter: I, f: F }
"""

# impl target cannot be or contain a function type: bare lambdas can never
# implement the closure witness trait.
LAMBDA_IMPL_NEGATIVE = PRELUDE + """
impl BaTrait_ops_FnMut<u64, u64> for fn(u64) -> u64 {
    fn call(mut arg0: Self, move arg1: u64) -> u64 {
        arg0(arg1)
    }
}
"""

WRAPPER_IMPL_NEGATIVE = PRELUDE + """
pub struct BaFnWrap<F> { f: F }

impl<A, B> BaTrait_ops_FnMut<A, B> for BaFnWrap<fn(A) -> B> {
    fn call(mut arg0: Self, move arg1: A) -> B {
        arg0.f(arg1)
    }
}
"""

# An extracted function value cannot be called on an affine generic: the
# checker always treats the result as borrowing the argument.
FNVALUE_CALL_NEGATIVE = PRELUDE + """
pub struct BaMapKeyWrap<A, B> { f: fn(A) -> B }

impl<A, B> BaTrait_ops_FnMut<A, B> for BaMapKeyWrap<A, B> {
    fn call(mut arg0: Self, move arg1: A) -> B {
        let g: fn(A) -> B = move arg0.f
        g(arg1)
    }
}
"""


def check(source):
    root = tempfile.mkdtemp()
    try:
        with open(os.path.join(root, "package.blood"), "w") as fh:
            fh.write(PACKAGE)
        with open(os.path.join(root, "probe.blood"), "w") as fh:
            fh.write(source)
        return subprocess.run(
            [BLOOD, "check", "probe.blood"], cwd=root, env=ENV,
            capture_output=True, text=True, timeout=120,
        )
    finally:
        shutil.rmtree(root, ignore_errors=True)


@unittest.skipUnless(HAVE_BLOOD, "blood binary missing")
class TestMapProbeNegatives(unittest.TestCase):
    def test_lambda_impl_target_rejected(self):
        result = check(LAMBDA_IMPL_NEGATIVE)
        self.assertIn("function type", result.stdout + result.stderr)
        self.assertNotIn("ok: check", result.stdout)

    def test_wrapper_impl_target_rejected(self):
        result = check(WRAPPER_IMPL_NEGATIVE)
        self.assertIn("function type", result.stdout + result.stderr)
        self.assertNotIn("ok: check", result.stdout)

    def test_extracted_fnvalue_call_rejected(self):
        result = check(FNVALUE_CALL_NEGATIVE)
        output = result.stdout + result.stderr
        self.assertTrue(
            "view_escapes" in output or "function type" in output or "not_built_yet" in output,
            output,
        )
        self.assertNotIn("ok: check", result.stdout)

    def test_struct_shape_positive(self):
        source = open(os.path.join(os.path.dirname(__file__), "blood_probes", "map_witness_shape.blood")).read()
        result = check(source)
        self.assertIn("ok: check", result.stdout, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
