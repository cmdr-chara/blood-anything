"""Concrete-instance witnesses for parametric external impls.

The fixture uses real serde 1.0.219: full_visit has the exact serde_json
shape (Deserialize::deserialize static dispatch plus Result::map) with a
monomorphic error instantiation. Blood trait methods cannot be generic,
so the witness row for I128Deserializer<NumError> forwards to the
rendered instances rather than to parametric forwarders.
"""

import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

CLI = [
    "python3",
    "/tmp/ba-extwit/skills/blood-anything/scripts/ba.py",
    "translate",
    "--rustc",
]


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


class InstanceWitness(unittest.TestCase):
    def translate(self, root: Path):
        app = root / "app"
        shutil.copytree("/tmp/rsfix/app", app, ignore=shutil.ignore_patterns("target"))
        out = root / "out"
        subprocess.run(CLI + [str(app / "Cargo.toml"), str(out)], capture_output=True, timeout=280)
        return json.loads((out / "translation.json").read_text()), out

    def test_full_visit_chain_and_oracle(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp))
            for name in ["probe", "probe_generic", "probe_full", "probe_full2"]:
                probe = next((f for f in data["functions"] if f["name"] == name), None)
                self.assertIsNotNone(probe, name)
                self.assertIsNone(probe.get("todo"), f"{name}: {probe.get('todo')}")
            port = (out / "port.blood").read_text()
            # The witness row is keyed by the exact concrete instantiation,
            # and distinct error types yield distinct non-overlapping rows.
            self.assertIn(
                "impl BaTrait_serde_Deserializer<NumError> for Ext_serde__de__value__I128Deserializer<NumError>",
                port,
            )
            self.assertIn(
                "impl BaTrait_serde_Deserializer<NumError2> for Ext_serde__de__value__I128Deserializer<NumError2>",
                port,
            )
            check = subprocess.run(
                ["blood", "check", "port.blood"], capture_output=True, timeout=240, cwd=out,
                env=blood_env(),
            )
            self.assertIn(b"ok", check.stdout, check.stdout[:300] + check.stderr[:300])
            # The oracle is the real crate compiled by cargo.
            build = subprocess.run(
                ["cargo", "run", "--release", "--quiet", "--manifest-path",
                 str(Path(tmp) / "app" / "Cargo.toml")],
                capture_output=True, timeout=280,
            )
            self.assertEqual(build.returncode, 0, build.stderr.decode()[:200])
            cases = []
            cases2 = []
            for line in build.stdout.decode().strip().splitlines():
                parts = line.split()
                if parts[0] == "two":
                    cases2.append((int(parts[1]), int(parts[2])))
                else:
                    cases.append((int(parts[0]), int(parts[1])))
            self.assertEqual(len(cases), 10)
            self.assertEqual(len(cases2), 10)
            test = out / "oracle_test.blood"
            lines = "\n".join(f"    assert probe_full({x}u32) == {y}u32" for x, y in cases)
            lines += "\n" + "\n".join(f"    assert probe_full2({x}u32) == {y}u32" for x, y in cases2)
            test.write_text("namespace baport\n\n" + f'test "oracle" {{\n{lines}\n}}\n')
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", str(out / "dbt"), str(test)],
                capture_output=True, timeout=240, cwd=out,
                env=blood_env(),
            )
            report = json.loads(run.stdout)
            self.assertEqual(report.get("passed"), 1, run.stdout[:400])
            self.assertEqual(report.get("failed"), 0)
            self.assertGreaterEqual(report.get("executed", 0), 1)

    def test_missing_proof_stays_todo(self):
        # The generic form cannot use a concrete-instance witness: blood
        # trait methods are never generic, so the parametric chain must
        # stay a todo rather than emitting an unproven row.
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp))
            full = next((f for f in data["functions"] if f["name"] == "full_visit"), None)
            if full is not None:
                self.assertIsNotNone(full.get("todo"), "generic form must stay unproven")
            port = (out / "port.blood").read_text()
            self.assertNotIn("impl<E>", port)


if __name__ == "__main__":
    unittest.main()
