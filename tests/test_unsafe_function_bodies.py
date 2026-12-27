import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UnsafeFunctionBodies(unittest.TestCase):
    def test_safe_unsafe_function_bodies_and_conservative_raw_pointer_negative(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        source = root / "unsafe_functions.rs"
        source.write_text(r"""
pub unsafe fn unsafe_plain(x: u64) -> u64 {
    x.wrapping_mul(3).wrapping_add(1)
}

pub unsafe fn unsafe_unchecked_read(xs: &Vec<u32>, at: usize) -> u32 {
    unsafe { *xs.get_unchecked(at % xs.len()) }
}

pub unsafe fn unsafe_unchecked_write(xs: &mut Vec<u32>, at: usize, value: u32) {
    let at = at % xs.len();
    unsafe { *xs.get_unchecked_mut(at) = value }
}

pub fn unsafe_write_caller(x: u64) -> u64 {
    let mut xs = vec![10u32, 20, 30];
    unsafe { unsafe_unchecked_write(&mut xs, x as usize % 3, x as u32) };
    (xs[0].wrapping_add(10u32.wrapping_mul(xs[1])).wrapping_add(100u32.wrapping_mul(xs[2]))) as u64
}

pub unsafe fn unsafe_generic_identity<T>(x: T) -> T { x }

pub fn unsafe_generic_caller(x: u64) -> u64 {
    unsafe { unsafe_generic_identity(x.wrapping_add(1)) }
}

pub unsafe fn unsafe_raw_read(x: *const u8) -> u8 {
    unsafe { *x }
}
""")
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        for name in [
            "unsafe_plain",
            "unsafe_unchecked_read",
            "unsafe_unchecked_write",
            "unsafe_write_caller",
            "unsafe_generic_identity",
            "unsafe_generic_caller",
        ]:
            self.assertIsNone(items[name]["todo"], name)
        self.assertEqual(items["unsafe_raw_read"]["todo"], "unsupported type *const u8")

        oracle = root / "oracle.rs"
        oracle.write_text(source.read_text() + r"""
fn main() {
    for x in [0u64, 1, 2, 7, u64::MAX] {
        println!(
            "{},{},{},{}",
            unsafe { unsafe_plain(x) },
            unsafe_write_caller(x),
            unsafe { unsafe_generic_identity::<u64>(x.wrapping_add(1)) },
            unsafe_generic_caller(x),
        );
    }
    for at in [0usize, 1, 2, 4] {
        let xs = vec![10u32, 20, 30];
        println!("{}", unsafe { unsafe_unchecked_read(&xs, at) });
    }
}
""")
        subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", root / "oracle"],
            check=True,
        )
        rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
        samples = [0, 1, 2, 7, (1 << 64) - 1]
        checks = [
            "namespace baport",
            'test "unsafe function bodies" {',
        ]
        for x, row in zip(samples, rows[:5]):
            plain, written, direct, caller = row.split(",")
            checks.extend([
                f"    assert unsafe_plain({x}u64) == {plain}u64",
                f"    assert unsafe_write_caller({x}u64) == {written}u64",
                f"    assert unsafe_generic_identity<u64>({x}u64.wrapping_add(1u64)) == {direct}u64",
                f"    assert unsafe_generic_identity__u64({x}u64.wrapping_add(1u64)) == {direct}u64",
                f"    assert unsafe_generic_caller({x}u64) == {caller}u64",
            ])
        for at, expected in zip([0, 1, 2, 4], rows[5:]):
            checks.append(
                f"    assert unsafe_unchecked_read([10u32, 20u32, 30u32], {at}u64) == {expected}u32"
            )
        checks.extend([
            "    let written_values: Vec<u32> = [10u32, 20u32, 30u32]",
            "    unsafe_unchecked_write(mut written_values, 1u64, 7u32)",
            "    assert written_values[0] == 10u32 && written_values[1] == 7u32 && written_values[2] == 30u32",
            "}",
        ])
        (port / "unsafe_functions_test.blood").write_text("\n".join(checks) + "\n")

        env = dict(os.environ)
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "unsafe_functions_test.blood", "--engine", "native", "--db", root / "native.db"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn(
            "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
            native.stdout,
        )


if __name__ == "__main__":
    unittest.main()
