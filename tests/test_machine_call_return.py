"""External machine-inline call returns: a callee returning a non-copy
struct inlined in machine mode, with the result produced by direct calls
on both branches, verified against the cargo oracle."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]

DEP = 'pub struct Wrap<T> {\n    pub value: T,\n    pub tag: u32,\n}\n\npub fn make_wrap<T>(v: T, tag: u32) -> Wrap<T> {\n    Wrap { value: v, tag }\n}\n\npub fn build_ext<T>(n: u32, seed: T) -> Wrap<T>\nwhere\n    T: Copy,\n{\n    let mut out = Wrap { value: seed, tag: 0 };\n    for (a, b) in (0..=n).zip(0..=n) {\n        if a == 1 {\n            continue;\n        }\n        if a == 5 {\n            break;\n        }\n        out.tag += a + b;\n    }\n    out\n}\n\npub fn build_ext_call<T>(n: u32, seed: T) -> Wrap<T>\nwhere\n    T: Copy,\n{\n    let mut total = 0u32;\n    for (a, b) in (0..=n).zip(0..=n) {\n        total += a + b;\n        if total > 10 {\n            return make_wrap(seed, total);\n        }\n    }\n    make_wrap(seed, total + 1)\n}\n\npub fn build_ext_result<T, E>(n: u32, seed: T, err: E) -> Result<Wrap<T>, E>\nwhere\n    T: Copy,\n{\n    let mut total = 0u32;\n    for (a, b) in (0..=n).zip(0..=n) {\n        if a == 2 {\n            continue;\n        }\n        total += a + b;\n    }\n    if total > 20 {\n        return Err(err);\n    }\n    Ok(Wrap { value: seed, tag: total })\n}\n'

APP = 'pub fn use_ext(n: u32) -> u32 {\n    let w = ewdep::build_ext(n, 100u32);\n    w.tag + w.value\n}\n\npub fn use_ext_call(n: u32) -> u32 {\n    let w = ewdep::build_ext_call(n, 7u32);\n    w.tag + w.value\n}\n\npub fn use_ext_result(n: u32) -> u32 {\n    match ewdep::build_ext_result(n, 50u32, 9000u32) {\n        Ok(w) => w.tag + w.value,\n        Err(e) => e,\n    }\n}\n'

TEST = """namespace baport

test "machine_call_return" {
    assert use_ext(0u32) == 100u32
    assert use_ext(3u32) == 110u32
    assert use_ext(9u32) == 118u32
    assert use_ext_call(0u32) == 8u32
    assert use_ext_call(3u32) == 19u32
    assert use_ext_call(9u32) == 19u32
    assert use_ext_result(0u32) == 50u32
    assert use_ext_result(3u32) == 58u32
    assert use_ext_result(9u32) == 9000u32
}
"""


class MachineCallReturn(unittest.TestCase):
    def translate(self, tmp):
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
        out = root / "out"
        subprocess.run(CLI + [str(app / "Cargo.toml"), str(out)], capture_output=True, timeout=280)
        return out

    def test_machine_inline_call_returns_translate(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = self.translate(tmp)
            data = json.loads((out / "translation.json").read_text())
            by_name = {f["name"]: f for f in data["functions"]}
            for name in ["use_ext", "use_ext_call", "use_ext_result"]:
                self.assertIn(name, by_name)
                self.assertFalse(by_name[name].get("todo"), f"{name}: {by_name[name].get('todo')}")
            # The machine-inline path is genuinely exercised: the callee
            # bodies are expanded inside machine dispatch loops.
            port = (out / "port.blood").read_text()
            self.assertIn("baMbb", port)

    def test_differential_oracle(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = self.translate(tmp)
            (out / "mct.blood").write_text(TEST)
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
