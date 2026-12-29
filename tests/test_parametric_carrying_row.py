"""Blood-level proof of the parametric witness row for implementors that
carry the method-level error parameter in their own type.

The deserializer type Ext_I128Deserializer<E> mentions E, so the row
`impl<E> BaTrait_Deserializer<E> for Ext_I128Deserializer<E>` is
expressible in Blood with no wrapper: the generic consumer dispatches
through the bound, the generic visit body constructs the implementor and
instantiates the chain, and the whole shape executes natively. This is
the exact row shape the translator must emit for the serde ValueVisitor
chain - the wrapper Wit/Tag is only for visitors, never needed here."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ENV = {
    **os.environ,
    "PATH": str(Path.home() / ".local/ba-tools")
    + ":"
    + os.environ.get("PATH", "/usr/bin:/bin"),
    "BLOOD_NO_VERDICT_CACHE": "1",
}

PACKAGE = """Package {
    name: "wtest"
    version: "0.1.0"
    toolchain: "0.0.23"
}
"""

PORT = """
pub trait BaTrait_Deserializer<Self_Error> {
    fn deserialize_any__NumberVisitor(move arg0: Self, move arg1: NumberVisitor) -> std.Result<u64, Self_Error>
}

pub struct NumberVisitor {}

pub trait BaTrait_Visitor<Val, E> {
    fn visit_i128(move this: Self, v: u64) -> std.Result<Val, E>
}

// The E-carrying implementor: the parametric row must be expressible.
pub struct Ext_I128Deserializer<E> {
    pub value: u64,
    pub marker: Tag<E>,
}
pub struct Tag<E> {}

// The implementor's own generic method body.
pub fn i128_deserialize_any<E>(move this: Ext_I128Deserializer<E>, move visitor: NumberVisitor) -> std.Result<u64, E> {
    // forwards to the visitor, dispatching through the concrete-visitor row
    numvisitor_visit_i128<E>(move visitor, this.value)
}

pub fn numvisitor_visit_i128<E>(move this: NumberVisitor, v: u64) -> std.Result<u64, E> {
    std.Result.Ok(v)
}

// The parametric row: implementor carries E, so Blood must accept it.
impl<E> BaTrait_Deserializer<E> for Ext_I128Deserializer<E> {
    fn deserialize_any__NumberVisitor(move arg0: Self, move arg1: NumberVisitor) -> std.Result<u64, E> {
        i128_deserialize_any<E>(move arg0, move arg1)
    }
}

// The generic consumer: Number::deserialize shape.
pub fn number_deserialize<D_Error, D: BaTrait_Deserializer<D_Error>>(move deserializer: D) -> std.Result<u64, D_Error> {
    match BaTrait_Deserializer.deserialize_any__NumberVisitor<D>(move deserializer, move NumberVisitor {}) {
        .Ok(v) => std.Result.Ok(v),
        .Err(e) => std.Result.Err(e),
    }
}

// The generic visit body: constructs the implementor and forwards.
pub fn value_visit_i128<E>(v: u64) -> std.Result<u64, E> {
    let de = Ext_I128Deserializer<E> { value: v, marker: Tag {} }
    number_deserialize<E, Ext_I128Deserializer<E>>(move de)
}

pub struct MyErr {}
pub fn use_chain(x: u64) -> u64 {
    match value_visit_i128<MyErr>(x) {
        .Ok(v) => v,
        .Err(_) => 0u64,
    }
}

"""

DIFF = """namespace wtest
test "chain" {
    assert use_chain(42u64) == 42u64
    assert use_chain(0u64) == 0u64
    assert use_chain(18446744073709551615u64) == 18446744073709551615u64
}
"""


class ParametricCarryingRow(unittest.TestCase):
    def test_chain_executes(self):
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


if __name__ == "__main__":
    unittest.main()
