import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedOwnershipTest(unittest.TestCase):
    def run_oracle(self, root, source):
        src = root / "oracle.rs"
        src.write_text(source)
        binary = root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", src, "-o", binary], check=True)
        return subprocess.check_output([binary], text=True)

    def port(self, root, source, assertions, *, count=1):
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
        with (port / "port.blood").open("a") as output:
            output.write(assertions)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors"], cwd=port, env=env, text=True,
        )
        self.assertTrue(json.loads(check)["ok"])
        tested = subprocess.check_output(
            ["blood", "test", "--engine", "native", "port.blood"], cwd=port, env=env, text=True,
        )
        self.assertIn(f"executed={count} passed={count}", tested)
        report = json.loads((port / "translation.json").read_text())
        return {v["name"]: v["todo"] for v in report["functions"]}

    def algorithms_source(self):
        source = Path(os.environ["BA_ALGORITHMS_SOURCE"]).resolve()
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pin)
        return source
