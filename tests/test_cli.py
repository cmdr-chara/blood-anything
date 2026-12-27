import json
import os
import shutil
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
        pair = report["cases"]["sample"]
        self.assertEqual(pair["paired_speedup"]["samples"], [
            x / y for x, y in zip(pair["original"]["samples_ns"], pair["blood"]["samples_ns"])
        ])
        self.assertIn("GATE PASS", self.call("gate"))

    def cli_package(self):
        sys.path.insert(0, str(BA.parent))
        try:
            from ba import package_manifest
        finally:
            sys.path.pop(0)
        (self.root / "package.blood").write_text(package_manifest("probe"))
        (self.root / "main.blood").write_text(r'''namespace probe

pub fn main() needs { std.sys.Stdio } fails { std.sys.IoError } {
    std.sys.Stdio.write_out("hello\n")?
}
''')

    @unittest.skipUnless(shutil.which("blood") and shutil.which("node")
                         and (os.getenv("BLOOD_WASM_LD") or shutil.which("wasm-ld")),
                         "Blood, wasm-ld and Node required")
    def test_wasi_command(self):
        self.cli_package()
        output = str(self.root / "test command.wasm")
        args = ["--entry", "probe.main", "--target", "wasi", "--output", output]
        self.unit["blood"] = json.loads(self.call("build", *args))["blood"]
        self.assertIn("already exists", self.call("build", *args, fail=True))
        (self.root / "original.py").write_text('import sys; sys.stdout.buffer.write(b"hello\\n")')
        self.save()
        self.call("record")
        self.call("diff")
        self.call("bench", "--runs", "2")
        self.unit["blood"][-1] = str(self.root / "missing.wasm")
        self.save()
        self.call("diff", fail=True)

    @unittest.skipUnless(shutil.which("blood"), "Blood required")
    def test_windows_target(self):
        self.cli_package()
        output = self.root / "program.exe"
        args = ["--entry", "probe.main", "--target", "windows-x64", "--output", str(output)]
        if os.name == "nt":
            argv = json.loads(self.call("build", *args))["blood"]
            self.assertEqual(subprocess.check_output(argv), b"hello\\n")
        else:
            report = json.loads(self.call("build", *args, "--emit-ir"))
            self.assertNotIn("blood", report)
            modules = list(output.glob("*.ll"))
            self.assertTrue(modules)
            for module in modules:
                self.assertIn('target triple = "x86_64-pc-windows-msvc"', module.read_text())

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

    @unittest.skipUnless(shutil.which("node"), "Node required for CPU profiling")
    def test_v8_hotspots(self):
        script = self.root / "work load.mjs"
        script.write_text("""
import fs from "node:fs";
function transform(text) {
    const end = performance.now() + 80;
    let n = 0;
    while (performance.now() < end) n++;
    return text + process.argv[2] + (n >= 0);
}
process.stdout.write(transform(fs.readFileSync(0, "utf8")));
""")
        self.unit["original"] = ["node", script.name, "arg"]
        self.save()
        self.call("record")
        self.call("hotspots")
        path = self.state / "example.hotspots.json"
        rows = json.loads(path.read_text())
        row = next(r for r in rows if r["function"] == "transform")
        self.assertEqual(row["line"], 3)
        self.assertEqual({r["file"] for r in rows}, {script.name})
        self.assertGreater(row["samples"], 0)
        self.assertGreater(row["self_s"], 0)
        self.assertNotIn("calls", row)
        script.write_text(script.read_text() + '\nif (process.execArgv.length) console.log("drift");')
        self.assertIn("profiled output drift", self.call("hotspots", fail=True))
        self.assertEqual(json.loads(path.read_text()), rows)

    def test_all_unseen_errors(self):
        code = "import sys; sys.exit(0 if sys.stdin.read() in ('','42\\n') else 1)"
        for side in ("original", "blood"):
            (self.root / (side + ".py")).write_text(code)
        self.call("record")
        self.assertIn("no successful unseen input", self.call("gate", fail=True))
