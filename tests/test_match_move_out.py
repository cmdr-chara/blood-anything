"""Move-out/write-back lowering for matches on exclusive enum state.

A match on `&mut` enum place whose arm takes a nested Option payload
through a binding (`Some(item @ Some(_)) => item.take()`) is rewritten
as a move-out of the whole state, an owned match, and per-arm
write-back. The transformation is exact because the borrow is
exclusive: intermediate states are unobservable and a panic traps
before any write-back.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
).group(1)


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


TAKE_MACHINE = r"""
pub struct Mach<T> {
    pub peek: Option<Option<T>>,
}

impl<T> Mach<T> {
    pub fn step(&mut self) -> Option<T> {
        match &mut self.peek {
            Some(item @ Some(_)) => item.take(),
            Some(None) => {
                self.peek = Some(None);
                None
            }
            None => {
                self.peek = Some(None);
                None
            }
        }
    }
}

pub fn drive_generic(m: &mut Mach<u64>) -> u64 {
    let mut s = 0u64;
    for _ in 0..4 {
        match m.step() {
            Some(v) => s = s * 100 + v,
            None => s = s * 100 + 99,
        }
    }
    s
}

pub fn drive() -> u64 {
    let mut m: Mach<u64> = Mach { peek: Some(Some(7)) };
    drive_generic(&mut m)
}
"""

ORACLE_MAIN = r"""
fn main() {
    println!("{}", drive());
}
"""

EARLY_RETURN = r"""
pub struct Mach {
    pub peek: Option<Option<u64>>,
}

impl Mach {
    pub fn step(&mut self) -> Option<u64> {
        match &mut self.peek {
            Some(item @ Some(_)) => item.take(),
            Some(None) => {
                self.peek = Some(None);
                if self.peek.is_some() {
                    return Some(5);
                }
                None
            }
            None => {
                if self.peek.is_none() {
                    return Some(3);
                }
                self.peek = Some(None);
                None
            }
        }
    }
}

pub fn drive() -> u64 {
    let mut m = Mach { peek: Some(Some(7)) };
    let mut s = 0u64;
    for _ in 0..4 {
        match m.step() {
            Some(v) => s = s * 100 + v,
            None => s = s * 100 + 99,
        }
    }
    s
}

pub fn drive_none() -> u64 {
    let mut m = Mach { peek: None };
    let mut s = 0u64;
    for _ in 0..4 {
        match m.step() {
            Some(v) => s = s * 100 + v,
            None => s = s * 100 + 99,
        }
    }
    s
}
"""


class MatchMoveOut(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-moveout-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / f"{name}.rs"
        src.write_text(source)
        out = tmp / "port"
        result = subprocess.run(
            CLI + [str(src), str(out)],
            capture_output=True,
            text=True,
            env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-2000:])
        return out

    def rust_oracle(self, source, tail):
        tmp = Path(tempfile.mkdtemp(prefix="ba-moveout-oracle-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / "oracle.rs"
        src.write_text(source + tail)
        binary = tmp / "oracle"
        build = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", str(src), "-o", str(binary)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-1500:])
        run = subprocess.run([str(binary)], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        return run.stdout

    def compare(self, port, source, count):
        test = port / "moveout_test.blood"
        test.write_text("namespace baport\n" + source)
        env = blood_env()
        checked = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, text=True, env=env,
        )
        report = json.loads(checked)
        self.assertTrue(report["ok"])
        self.assertEqual(report["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )

    def test_take_machine_translates(self):
        out = self.translate(TAKE_MACHINE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Mach::<T>::step"]["todo"])
        self.assertIsNone(items["drive"]["todo"])
        self.assertIsNone(items["drive_generic"]["todo"])

    def test_take_machine_oracle_native(self):
        oracle = self.rust_oracle(TAKE_MACHINE, ORACLE_MAIN).strip()
        # take(7) then three misses: 7,99,99,99.
        self.assertEqual(oracle, "7999999")
        out = self.translate(TAKE_MACHINE)
        self.compare(
            out,
            """
test "moveout oracle" {
    assert(drive() == 7999999)
}
""",
            1,
        )

    def test_generic_direct_invocation(self):
        # The generic body itself is driven directly, not only the
        # concrete specialization: Mach_step with a u64 instantiation.
        out = self.translate(TAKE_MACHINE)
        port = (out / "port.blood").read_text()
        self.assertIn("Mach_T__step", port)
        self.compare(
            out,
            """
test "moveout generic direct" {
    let m: Mach<u64> = Mach<u64> { peek: Option<Option<u64>>.Some(Option<u64>.Some(7)) }
    assert(drive_generic(mut m) == 7999999)
    let steps = 0u64
    match Mach_T__step(mut m) {
        .Some(v) => { steps = v },
        .None => { steps = 99 },
    }
    assert(steps == 99)
}
""",
            1,
        )

    def test_early_return_oracle_native(self):
        # Early returns are exact because every arm restores the place
        # before its body runs: the write-arm return fires with Some(5)
        # and the pure-arm return in the None state observes the original
        # state, never the hole. Rust oracle: 7050505 and 3030303.
        tail = '\nfn main() { println!("{} {}", drive(), drive_none()); }\n'
        oracle = self.rust_oracle(EARLY_RETURN, tail).strip()
        self.assertEqual(oracle, "7050505 3030303")
        out = self.translate(EARLY_RETURN)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Mach::step"]["todo"])
        self.compare(
            out,
            """
test "early return write arm" {
    assert(drive() == 7050505)
}

test "early return pure arm" {
    assert(drive_none() == 3030303)
}
""",
            2,
        )


if __name__ == "__main__":
    unittest.main()
