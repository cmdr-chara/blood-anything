import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UnsafeFunctionBodies(unittest.TestCase):
    def test_proven_readonly_unsafe_bodies_and_conservative_negatives(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        source = root / "unsafe_functions.rs"
        source.write_text(r"""
pub unsafe fn unsafe_unchecked_read(xs: &[u32], at: usize) -> u32 {
    unsafe { *xs.get_unchecked(at % xs.len()) }
}

pub unsafe fn unsafe_tail_len<T>(xs: &[T], at: usize) -> usize {
    unsafe { xs.get_unchecked(at % xs.len()..).len() }
}

pub unsafe fn unsafe_window_len<T>(xs: &Vec<T>, at: usize) -> usize {
    let start = at % 2;
    unsafe { xs.get_unchecked(start..start + 2).len() }
}

pub fn unsafe_read_caller(x: u64) -> u64 {
    let xs = [10u32, 20, 30];
    unsafe { unsafe_unchecked_read(&xs, x as usize) as u64 }
}

pub fn unsafe_tail_caller(x: u64) -> u64 {
    unsafe { unsafe_tail_len::<u32>(&[10, 20, 30], x as usize) as u64 }
}

pub fn unsafe_window_caller(x: u64) -> u64 {
    let xs = vec![10u32, 20, 30, 40];
    unsafe { unsafe_window_len::<u32>(&xs, x as usize) as u64 }
}

pub unsafe fn unsafe_chained_array_read(xs: &Vec<[u32; 4]>, outer: usize, inner: usize) -> u32 {
    unsafe { *xs.get_unchecked(outer % xs.len()).get_unchecked(inner % 4) }
}

pub unsafe fn unsafe_numeric_casts(x: u64) -> u64 {
    let small = x as u32;
    (small as u64).wrapping_add(1)
}

pub unsafe fn unsafe_plain(x: u64) -> u64 {
    x.wrapping_mul(3).wrapping_add(1)
}

pub unsafe fn unsafe_generic_identity<T>(x: T) -> T { x }

pub fn unsafe_generic_caller(x: u64) -> u64 {
    unsafe { unsafe_generic_identity(x.wrapping_add(1)) }
}

pub unsafe fn unsafe_unchecked_write(xs: &mut [u32], at: usize, value: u32) {
    let at = at % xs.len();
    unsafe { *xs.get_unchecked_mut(at) = value }
}

pub unsafe fn unsafe_nested_incr(xs: &mut Vec<[u32; 4]>, outer: usize, inner: usize) {
    unsafe {
        let outer = outer % xs.len();
        let hist = xs.get_unchecked_mut(outer);
        *hist.get_unchecked_mut(inner % 4) += 1;
    }
}

pub unsafe fn unsafe_delayed_write(xs: &mut [u32], at: usize, value: u32) {
    let mut at = at % xs.len();
    unsafe {
        let r = xs.get_unchecked_mut(at);
        at = at.wrapping_add(1);
        *r = value;
    }
}

pub fn delayed_caller(at: u64, value: u32) -> u32 {
    let mut xs = [10u32, 20, 30];
    unsafe { unsafe_delayed_write(&mut xs, at as usize, value) };
    xs[0] + xs[1] + xs[2]
}

pub fn unsafe_write_caller(at: u64, value: u32) -> u32 {
    let mut xs = [10u32, 20, 30];
    unsafe { unsafe_unchecked_write(&mut xs, at as usize, value) };
    xs[0] + xs[1] + xs[2]
}

pub fn nested_caller(outer: u64, inner: u64) -> u32 {
    let mut xs = vec![[1u32, 2, 3, 4], [5, 6, 7, 8]];
    unsafe { unsafe_nested_incr(&mut xs, outer as usize, inner as usize) };
    xs[0][0] + xs[0][1] + xs[0][2] + xs[0][3] + xs[1][0] + xs[1][1] + xs[1][2] + xs[1][3]
}

pub unsafe fn unsafe_store_ref<'a>(xs: &'a mut [u32], at: usize) -> &'a mut u32 {
    unsafe { xs.get_unchecked_mut(at % xs.len()) }
}

pub unsafe fn unsafe_raw_read(x: *const u8) -> u8 {
    unsafe { *x }
}

pub unsafe fn nested_unsafe(xs: &[u32], at: *const usize) -> u32 {
    unsafe { *xs.get_unchecked(*at) }
}

pub unsafe fn composed_read(xs: &[u32], at: usize) -> u32 {
    unsafe { *xs.get_unchecked(at) + unsafe_unchecked_read(xs, at) }
}

pub struct CustomSlice(Vec<u32>);
impl std::ops::Deref for CustomSlice {
    type Target = [u32];
    fn deref(&self) -> &[u32] { &self.0 }
}
pub unsafe fn unsafe_custom_deref_read(xs: &CustomSlice) -> u32 {
    unsafe { *xs.get_unchecked(0) }
}
""")
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        for name in [
            "unsafe_unchecked_read",
            "composed_read",
            "unsafe_tail_len",
            "unsafe_window_len",
            "unsafe_chained_array_read",
            "unsafe_numeric_casts",
            "unsafe_read_caller",
            "unsafe_tail_caller",
            "unsafe_window_caller",
            "unsafe_plain",
            "unsafe_generic_identity",
            "unsafe_generic_caller",
            "unsafe_unchecked_write",
            "unsafe_delayed_write",
            "unsafe_nested_incr",
            "unsafe_write_caller",
            "nested_caller",
            "delayed_caller",
        ]:
            self.assertIsNone(items[name]["todo"], name)
        self.assertEqual(
            items["unsafe_custom_deref_read"]["todo"],
            "method core::slice::<impl [T]>::get_unchecked",
        )
        for name in ["unsafe_raw_read", "nested_unsafe"]:
            self.assertEqual(items[name]["todo"], "unsafe or variadic function", name)
        self.assertEqual(items["unsafe_store_ref"]["todo"], "mutable unit view source")

        oracle = root / "oracle.rs"
        oracle.write_text(source.read_text() + r"""
fn main() {
    for x in [0u64, 1, 2, 7, u64::MAX] {
        let xs = [10u32, 20, 30];
        println!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            unsafe { unsafe_unchecked_read(&xs, x as usize) },
            unsafe { unsafe_tail_len::<u32>(&xs, x as usize) },
            unsafe {
                let xs = vec![10u32, 20, 30, 40];
                unsafe_window_len::<u32>(&xs, x as usize)
            },
            unsafe {
                let nested = vec![[3u32, 5, 7, 11], [13, 17, 19, 23]];
                unsafe_chained_array_read(&nested, x as usize, (x % 3) as usize)
            },
            unsafe { unsafe_numeric_casts(x) },
            unsafe_read_caller(x),
            unsafe_tail_caller(x),
            unsafe_window_caller(x),
            unsafe { unsafe_plain(x) },
            unsafe { unsafe_generic_identity::<u64>(x) },
            unsafe_generic_caller(x),
            unsafe_write_caller(x, (x % 251) as u32),
            nested_caller(x, x),
            delayed_caller(x, (x % 251) as u32),
            unsafe { composed_read(&xs, (x % 3) as usize) },
        );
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
            'test "proven unsafe function bodies" {',
        ]
        for x, row in zip(samples, rows):
            read, tail, window, chained, casts, read_caller, tail_caller, window_caller, plain, generic, generic_caller, write, nested, delayed, composed = row.split(",")
            checks.extend([
                f"    assert composed_read([10u32, 20u32, 30u32], {x % 3}u64) == {composed}u32",
                f"    assert unsafe_unchecked_read([10u32, 20u32, 30u32], {x}u64) == {read}u32",
                f"    assert unsafe_tail_len<u32>([10u32, 20u32, 30u32], {x}u64) == {tail}u64",
                f"    assert unsafe_tail_len__u32([10u32, 20u32, 30u32], {x}u64) == {tail}u64",
                f"    assert unsafe_window_len<u32>([10u32, 20u32, 30u32, 40u32], {x}u64) == {window}u64",
                f"    assert unsafe_window_len__u32([10u32, 20u32, 30u32, 40u32], {x}u64) == {window}u64",
                f"    assert unsafe_chained_array_read([[3u32, 5u32, 7u32, 11u32], [13u32, 17u32, 19u32, 23u32]], {x}u64, {x % 3}u64) == {chained}u32",
                f"    assert unsafe_numeric_casts({x}u64) == {casts}u64",
                f"    assert unsafe_read_caller({x}u64) == {read_caller}u64",
                f"    assert unsafe_tail_caller({x}u64) == {tail_caller}u64",
                f"    assert unsafe_window_caller({x}u64) == {window_caller}u64",
                f"    assert unsafe_plain({x}u64) == {plain}u64",
                f"    assert unsafe_generic_identity<u64>({x}u64) == {generic}u64",
                f"    assert unsafe_generic_identity__u64({x}u64) == {generic}u64",
                f"    assert unsafe_generic_caller({x}u64) == {generic_caller}u64",
                f"    assert unsafe_write_caller({x}u64, {x % 251}u32) == {write}u32",
                f"    assert nested_caller({x}u64, {x}u64) == {nested}u32",
                f"    assert delayed_caller({x}u64, {x % 251}u32) == {delayed}u32",
                "    {",
                "        let direct: [u32; 3] = [10u32, 20u32, 30u32]",
                f"        unsafe_unchecked_write(mut direct, {x}u64, {x % 251}u32)",
                f"        assert ((direct[0] + direct[1]) + direct[2]) == {write}u32",
                "    }",
                "    {",
                "        let delayed_direct: [u32; 3] = [10u32, 20u32, 30u32]",
                f"        unsafe_delayed_write(mut delayed_direct, {x}u64, {x % 251}u32)",
                f"        assert ((delayed_direct[0] + delayed_direct[1]) + delayed_direct[2]) == {delayed}u32",
                "    }",
                "    {",
                "        let nested_direct: Vec<[u32; 4]> = [[1u32, 2u32, 3u32, 4u32], [5u32, 6u32, 7u32, 8u32]]",
                f"        unsafe_nested_incr(mut nested_direct, {x}u64, {x}u64)",
                f"        assert (((((((nested_direct[0][0] + nested_direct[0][1]) + nested_direct[0][2]) + nested_direct[0][3]) + nested_direct[1][0]) + nested_direct[1][1]) + nested_direct[1][2]) + nested_direct[1][3]) == {nested}u32",
                "    }",
            ])
        checks.append("}")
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
