import json
from pathlib import Path
import platform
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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def native_asm(source):
    if platform.machine() not in ("arm64", "aarch64"):
        return source
    for x86, arm in [
        ("sqrtss {x}, {x}", "fsqrt {x:s}, {x:s}"),
        ("sqrtsd {x}, {x}", "fsqrt {x:d}, {x:d}"),
        ("addss {x}, {x}", "fneg {x:s}, {x:s}"),
        ("xmm_reg", "vreg"),
    ]:
        source = source.replace(x86, arm)
    return source


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UnsafePureAsm(unittest.TestCase):
    def test_exact_sqrt_asm_and_negative_unsafe_forms(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "unsafe_asm.rs"
            source.write_text(native_asm("""
pub fn unsafe_arithmetic(x: u64) -> u64 {
    unsafe { x ^ 1 }
}

pub fn sqrt32(mut x: f32) -> f32 {
    unsafe {
        core::arch::asm!(
            "sqrtss {x}, {x}",
            x = inout(xmm_reg) x,
            options(nostack, nomem, pure),
        )
    };
    x
}

pub fn sqrt64(mut x: f64) -> f64 {
    unsafe {
        core::arch::asm!(
            "sqrtsd {x}, {x}",
            x = inout(xmm_reg) x,
            options(nostack, nomem, pure),
        )
    };
    x
}

pub fn wrong_instruction(mut x: f32) -> f32 {
    unsafe {
        core::arch::asm!(
            "addss {x}, {x}",
            x = inout(xmm_reg) x,
            options(nostack, nomem, pure),
        )
    };
    x
}

pub fn impure_sqrt(mut x: f32) -> f32 {
    unsafe {
        core::arch::asm!(
            "sqrtss {x}, {x}",
            x = inout(xmm_reg) x,
            options(nostack, nomem),
        )
    };
    x
}

pub fn computed_place(x: f32) -> f32 {
    let mut a = [x];
    unsafe {
        core::arch::asm!(
            "sqrtss {x}, {x}",
            x = inout(xmm_reg) a[0],
            options(nostack, nomem, pure),
        )
    };
    a[0]
}

pub fn volatile_read(x: f64) -> f64 {
    unsafe { core::ptr::read_volatile(&x) }
}

pub fn volatile_expression(x: f64) -> f64 {
    unsafe { core::ptr::read_volatile(&(x + 1.0)) }
}

pub fn volatile_index(x: f64) -> f64 {
    let xs = [x, 1.0];
    unsafe { core::ptr::read_volatile(&xs[(x as usize) % 2]) }
}

pub fn raw_dereference(x: u64) -> u64 {
    unsafe { *(&x as *const u64) }
}
"""))
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "64"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            exact = ["unsafe_arithmetic", "sqrt32", "sqrt64", "volatile_read", "volatile_expression"]
            for name in exact:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(
                report["verified_symbols"], exact
            )
            self.assertEqual(report["verified_samples"], 320)
            self.assertEqual(items["wrong_instruction"]["todo"], "unsupported inline assembly")
            self.assertEqual(items["impure_sqrt"]["todo"], "unsupported inline assembly")
            self.assertEqual(items["computed_place"]["todo"], "unsupported inline assembly")
            for name in ["volatile_index"]:
                self.assertIn(
                    items[name]["todo"],
                    ["call to core::ptr::read_volatile", "call to std::ptr::read_volatile"],
                )
            self.assertIsNotNone(items["raw_dereference"]["todo"])
