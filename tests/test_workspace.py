import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
S = ROOT / "skills/blood-anything/scripts"
sys.path.insert(0, str(S))
from migrate import provider_command

AST = importlib.util.find_spec("tree_sitter_rust") and importlib.util.find_spec("tree_sitter")
NATIVE = AST and shutil.which("blood") and shutil.which("rustc")


class Tools(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.src = self.root / "src"
        self.out = self.root / "cache"
        shutil.copytree(ROOT / "examples/workspace", self.src)

    def cli(self, *args, ok=True):
        result = subprocess.run(
            [sys.executable, S / "ba.py", *args],
            capture_output=True,
            text=True,
            timeout=180,
        )
        self.assertEqual(result.returncode, 0 if ok else 1, result.stderr + result.stdout)
        self.assertNotIn("Traceback", result.stderr)
        return json.loads(result.stdout.strip().splitlines()[-1])

    @unittest.skipUnless(AST, "requires Tree-sitter")
    def test_graph(self):
        rows = self.cli("workspace", self.src)["files"]
        self.assertEqual(rows[2]["closure"], ["math", "prices"])
        (self.src / "math.rs").write_text("pub fn twice(x:i32)->i32 { crate::prices::price(x) }")
        rows = self.cli("workspace", self.src)["files"]
        self.assertIn("cyclic", rows[1]["reason"])
        self.assertEqual(rows[3]["status"], "planned")
        (self.src / "math.rs").unlink()
        self.assertTrue(
            all(r["status"] == "blocked" for r in self.cli("workspace", self.src)["files"])
        )

    @unittest.skipUnless(NATIVE, "requires Rust and Blood")
    def test_workspace(self):
        def run(ok=True):
            result = self.cli(
                "workspace",
                self.src,
                "--output",
                self.out,
                "--count",
                "8",
                "--jobs",
                "2",
                ok=ok,
            )
            self.assertEqual(json.loads((self.out / "report.json").read_text()), result)
            return result

        r = run()
        self.assertEqual(r["verified_units"], 3)
        self.assertEqual(r["verified_percent"], 100)
        self.assertEqual([x["status"] for x in run()["files"][1:]], ["cached"] * 3)
        (self.src / "math.rs").write_text("pub fn twice(x:i32)->i32{x*2}")
        updated = run()["files"]
        self.assertEqual([x["status"] for x in updated[1:]], ["verified", "verified", "cached"])
        (self.out / updated[1]["artifact"] / "package/port.blood").write_text("edited")
        self.assertEqual(run(False)["files"][1]["status"], "failed")

    @unittest.skipUnless(NATIVE, "requires Rust and Blood")
    def test_edge_batch(self):
        source = self.root / "edge.rs"
        source.write_text(
            "fn keep<T,U>(x:T, other:U)->T{x}\npub fn ident(x:u64)->u64{keep::<u64,i32>(x,0)}"
        )
        report = self.cli(
            "translate", source, self.out, "--edges", "--ast", "--bench", "--count", "8"
        )
        self.assertTrue(report["edges"])
        self.assertIn("u64::MAX", (self.out / "verify.rs").read_text())
        times = json.loads((self.out / "timings.json").read_text())
        self.assertEqual(len(times["functions"]["ident"]["blood_batch"]), 11)

    def test_labels(self):
        for kind, snippet in {
            "react": "<p>First</p>",
            "flutter": "Text('First')",
            "compose": 'Text(text = "First")',
            "rune": 'Text::new("First")',
        }.items():
            src = self.root / "view"
            src.write_text(snippet)
            out = self.root / kind
            data = self.cli("lab", "ui", kind, src, out)
            self.assertEqual(data["labels"], [dict(line=1, text="First")])
            if shutil.which("blood") and kind == "react":
                subprocess.run(["blood", "test"], cwd=out, check=True, timeout=60)

    @unittest.skipUnless(importlib.util.find_spec("PIL"), "requires Pillow")
    def test_visual(self):
        from PIL import Image

        im = Image.new("RGBA", (10, 10), (0, 0, 0, 255))
        a, b = self.root / "a.png", self.root / "b.png"
        im.save(a)
        im.putpixel((1, 2), (4, 0, 0, 255))
        im.save(b)
        cmd = ("lab", "visual", a, b)
        self.assertEqual(self.cli(*cmd, ok=False)["changed_pixels"], 1)
        self.assertTrue(self.cli(*cmd, "--tolerance", "4")["ok"])
        self.assertTrue(
            self.cli(*cmd, "--fraction", "0.01", "--output", self.root / "mask.png")["ok"]
        )

    def test_providers(self):
        self.assertIn("read-only", provider_command("codex"))
        self.assertIn("--no-session-persistence", provider_command("claude"))
        self.assertEqual(provider_command("opencode")[:2], ["opencode", "run"])

    def test_property(self):
        self.cli_plan()
        result = subprocess.run(
            [
                sys.executable,
                S / "ba.py",
                "fuzz",
                self.root,
                "--property",
                "idempotent",
                "--count",
                "2",
            ],
            text=True,
            capture_output=True,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("not idempotent", result.stderr)
        replay = subprocess.run(
            [sys.executable, S / "ba.py", "replay", self.root, "--unit", "example"],
            text=True,
            capture_output=True,
        )
        self.assertIn("not idempotent", replay.stderr)

    def cli_plan(self):
        subprocess.run([sys.executable, S / "ba.py", "init", self.root], check=True)
        path = self.root / ".blood-anything/plan.json"
        plan = json.loads(path.read_text())
        for side in ["original", "blood"]:
            plan["units"]["example"][side] = [
                sys.executable,
                "-c",
                "import sys; sys.stdout.buffer.write(sys.stdin.buffer.read()+b'x')",
                side,
            ]
        path.write_text(json.dumps(plan))

    @unittest.skipUnless(NATIVE and sys.platform == "linux", "local executable stub on Linux")
    def test_provider_adapter(self):
        import os

        src = self.root / "provider.rs"
        src.write_text("pub fn twice(x:i32)->i32{x.checked_add(x).unwrap()}")
        fake = self.root / "codex"
        fake.write_text("""#!/usr/bin/env python3
import sys,json
assert "read-only" in sys.argv
request=json.load(sys.stdin)
assert request["attempt"]==1 and "seed" not in request
print(chr(96)*3+'blood')
print('namespace baport')
print('pub fn twice(x: i32) -> i32 { x + x }')
print(chr(96)*3)
""")
        fake.chmod(0o700)
        env = dict(os.environ, PATH=str(self.root) + os.pathsep + os.environ["PATH"])
        cmd = [
            sys.executable,
            S / "ba.py",
            "migrate",
            src,
            self.out,
            "--provider",
            "codex",
            "--count",
            "4",
        ]
        denied = subprocess.run(
            cmd + ["--context-limit", "5"], capture_output=True, text=True, env=env
        )
        self.assertIn("exceeds context limit", denied.stderr)
        run = subprocess.run(cmd, capture_output=True, text=True, env=env, timeout=120)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(json.loads(run.stdout)["parser"], "proposal")
