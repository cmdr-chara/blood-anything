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

DEP = 'pub struct Wrap<T> {\n    pub value: T,\n    pub tag: u32,\n}\n\npub fn make_wrap<T>(v: T, tag: u32) -> Wrap<T> {\n    Wrap { value: v, tag }\n}\n\npub fn build_ext<T>(n: u32, seed: T) -> Wrap<T>\nwhere\n    T: Copy,\n{\n    let mut out = Wrap { value: seed, tag: 0 };\n    for (a, b) in (0..=n).zip(0..=n) {\n        if a == 1 {\n            continue;\n        }\n        if a == 5 {\n            break;\n        }\n        out.tag += a + b;\n    }\n    out\n}\n\npub fn build_ext_call<T>(n: u32, seed: T) -> Wrap<T>\nwhere\n    T: Copy,\n{\n    let mut total = 0u32;\n    for (a, b) in (0..=n).zip(0..=n) {\n        total += a + b;\n        if total > 10 {\n            return make_wrap(seed, total);\n        }\n    }\n    make_wrap(seed, total + 1)\n}\n\npub fn build_ext_result<T, E>(n: u32, seed: T, err: E) -> Result<Wrap<T>, E>\nwhere\n    T: Copy,\n{\n    let mut total = 0u32;\n    for (a, b) in (0..=n).zip(0..=n) {\n        if a == 2 {\n            continue;\n        }\n        total += a + b;\n    }\n    if total > 20 {\n        return Err(err);\n    }\n    Ok(Wrap { value: seed, tag: total })\n}\n\n'

APP = 'pub fn use_ext(n: u32) -> u32 {\n    let w = ewdep::build_ext(n, 100u32);\n    w.tag + w.value\n}\n\npub fn use_ext_call(n: u32) -> u32 {\n    let w = ewdep::build_ext_call(n, 7u32);\n    w.tag + w.value\n}\n\npub fn use_ext_result(n: u32) -> u32 {\n    match ewdep::build_ext_result(n, 50u32, 9000u32) {\n        Ok(w) => w.tag + w.value,\n        Err(e) => e,\n    }\n}\n\n'

MAIN = 'fn main() {\n    for n in [0u32, 3, 9] {\n        println!("{} {} {}", ewapp::use_ext(n), ewapp::use_ext_call(n), ewapp::use_ext_result(n));\n    }\n}\n'

def body_of(port, name):
    start = port.find(f"pub fn {name}(")
    assert start >= 0, f"{name} missing"
    nxt = port.find("\npub fn ", start + 10)
    return port[start:nxt if nxt > 0 else len(port)]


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
            '\n[dependencies]\newdep = { path = "../dep" }\n'
        )
        (app / "src" / "lib.rs").write_text(APP)
        (app / "src" / "main.rs").write_text(MAIN)
        self.app_dir = app
        return root, app

    def translate(self, tmp):
        root, app = self.build(tmp)
        out = root / "out"
        subprocess.run(CLI + [str(app / "Cargo.toml"), str(out)], capture_output=True, timeout=280)
        return out

    def oracle(self, tmp):
        rows = {}
        run = subprocess.run(["cargo", "run", "--quiet"], capture_output=True, cwd=self.app_dir, timeout=280)
        for n, line in zip([0, 3, 9], run.stdout.decode().strip().splitlines()):
            u, c, r = line.split()
            rows[n] = (int(u), int(c), int(r))
        return rows

    def test_machine_loop_inside_use_ext_call_body(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = self.translate(tmp)
            port = (out / "port.blood").read_text()
            body = body_of(port, "use_ext_call")
            # The machine dispatch loop belongs to this exact body, not to a
            # sibling function.
            self.assertIn("baMbb", body)
            # The machine return place of the inlined callee is declared in
            # this body. With a concretely zeroable non-copy type it is a
            # zero-initialised slot, not the option-encoded transport: the
            # distinction must stay visible in the emitted code.
            zero_slot = re.search(r"let baMa\d+x0: Ext_ewdep__Wrap<u32> = Ext_ewdep__Wrap", body)
            option_slot = re.search(r"let baMa\d+x0: Option<Ext_ewdep__Wrap", body)
            self.assertIsNotNone(zero_slot, "expected a zero-initialised non-copy return slot")
            self.assertIsNone(option_slot, "concrete zeroable types must not use the option encoding")

    def test_differential_oracle_runtime(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = self.translate(tmp)
            oracle = self.oracle(tmp)
            self.assertEqual(sorted(oracle), [0, 3, 9])
            lines = []
            for n, (u, c, r) in sorted(oracle.items()):
                lines.append(f"assert use_ext({n}u32) == {u}u32")
                lines.append(f"assert use_ext_call({n}u32) == {c}u32")
                lines.append(f"assert use_ext_result({n}u32) == {r}u32")
            test = "namespace baport\n\ntest \"machine_call_return\" {\n    " + "\n    ".join(lines) + "\n}\n"
            (out / "mct.blood").write_text(test)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db",
                 str(Path(tmp) / "dbt"), "mct.blood"],
                capture_output=True, cwd=out, timeout=280, env=env,
            )
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["failed"], 0)


if __name__ == "__main__":
    unittest.main()
