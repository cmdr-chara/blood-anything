"""Parametric machine return: generic machine bodies move non-copy
parametric results through the option encoding, called both directly
and through concrete instances."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]

SOURCE = 'pub struct Wrap<T> {\n    pub value: T,\n    pub tag: u32,\n}\n\npub fn build_generic<T>(n: u32, seed: T) -> Wrap<T> {\n    let mut out = Wrap { value: seed, tag: 0 };\n    for (a, b) in (0..=n).zip(0..=n) {\n        if a == 1 {\n            continue;\n        }\n        if a == 5 {\n            break;\n        }\n        out.tag += a + b;\n    }\n    out\n}\n\npub fn build_generic_result<T, E>(n: u32, seed: T, err: E) -> Result<Wrap<T>, E> {\n    let mut total = 0u32;\n    for (a, b) in (0..=n).zip(0..=n) {\n        if a == 2 {\n            continue;\n        }\n        total += a + b;\n    }\n    if total > 20 {\n        return Err(err);\n    }\n    Ok(Wrap { value: seed, tag: total })\n}\n\npub fn use_generic(n: u32) -> u32 {\n    let w: Wrap<u32> = build_generic(n, 100);\n    w.tag + w.value\n}\n\npub fn use_generic_result(n: u32) -> u32 {\n    let r: Result<Wrap<u32>, u32> = build_generic_result(n, 50, 9000);\n    match r {\n        Ok(w) => w.tag + w.value,\n        Err(e) => e,\n    }\n}\n'

TEST = """namespace baport

test "parametric_machine_return" {
    assert use_generic(0u32) == 100u32
    assert use_generic(3u32) == 110u32
    assert use_generic(9u32) == 118u32
    assert use_generic_result(0u32) == 50u32
    assert use_generic_result(3u32) == 58u32
    assert use_generic_result(9u32) == 9000u32
    let direct: Wrap<u32> = build_generic<u32>(3u32, move 100u32)
    assert direct.tag + direct.value == 110u32
    let direct2: std.Result<Wrap<u32>, u32> = build_generic_result<u32, u32>(9u32, move 50u32, move 9000u32)
    match direct2 {
        .Ok(w) => assert w.tag + w.value == 0u32,
        .Err(e) => assert e == 9000u32,
    }
}
"""


class ParametricMachineReturn(unittest.TestCase):
    def translate(self, tmp):
        crate = Path(tmp) / "app"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "pgapp"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (crate / "src" / "lib.rs").write_text(SOURCE)
        out = Path(tmp) / "out"
        subprocess.run(CLI + [str(crate / "Cargo.toml"), str(out)], capture_output=True, timeout=280)
        return out

    def test_generic_machine_bodies_translate(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = json.loads((self.translate(tmp) / "translation.json").read_text())
            by_name = {f["name"]: f for f in data["functions"]}
            for name in ["build_generic", "build_generic_result", "use_generic", "use_generic_result"]:
                self.assertIn(name, by_name)
                self.assertFalse(by_name[name].get("todo"), f"{name}: {by_name[name].get('todo')}")

    def test_differential_oracle(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = self.translate(tmp)
            (out / "pgt.blood").write_text(TEST)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db",
                 str(Path(tmp) / "dbt"), "pgt.blood"],
                capture_output=True, cwd=out, timeout=280, env=env,
            )
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["failed"], 0)


if __name__ == "__main__":
    unittest.main()
