"""Regression proof for the structural Fuse Iterator row with advance_by.

External MIR demand can add Iterator::advance_by to the trait inventory. The
Fuse row is all-or-nothing in Blood, so the structural implementation must
cover that operation without dropping every pre-existing use of Fuse.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_rev_nth_back import CHECKOUT, CLI, ITERTOOLS_WITNESS, blood_env, installed


def wheel_with_advance_by():
    return ITERTOOLS_WITNESS.replace(
        "impl BaTrait_std_iter_Iterator<u64> for Wheel {\n",
        """impl BaTrait_std_iter_Iterator<u64> for Wheel {
    fn advance_by(mut arg0: Self, arg1: u64) -> std.Result<(), u64> {
        let remaining = arg1
        while remaining > 0u64 {
            match BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(_) => remaining -= 1u64,
                .None => break,
            }
        }
        if remaining == 0u64 { .Ok(()) } else { .Err(remaining) }
    }
""",
        1,
    )


TEST = r'''
test "fuse advance_by direct generic" {
    let af = Ext_std__iter__Fuse<Wheel> { iter: .Some(Wheel { next: 0, end: 4, marks: 0 }) }
    assert BaTrait_std_iter_Iterator.advance_by(mut af, 2).is_ok()
    assert BaTrait_std_iter_Iterator.next(mut af) == Option<u64>.Some(2)
    assert BaTrait_std_iter_Iterator.advance_by(mut af, 5) == std.Result<(), u64>.Err(4)
    assert BaTrait_std_iter_Iterator.next(mut af) == Option<u64>.None
    let ag = Ext_std__iter__Fuse<Wheel> { iter: .Some(Wheel { next: 0, end: 2, marks: 0 }) }
    assert BaTrait_std_iter_Iterator.advance_by(mut ag, 5) == std.Result<(), u64>.Err(3)
    assert BaTrait_std_iter_Iterator.next(mut ag) == Option<u64>.None
}
'''


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").is_file(),
                     "requires Blood, pinned rustc and the itertools checkout")
class ItertoolsFuseAdvanceBy(unittest.TestCase):
    def test_fuse_row_survives_advance_by_demand(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            source = (port / "port.blood").read_text()
            self.assertIn("fn advance_by(mut arg0: Self, arg1: u64)", source)
            self.assertRegex(
                source,
                r"impl<[^>]*I: BaTrait_std_iter_Iterator<I_Item>[^>]*> BaTrait_std_iter_Iterator<I_Item> for Ext_std__iter__Fuse<I>",
            )
            test = port / "advance_test.blood"
            test.write_text("namespace baport\n" + wheel_with_advance_by() + TEST)
            env = blood_env()
            clang = Path.home() / "Android/Sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/clang-19"
            if clang.is_file():
                env.setdefault("BLOOD_CC", str(clang))
            check = subprocess.run(
                ["blood", "check", "advance_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", root / "db", "advance_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            result = json.loads(native.stdout.strip().splitlines()[-1])
            self.assertEqual(result["picked"], 1)
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["cached"], 0)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["refused"], 0)


if __name__ == "__main__":
    unittest.main()
