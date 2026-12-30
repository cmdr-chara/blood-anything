"""Composition of representable local unsafe functions."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r"""
pub unsafe fn unsafe_identity<T>(x: T) -> T { x }

pub unsafe fn unsafe_generic_wrap<T>(x: T) -> T {
    unsafe { unsafe_identity(x) }
}

pub struct Scale(u64);

impl Scale {
    unsafe fn scaled_inner(&self, x: u64) -> u64 {
        x.wrapping_mul(self.0).wrapping_add(1)
    }

    pub unsafe fn scaled_outer(&self, x: u64) -> u64 {
        unsafe { self.scaled_inner(x).wrapping_add(3) }
    }
}

pub fn caller(x: u64) -> u64 {
    let scale = Scale(5);
    unsafe { unsafe_generic_wrap(x).wrapping_add(scale.scaled_outer(x)) }
}

pub trait Source {
    unsafe fn required() -> u64;
}

pub unsafe fn missing_body<T: Source>() -> u64 {
    unsafe { T::required() }
}

pub unsafe fn recursive_a(x: u64) -> u64 {
    if x == 0 { 0 } else { unsafe { recursive_b(x - 1) } }
}

pub unsafe fn recursive_b(x: u64) -> u64 {
    if x == 0 { 1 } else { unsafe { recursive_a(x - 1) } }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UnsafeComposition(unittest.TestCase):
    def test_local_unsafe_composition(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "unsafe_composition.rs"
            source.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            items = {
                item["name"]: item
                for item in json.loads((port / "translation.json").read_text())["functions"]
            }
            for name in [
                "unsafe_identity",
                "unsafe_generic_wrap",
                "Scale_scaled_inner",
                "Scale_scaled_outer",
                "caller",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["missing_body"]["todo"], "unsafe or variadic function")
            self.assertEqual(items["recursive_a"]["todo"], "unsafe or variadic function")
            self.assertEqual(items["recursive_b"]["todo"], "unsafe or variadic function")

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r"""
fn main() {
    for x in [0u64, 1, 7, u64::MAX] {
        println!("{} {} {} {}", x, unsafe { unsafe_generic_wrap(x) }, unsafe { Scale(5).scaled_outer(x) }, caller(x));
    }
}
""")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()
            lines = ['namespace baport', 'test "local unsafe composition" {']
            for row in rows:
                x, wrapped, scaled, called = row.split()
                lines.extend([
                    f"    assert unsafe_generic_wrap<u64>({x}u64) == {wrapped}u64",
                    f"    assert unsafe_generic_wrap__u64({x}u64) == {wrapped}u64",
                    f"    assert Scale_scaled_outer(Scale {{ field0: 5u64 }}, {x}u64) == {scaled}u64",
                    f"    assert caller({x}u64) == {called}u64",
                ])
            lines.append("}")
            (port / "composition_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "composition_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
