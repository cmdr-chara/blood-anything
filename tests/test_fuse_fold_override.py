"""Fuse::fold delegates to the inner iterator's own fold in the pinned std
(nightly-2026-10-01, core/src/iter/adapters/fuse.rs lines 88-107) — it is
never the default next-loop. A local inner overriding fold observes its
own reduction through the fuse: the cargo oracle yields 1001 where the
default loop would yield 1. Folding a fused override-iterator through a
generic instantiation must therefore stay an honest TODO until witness
rows carry reductions; the direct unfused fold inlines the override body
and is verified bitwise. The non-overriding inner keeps translating
through the exact optional-cursor machine."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

PROBE = """
#![feature(try_trait_v2)]
pub struct X { pos: u32 }
impl Iterator for X {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.pos += 1;
        if self.pos > 1 { None } else { Some(1) }
    }
    fn fold<B, F: FnMut(B, u32) -> B>(mut self, init: B, mut f: F) -> B {
        let mut acc = f(init, 1000u32);
        while let Some(x) = self.next() { acc = f(acc, x); }
        acc
    }
}
pub struct Y;
impl Iterator for Y {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { None }
}
pub struct Fused<I> { iter: std::iter::Fuse<I> }
pub fn fused<I: Iterator<Item = u32>>(s: Fused<I>, init: u32) -> u32 {
    s.iter.fold(init, |a, x| a + x)
}
pub fn fused_forward<I: Iterator<Item = u32>>(s: Fused<I>) -> u32 {
    fused(s, 0)
}
pub fn drive_fused_override() -> u32 {
    fused_forward(Fused { iter: X { pos: 0 }.fuse() })
}
pub fn drive_two_callers() -> u32 {
    fused_forward(Fused { iter: X { pos: 0 }.fuse() }) + fused(Fused { iter: X { pos: 0 }.fuse() }, 5)
}
pub fn drive_direct_override() -> u32 {
    X { pos: 0 }.fold(0u32, |a, x| a + x)
}
pub fn drive_fused_empty() -> u32 {
    fused_forward(Fused { iter: Y.fuse() })
}
pub struct Z { pos: u32 }
impl Iterator for Z {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.pos += 1;
        if self.pos > 1 { None } else { Some(1) }
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, u32) -> R,
        R: std::ops::Try<Output = B>,
    {
        // Only try_fold is customized: the default fold still reaches it,
        // so the fused reduction is equally unrepresentable.
        let acc = f(init, 100u32)?;
        let mut acc = acc;
        while let Some(x) = self.next() { acc = f(acc, x)?; }
        R::from_output(acc)
    }
}
pub fn drive_fused_try_fold_override() -> u32 {
    fused_forward(Fused { iter: Z { pos: 0 }.fuse() })
}
"""

ORACLE = PROBE + """
fn main() {
    println!("drive_fused_override {}", drive_fused_override());
    println!("drive_two_callers {}", drive_two_callers());
    println!("drive_direct_override {}", drive_direct_override());
    println!("drive_fused_empty {}", drive_fused_empty());
}
"""


def blood_binary():
    return shutil.which("blood")


def toolchain():
    return os.environ.get("BA_RUST_TOOLCHAIN", "nightly-2026-10-01")


class FuseFoldOverrideTest(unittest.TestCase):
    def test_override_delegation_pinned(self):
        blood = blood_binary()
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-fusefold-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name)

        oracle_src = work / "oracle.rs"
        oracle_src.write_text(ORACLE)
        build = subprocess.run(
            ["rustup", "run", toolchain(), "rustc", "-O", str(oracle_src), "-o", str(work / "oracle_bin")],
            capture_output=True, text=True,
        )
        if build.returncode != 0:
            raise AssertionError(f"oracle compile failed: {build.stderr[-300:]}")
        run = subprocess.run([str(work / "oracle_bin")], capture_output=True, text=True)
        oracle = dict(line.split() for line in run.stdout.strip().splitlines())
        # The oracle itself proves the delegation: the fused override must
        # yield the override's 1001, never the default loop's 1.
        self.assertEqual(oracle["drive_fused_override"], "1001", oracle)
        self.assertEqual(oracle["drive_fused_empty"], "0", oracle)

        probe_src = work / "probe.rs"
        probe_src.write_text(PROBE)
        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(probe_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        report = json.loads((target / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        port = (target / "port.blood").read_text()

        # Negative pins: folding a fused override-iterator through the
        # generic instantiation must stay an honest refusal — emitting the
        # default next-loop here would silently drop the override.
        self.assertIsNotNone(items["drive_fused_override"]["todo"], "fused override must stay refused")
        self.assertIsNotNone(items["drive_two_callers"]["todo"], "two-caller fused override must stay refused")
        self.assertIsNotNone(items["drive_fused_try_fold_override"]["todo"], "fused try_fold-only override must stay refused")

        # Positive pins: the direct unfused fold inlines the override body
        # and matches cargo bitwise; the non-overriding empty inner folds
        # through the exact optional-cursor machine.
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        for name in ("drive_direct_override", "drive_fused_empty"):
            self.assertNotIn(f"TODO {name}", port, f"{name} stayed TODO")
            probe = target / f"probe_{name}.blood"
            probe.write_text(
                f'test "probe {name}" {{\n    assert baport.{name}() == {oracle[name]}u32\n}}\n'
            )
            db = work / f"db_{name}"
            db.mkdir()
            outcome = subprocess.run(
                [blood, "--db", str(db), "test", "--engine", "native", probe.name],
                capture_output=True, text=True, cwd=target, env=env,
            )
            self.assertEqual(outcome.returncode, 0, f"{name}: {outcome.stdout[-200:]}{outcome.stderr[-200:]}")
            self.assertIn("passed=1", outcome.stdout + outcome.stderr)


if __name__ == "__main__":
    unittest.main()
