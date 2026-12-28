"""External machine-inline call returns: a callee returning a non-copy
struct inlined in machine mode, with the result produced by direct calls
on both branches. The oracle is the cargo-compiled crate itself, the
machine dispatch loop is verified inside the exact function body that
contains it, and the zero-initialised slot is distinguished from the
option-encoded transport."""

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]

DEP = """
pub struct Wrap<T> {
    pub value: T,
    pub tag: u32,
}

pub fn make_wrap<T>(v: T, tag: u32) -> Wrap<T> {
    Wrap { value: v, tag }
}

pub fn build_ext<T>(n: u32, seed: T) -> Wrap<T>
where
    T: Copy,
{
    let mut out = Wrap { value: seed, tag: 0 };
    for (a, b) in (0..=n).zip(0..=n) {
        if a == 1 {
            continue;
        }
        if a == 5 {
            break;
        }
        out.tag += a + b;
    }
    out
}

pub fn build_ext_call<T>(n: u32, seed: T) -> Wrap<T>
where
    T: Copy,
{
    let mut total = 0u32;
    for (a, b) in (0..=n).zip(0..=n) {
        total += a + b;
        if total > 10 {
            return make_wrap(seed, total);
        }
    }
    make_wrap(seed, total + 1)
}

pub fn build_ext_result<T, E>(n: u32, seed: T, err: E) -> Result<Wrap<T>, E>
where
    T: Copy,
{
    let mut total = 0u32;
    for (a, b) in (0..=n).zip(0..=n) {
        if a == 2 {
            continue;
        }
        total += a + b;
    }
    if total > 20 {
        return Err(err);
    }
    Ok(Wrap { value: seed, tag: total })
}
"""

APP = """
pub fn use_ext(n: u32) -> u32 {
    let w = ewdep::build_ext(n, 100u32);
    w.tag + w.value
}

pub fn use_ext_call(n: u32) -> u32 {
    let w = ewdep::build_ext_call(n, 7u32);
    w.tag + w.value
}

pub fn use_ext_result(n: u32) -> u32 {
    match ewdep::build_ext_result(n, 50u32, 9000u32) {
        Ok(w) => w.tag + w.value,
        Err(e) => e,
    }
}
"""

MAIN = """
fn main() {
    for n in [0u32, 3, 9] {
        println!("{} {} {}", ewapp::use_ext(n), ewapp::use_ext_call(n), ewapp::use_ext_result(n));
    }
}
"""

ORACLE_ROWS = [0, 3, 9]


def body_of(port, name):
    start = port.find(f"pub fn {name}(")
    assert start >= 0, f"{name} missing"
    end = port.find("\n}\n", start)
    assert end > 0, f"{name} body unterminated"
    return port[start:end]


class MachineCallReturn(unittest.TestCase):
    def build(self, tmp):
        root = Path(tmp)
        dep = root / "dep"
        app = root / "app"
        (dep / "src").mkdir(parents=True)
        (app / "src").mkdir(parents=True)
        (dep / "Cargo.toml").write_text(
            '[package]\nname = "ewdep"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (dep / "src" / "lib.rs").write_text(DEP)
        (app / "Cargo.toml").write_text(
            '[package]\nname = "ewapp"\nversion = "0.1.0"\nedition = "2021"\n'
            "\n[dependencies]\newdep = { path = \"../dep\" }\n"
        )
        (app / "src" / "lib.rs").write_text(APP)
        (app / "src" / "main.rs").write_text(MAIN)
        self.app_dir = app
        return root, app

    def translate(self, tmp):
        root, app = self.build(tmp)
        out = root / "out"
        run = subprocess.run(
            CLI + [str(app / "Cargo.toml"), str(out)], capture_output=True, timeout=280
        )
        self.assertEqual(run.returncode, 0, f"translation failed: {run.stderr[-300:]}")
        self.assertTrue((out / "translation.json").exists())
        return out

    def oracle(self):
        run = subprocess.run(
            ["cargo", "run", "--quiet"], capture_output=True, cwd=self.app_dir, timeout=280
        )
        self.assertEqual(run.returncode, 0, f"cargo oracle failed: {run.stderr[-300:]}")
        rows = {}
        lines = run.stdout.decode().strip().splitlines()
        self.assertEqual(len(lines), len(ORACLE_ROWS), "cargo oracle row count")
        for n, line in zip(ORACLE_ROWS, lines):
            parts = line.split()
            self.assertEqual(len(parts), 3, f"cargo oracle row shape: {line!r}")
            rows[n] = tuple(int(part) for part in parts)
        return rows

    def test_machine_loop_inside_use_ext_call_body(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = self.translate(tmp)
            port = (out / "port.blood").read_text()
            body = body_of(port, "use_ext_call")
            self.assertIn("baMbb", body)
            zero_slot = re.search(r"let baMa\d+x0: Ext_ewdep__Wrap<u32> = Ext_ewdep__Wrap", body)
            option_slot = re.search(r"let baMa\d+x0: Option<Ext_ewdep__Wrap", body)
            self.assertIsNotNone(zero_slot, "expected a zero-initialised non-copy return slot")
            self.assertIsNone(option_slot, "concrete zeroable types must not use the option encoding")

    def test_differential_oracle_runtime(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = self.translate(tmp)
            oracle = self.oracle()
            lines = []
            for n in ORACLE_ROWS:
                u, c, r = oracle[n]
                lines.append(f"assert use_ext({n}u32) == {u}u32")
                lines.append(f"assert use_ext_call({n}u32) == {c}u32")
                lines.append(f"assert use_ext_result({n}u32) == {r}u32")
            test = (
                "namespace baport\n\ntest \"machine_call_return\" {\n    "
                + "\n    ".join(lines)
                + "\n}\n"
            )
            (out / "mct.blood").write_text(test)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db",
                 str(Path(tmp) / "dbt"), "mct.blood"],
                capture_output=True, cwd=out, timeout=280, env=env,
            )
            self.assertEqual(run.returncode, 0, f"blood test failed: {run.stderr[-200:]} {run.stdout[-200:]}")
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
