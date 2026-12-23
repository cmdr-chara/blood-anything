import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

BA = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts/ba.py"


class Workflow(unittest.TestCase):
    def call(self, cmd, *args, fail=False):
        result = subprocess.run(
            [sys.executable, str(BA), cmd, str(self.root), *args],
            input="",
            text=True,
            capture_output=True,
        )
        self.assertEqual(result.returncode, int(fail), result.stdout + result.stderr)
        self.assertNotIn("Traceback", result.stderr)
        return result.stdout + result.stderr

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.call("init")
        self.state = self.root / ".blood-anything"
        self.spec = self.state / "plan.json"
        self.plan = json.loads(self.spec.read_text())
        self.unit = self.plan["units"]["example"]
        for side in ["blood", "original"]:
            self.unit[side] = [sys.executable, side + ".py"]
            (self.root / (side + ".py")).write_text(
                "import sys; sys.stdout.buffer.write(sys.stdin.buffer.read())"
            )
        self.save()

    def save(self):
        self.spec.write_text(json.dumps(self.plan))

    def test_pass(self):
        self.call("record")
        self.call("diff")
        self.call("bench", "--runs", "2")
        report = json.loads((self.state / "example.bench.json").read_text())
        self.assertEqual(len(report["cases"]["sample"]["blood"]["samples_ns"]), 2)
        self.assertIn("GATE PASS", self.call("gate"))

    def test_analysis(self):
        (self.root / "Cargo.toml").touch()
        (self.root / "a.py").write_text("def hello(): pass")
        self.assertEqual(json.loads(self.call("projects"))["count"], 1)
        self.assertEqual(json.loads(self.call("analyze"))["items"][0]["symbols"], ["hello"])
        self.assertAlmostEqual(
            json.loads(self.call("worth-it", "--share", ".5", "--speedup", "2"))[
                "estimated_speedup"
            ],
            4 / 3,
        )

    def test_policy(self):
        cfg = self.state / "policy.json"
        cfg.write_text('{"min_cases":2,"max_median_ratio":1000}')
        self.call("go", "--runs", "2")
        self.assertIn("speedup", self.call("report"))
        (self.root / "blood.py").write_text(
            "import sys; data=sys.stdin.buffer.read(); sys.stdout.buffer.write(data)"
        )
        self.assertIn("stale benchmark", self.call("gate", fail=True))
        cfg.write_text('{"min_cases":3}')
        self.call("gate", fail=True)
        cfg.write_text('{"max_p95_ratio":0.000001}')
        self.call("go", "--runs", "2", fail=True)

    def test_rollout(self):
        opts = ["--unit", "example"]
        self.call("go", "--runs", "2")
        self.call("enable", *opts)
        self.assertEqual(json.loads(self.call("map"))["example"]["selected"], "blood")
        (self.root / "blood.py").write_text("print(1)")
        self.assertIn("falling back", self.call("route", *opts))
        self.call("disable", *opts)
        self.assertEqual(len(json.loads(self.call("log"))["example"]), 2)
        self.call("enable", *opts, fail=True)

    def test_challenges(self):
        opts = ["--unit", "example"]
        trace = self.root / "trace"
        trace.write_text('{"stdin":"abcd"}\n')
        self.call("shadow", *opts, "--trace", str(trace))
        (self.root / "blood.py").write_text("print('x')")
        self.call("fuzz", "--count", "2", fail=True)
        self.assertEqual(json.loads((self.state / "example.failure.json").read_text())["stdin"], "")
        self.call("replay", *opts, fail=True)
        self.call("shadow", *opts, "--trace", str(trace), fail=True)

    def test_contract_drift(self):
        self.call("record")
        (self.root / "blood.py").unlink()
        self.call("contract")
        self.call("drift")
        (self.root / "original.py").write_text("print(1)")
        self.call("drift", fail=True)
        self.assertIn("failure paths", self.call("obligations"))

    @unittest.skipUnless(sys.platform in ("linux", "darwin"), "requires POSIX")
    def test_handoff_profile(self):
        # Test our own executable. macOS can restrict copies of signed system binaries.
        source = self.root / "echo.c"
        source.write_text(
            "#include <stdio.h>\nint main(void){int c;while((c=getchar())!=EOF)putchar(c);return ferror(stdin);}"
        )
        binary = self.root / "echo-test"
        subprocess.run(["cc", source, "-o", binary], check=True)
        self.unit["blood"] = [str(binary)]
        self.save()
        self.call("record")
        self.call("profile")
        self.assertIn("peak_rss_bytes", (self.state / "example.profile.json").read_text())
        out = self.root / "delivery"
        self.call("handoff", "--unit", "example", "--output", str(out))
        self.assertTrue((out / "receipt.json").exists())
        self.call("handoff", "--unit", "example", "--output", str(out), fail=True)

    def test_mismatch(self):
        self.call("record")
        for code, field in [
            ('print("wrong")', "stdout"),
            ("import sys;sys.exit(2)", "exit"),
            ('import sys;print("oops",file=sys.stderr)', "stderr"),
        ]:
            (self.root / "blood.py").write_text(code)
            self.assertIn(field, self.call("gate", fail=True))

    def test_original_drift(self):
        self.call("record")
        (self.root / "original.py").write_text("print(1)")
        self.assertIn("original", self.call("diff", fail=True))

    def test_stale(self):
        self.call("record")
        self.unit["cases"].pop()
        self.save()
        self.assertIn("stale", self.call("gate", fail=True))

    def test_protect(self):
        self.call("init", fail=True)
        self.call("record")
        self.call("record", fail=True)
        self.call("record", "--replace")

    def test_unstable(self):
        (self.root / "original.py").write_text("import time;print(time.time_ns())")
        self.assertIn("unstable", self.call("record", fail=True))

    def test_timeout(self):
        (self.root / "original.py").write_text("import time;time.sleep(2)")
        self.assertIn("timed out", self.call("record", "--timeout", "0.1", fail=True))

    def test_empty(self):
        self.unit["cases"] = []
        self.save()
        self.call("gate", fail=True)
        self.plan["units"] = {}
        self.save()
        self.call("gate", fail=True)

    def test_all_units(self):
        self.plan["units"]["second"] = self.unit
        self.save()
        self.call("record", "--unit", "example")
        self.call("gate", "--unit", "example", fail=True)
        self.assertIn("second", self.call("gate", fail=True))

    def test_scan(self):
        (self.root / "not-run.blood").touch()
        self.assertEqual(json.loads(self.call("scan")), {"blood": 1, "py": 2})

    def test_duplicate(self):
        self.unit["cases"].append(self.unit["cases"][0])
        self.save()
        self.call("record", fail=True)

    def test_explore(self):
        opts = ["--unit", "example"]
        self.assertIn("6 sequences", self.call("explore", *opts))
        self.call("explore", *opts, "--depth", "10", fail=True)

    def test_app(self):
        trace = self.root / "requests.jsonl"
        row = dict(request=dict(method="GET", path="/"), response=dict(status=200, body="ok"))
        trace.write_text(json.dumps(row))
        opts = ["--trace", str(trace)]
        self.assertEqual(json.loads(self.call("app-inspect", *opts))["count"], 1)
        for side in ("original", "blood"):
            (self.root / (side + ".py")).write_text('print(\'{"status":200,"body":"ok"}\')')
        self.call("app-replay", *opts, "--unit", "example")
        row["response"]["status"] = 404
        trace.write_text(json.dumps(row))
        self.call("app-replay", *opts, "--unit", "example", fail=True)
        row["request"]["method"] = "POST"
        trace.write_text(json.dumps(row))
        self.call("app-inspect", *opts, fail=True)

    @unittest.skipUnless(sys.platform == "linux", "Linux RSS test")
    def test_rss(self):
        (self.root / "blood.py").write_text(
            "x=bytearray(32*1024*1024)\nimport sys;print(sys.stdin.read(),end='')"
        )
        self.call("record")
        self.call("profile")
        pair = json.loads((self.state / "example.profile.json").read_text())["empty"]
        self.assertGreater(
            pair["blood"]["peak_rss_bytes"], pair["original"]["peak_rss_bytes"] + 16 * 1024 * 1024
        )

    def test_gate_blocks_memorized_answers(self):
        (self.root / "original.py").write_text("import sys;print(len(sys.stdin.read()))")
        (self.root / "blood.py").write_text(
            'import sys;print({"":0,"42\\n":3}.get(sys.stdin.read(),999))'
        )
        self.call("record")
        self.call("diff")
        for cmd, args in [("gate", []), ("enable", ["--unit", "example"]), ("go", ["--runs", "2"])]:
            self.assertIn("unseen", self.call(cmd, *args, fail=True))
        self.call("replay", "--unit", "example", fail=True)
        self.assertFalse((self.state / "example.route.json").exists())

    def test_holdout(self):
        self.call("record")
        private = self.state / "example.holdout.json"
        private.write_text('[""]')
        self.assertIn("distinct", self.call("gate", fail=True))
        private.write_text('["specific"]')
        (self.root / "blood.py").write_text(
            "import sys; x=sys.stdin.buffer.read(); sys.stdout.buffer.write(b'oops' if x==b'specific' else x)"
        )
        self.assertIn("unseen-8", self.call("gate", fail=True))

    def test_hotspots(self):
        (self.root / "original.py").write_text(
            "import sys\ndef transform(data):\n return data\nsys.stdout.write(transform(sys.stdin.read()))"
        )
        self.call("record")
        self.call("hotspots")
        results = json.loads((self.state / "example.hotspots.json").read_text())
        self.assertEqual(next(r for r in results if r["function"] == "transform")["calls"], 2)

    def test_all_unseen_errors(self):
        code = "import sys; sys.exit(0 if sys.stdin.read() in ('','42\\n') else 1)"
        for side in ("original", "blood"):
            (self.root / (side + ".py")).write_text(code)
        self.call("record")
        self.assertIn("no successful unseen input", self.call("gate", fail=True))
