"""Native verification, including deliberate faults."""

import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET

from test_typed import installed

SCRIPTS = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts"
sys.path.insert(0, str(SCRIPTS))
from verification import sites  # noqa: E402
from body_coverage import forwarded_trap  # noqa: E402


class MutationSites(unittest.TestCase):
    def test_function_tokens(self):
        code = """
pub fn p(x: i32) -> bool requires x >= 0 ensures { r => r == true } {
    // x + true
    /* nested /* false */ < */
    let s = r###"true > false"###
    let t = "a != b"
    x <= 1 && true || false
}
test "unchanged" { assert p(0) == true }
"""
        self.assertEqual([m[0] for m in sites(code)], ["<=", "&&", "true", "||", "false"])


class ForwardedTraps(unittest.TestCase):
    def test_exact_forwarding_without_symbolized_caller(self):
        path = Path("port.blood")
        source = """namespace baport
pub fn f(x: u64) -> u64 {
    g(x)
}
pub fn g(x: u64) -> u64 {
    assert false
    x
}
"""
        active = {name: {"name": name} for name in ("f", "g", "other")}
        detail = "blood trap: assertion_failed in baport:baport.g at port.blood:6"
        self.assertTrue(forwarded_trap({path: source}, active, "f", detail))
        self.assertFalse(forwarded_trap({path: source}, active, "f", detail.replace(".g", ".other")))
        self.assertFalse(forwarded_trap({path: source.replace("g(x)", "g(x + 1)")}, active, "f", detail))
        self.assertFalse(forwarded_trap({path: source.replace("g(x)", "assert x != 0\n    g(x)")}, active, "f", detail))
        self.assertFalse(forwarded_trap({path: source.replace("g(x)", "f(x)")}, active, "f", detail))


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustc"), "native tools required")
class Verification(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def cli(self, *args, ok=True):
        run = subprocess.run(
            [sys.executable, "-I", SCRIPTS / "ba.py", *args],
            capture_output=True,
            timeout=120,
            text=True,
        )
        self.assertEqual(run.returncode, 0 if ok else 1, run.stderr + run.stdout)
        self.assertNotIn("Traceback", run.stderr)
        if not run.stdout:
            return run.stderr
        return json.loads(run.stdout.splitlines()[-1])

    def translate(self, code, *flags):
        src = self.root / "input.rs"
        src.write_text(code)
        self.cli("translate", src, self.port, "--verify", "--count", "4", *flags)

    @unittest.skipUnless(installed(), "requires the pinned rustc-dev nightly")
    def test_body_coverage(self):
        self.translate(
            "pub fn identity<T: Copy>(x:T)->T{x}\n"
            "pub fn relay<T: Copy>(x:T)->T{identity(x)}\n"
            "pub fn caller(x:u32)->u32{relay(x)}\n",
            "--rustc",
        )
        source = self.root / "input.rs"
        oracle = self.root / "oracle.rs"
        oracle.write_text(r'''
include!("input.rs");
fn main() {
    print!("[");
    for (index, (symbol, call, expected)) in [
        ("identity", "identity<u32>(move x)", identity(7u32)),
        ("relay", "relay<u32>(move x)", relay(7u32)),
        ("identity__u32", "identity__u32(x)", identity(7u32)),
    ].iter().enumerate() {
        if index > 0 { print!(","); }
        print!(r#"{{"symbol":"{symbol}","kind":"value","body":"let x = 7u32\nassert {call} == {expected}u32"}}"#);
    }
    println!("]");
}
''')
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", oracle, "-o", binary], check=True)
        report = self.cli("body-coverage", self.port, "--source", source,
                          "--rust-tests", binary, "--probe", "relay__u32")
        self.assertEqual(report["totals"]["functions"]["compared"], 3)
        self.assertEqual(report["totals"]["instances"]["compared"], 1)
        bodies = report["bodies"]
        self.assertTrue(bodies["identity"]["generic"])
        self.assertEqual(len(bodies["identity"]["reached_by"]), 2)
        self.assertEqual(bodies["relay__u32"]["reached_by"], ["baport.ba_replay"])
        self.assertEqual(bodies["relay__u32"]["comparisons"], {})
        self.assertEqual(bodies["caller"]["comparisons"]["baport.ba_replay"]["samples"], 4)
        self.assertIn("unknown or blocked", self.cli(
            "body-coverage", self.port, "--probe", "absent", ok=False))

        repro = self.root / "failures" / "repro"
        self.assertIn("requires --rust-tests", self.cli(
            "body-coverage", self.port, "--repro", repro, ok=False))
        args = ("body-coverage", self.port, "--rust-tests", binary, "--repro", repro)
        self.assertIn("outside the port", self.cli(
            *args[:-1], self.port / "example", ok=False))
        self.cli(*args)
        self.assertFalse(repro.exists())
        module = self.port / "module.blood"
        before = module.read_text()
        faulty = before.replace("fn identity__u32(x: u32) -> u32 {\n    x\n",
                                "fn identity__u32(x: u32) -> u32 {\n    42u32\n")
        self.assertNotEqual(before, faulty)
        module.write_text(faulty)
        self.assertIn("reproducer saved", self.cli(*args, ok=False))
        case = json.loads((repro / "case.json").read_text())
        self.assertEqual(case["observation"]["symbol"], "identity__u32")
        self.assertEqual(case["test"], "baport.ba_observation_2")
        self.assertEqual(case["environment"]["BLOOD_NO_VERDICT_CACHE"], "1")
        self.assertNotIn("fn relay", (repro / "module.blood").read_text())
        replay = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", ".replay-db",
             "ba_observations_baport.blood"], cwd=repro, capture_output=True, text=True,
        )
        self.assertNotEqual(replay.returncode, 0)
        self.assertIn("picked=1 executed=1 passed=0 failed=1", replay.stdout + replay.stderr)
        self.assertIn(case["failure"].strip(), replay.stdout + replay.stderr)
        self.assertIn("directory exists", self.cli(*args, ok=False))
        self.assertEqual(module.read_text(), faulty)

    def test_replay(self):
        self.translate("pub fn twice(x:i32)->i32 { x + x }")
        path = self.port / "port.blood"
        before = path.read_bytes()
        report = self.cli("calibrate", self.port)
        self.assertEqual(report["samples"], 4)
        self.assertEqual(report["baseline"]["executed"], 1)
        self.assertIn("assert failed", report["induced"]["failures"]["baport.ba_replay"])
        report = self.cli("mutate", self.port, "--strict")
        self.assertEqual(report["detected"], 1)
        self.assertEqual(path.read_bytes(), before)
        self.assertFalse((self.port / "ba_replay.blood").exists())
        path.write_bytes(before.replace(b"+", b"-"))
        report = self.cli("mutate", self.port, ok=False)
        self.assertIn("baport.ba_replay", report["baseline"]["failures"])
        self.assertNotIn("mutants", report)

    def test_native_mutants(self):
        self.port.mkdir()
        (self.port / "package.blood").write_text('Package { name: "logic" }\n')
        path = self.port / "port.blood"
        path.write_text("""namespace logic
pub fn valid(x: i32) -> bool { x < 4 && true }
pub fn neg(x: i32) -> i32 { -x }
test "positive" { assert valid(2) }
""")
        output = self.root / "fail"
        report = self.cli("mutate", self.port, "--strict", "--output", output, ok=False)
        self.assertEqual(ET.parse(output / "junit.xml").getroot().get("failures"), "3")
        self.assertIn("fail", ET.parse(output / "badge.svg").getroot().get("aria-label"))
        self.assertEqual(
            [row["status"] for row in report["mutants"]],
            ["survived", "survived", "detected", "inconclusive"],
        )
        self.assertEqual(report["mutants"][2]["executed"], 1)
        self.assertEqual(report["mutants"][3]["executed"], 0)
        self.assertEqual(self.cli("mutate", self.port, "--limit", "1")["survived"], 1)
        path.write_text("namespace logic\npub fn one() -> i32 { 1 }\n")
        self.assertEqual(self.cli("verify", self.port, ok=False)["baseline"]["executed"], 0)

    def test_receipt(self):
        self.translate("pub fn twice(x:i32)->i32 { x + x }")
        output = self.root / "receipt"
        report = self.cli("verify", self.port, "--output", output)
        self.assertEqual(json.loads((output / "report.json").read_text()), report)
        self.assertEqual(ET.parse(output / "junit.xml").getroot().get("tests"), "1")
        self.assertEqual(
            self.cli("verify", self.port, "--check-report", output)["status"], "CURRENT"
        )
        self.assertIn(
            "stale",
            self.cli("verify", self.port, "--check-report", output, "--shuffle", "0", ok=False),
        )
        scripts = self.root / "scripts"
        shutil.copytree(SCRIPTS, scripts, ignore=shutil.ignore_patterns("__pycache__"))
        with (scripts / "verification.py").open("a") as code:
            code.write("\n# changed\n")
        check = subprocess.run(
            [
                sys.executable,
                "-I",
                scripts / "ba.py",
                "verify",
                self.port,
                "--check-report",
                output,
            ],
            text=True,
            capture_output=True,
        )
        self.assertEqual(check.returncode, 1)
        self.assertIn("stale", check.stderr)
        (self.port / "extra.blood").write_text("namespace baport\n")
        self.assertIn("stale", self.cli("verify", self.port, "--check-report", output, ok=False))

    @unittest.skipUnless(sys.platform in ("linux", "darwin"), "requires a POSIX toolchain")
    def test_against(self):
        self.translate("pub fn twice(x:i32)->i32 { x + x }")
        compiler = Path(shutil.which("blood")).resolve()
        self.cli("verify", self.port, "--against", compiler, ok=False)
        second = self.root / "blood"
        shutil.copy2(compiler, second)
        (self.root / "std-store").symlink_to(compiler.parent / "std-store")
        report = self.cli("verify", self.port, "--against", second)
        self.assertEqual(report["against"]["executed"], 1)
        self.assertEqual(report["baseline"]["tests"], report["against"]["tests"])
        second.write_text("""#!/bin/sh
if [ "$1" = test ]; then
    echo 'test "broken" { assert false }' >> port.blood
fi
exec blood "$@"
""")
        bad = self.cli("verify", self.port, "--against", second, ok=False)
        self.assertEqual(bad["baseline"]["executed"], 1)
        self.assertIn("baport.broken", bad["against"]["failures"])

    def test_independent_domains(self):
        self.translate("pub fn under(x:i32, y:i32) -> i32 { if x < 7 { y } else { 0 } }")
        inputs = self.root / "cases.json"
        inputs.write_text('[{"function":"under","args":[8,9]}]')
        report = self.cli(
            "verify",
            self.port,
            "--cases",
            inputs,
            "--exhaustive",
            "-1",
            "1",
            "--boundaries",
            "--shuffle",
            "23",
        )
        self.assertEqual(
            report["origins"], dict(recorded=4, independent=1, exhaustive=9, boundary=6)
        )
        self.assertEqual(report["reordered"], 20)
        inputs.write_text('[{"function":"under","args":[1,1]}]')
        self.assertIn("distinct", self.cli("verify", self.port, "--cases", inputs, ok=False))
        self.assertIn(
            "excessive", self.cli("verify", self.port, "--exhaustive", "-99", "99", ok=False)
        )
        path = self.port / "port.blood"
        path.write_text(path.read_text().replace("< 7", "< 6"))
        self.cli("verify", self.port)
        self.assertIn("ba_replay", str(self.cli("verify", self.port, "--boundaries", ok=False)))
        self.assertIn(
            "ba_replay", str(self.cli("verify", self.port, "--exhaustive", "5", "7", ok=False))
        )

    def lock(self, action, data, name="rules"):
        spec = self.root / f"{name}.json"
        lock = self.root / f"{name}.lock"
        spec.write_text(json.dumps(data))
        self.cli(
            action,
            spec,
            "--sha256",
            hashlib.sha256(spec.read_bytes()).hexdigest(),
            "--output",
            lock,
        )
        return lock

    def test_reviewed_contracts(self):
        self.translate("pub fn twice(x:i32)->i32 { x + x }")
        draft = self.root / "draft.json"
        result = self.cli("infer", self.port, "--output", draft)
        self.assertEqual(result["status"], "DRAFT")
        self.assertIn(
            "reviewed digest",
            self.cli(
                "approve", draft, "--sha256", "0", "--output", self.root / "bad.lock", ok=False
            ),
        )
        self.cli("verify", self.port, "--contracts", draft, ok=False)
        rules = json.loads(draft.read_text())
        lock = self.lock("approve", rules)
        self.assertEqual(self.cli("verify", self.port, "--contracts", lock)["contracts"], ["twice"])
        report = self.cli("verify", self.port, "--contracts", lock, "--threshold", "3", ok=False)
        self.assertIn("requires_violation", str(report))
        rules["rules"]["twice"]["ensures"] = "r < 0"
        bad = self.lock("approve", rules, "bad")
        self.assertIn(
            "ensures_violation", str(self.cli("verify", self.port, "--contracts", bad, ok=False))
        )
        harness = self.port / "verify.rs"
        harness.write_text(harness.read_text().replace("twice(2i32)", "twice(3i32)"))
        self.assertIn("stale", self.cli("verify", self.port, "--contracts", lock, ok=False))

    def test_frozen_function(self):
        lock = self.lock(
            "freeze",
            dict(
                namespace="calc",
                functions={"odd": dict(args=["i32"], result="bool")},
                rules={"odd": dict(requires="x0 >= 0", ensures="r == (x0 == 1)")},
                examples=[dict(function="odd", args=[1], expected=True)],
            ),
        )
        self.port.mkdir()
        (self.port / "package.blood").write_text('Package { name: "calc" }\n')
        path = self.port / "port.blood"
        path.write_text("namespace calc\npub fn odd(x:i32) -> bool { x % 2 == 1 }\n")
        self.cli("verify", self.port, "--spec", lock)
        self.cli("calibrate", self.port, "--spec", lock)
        path.write_text(path.read_text().replace("== 1", "== 0"))
        self.assertIn(
            "ensures_violation", str(self.cli("verify", self.port, "--spec", lock, ok=False))
        )
        lock.write_text(lock.read_text().replace("true", "false"))
        self.assertIn("changed", self.cli("verify", self.port, "--spec", lock, ok=False))

    def test_frozen_cli(self):
        lock = self.lock(
            "freeze",
            dict(
                kind="cli",
                rules={"ok": dict(exit=0, stderr="")},
                examples=[dict(rule="ok", args=[], stdin="", stdout="hello\n")],
            ),
        )
        self.port.mkdir()
        (self.port / "package.blood").write_text('Package { name: "calc", entry: "calc.main" }\n')
        path = self.port / "main.blood"
        path.write_text("""namespace calc
pub fn main() needs { std.sys.Stdio } fails { std.sys.IoError } {
    std.sys.Stdio.write_out("hello\\n")?
}
""")
        report = self.cli("calibrate", self.port, "--spec", lock)
        self.assertIn("different exit, stdout, stderr", str(report["induced"]))
        path.write_text(path.read_text().replace("hello", "Hello"))
        self.assertIn(
            "different stdout", str(self.cli("verify", self.port, "--spec", lock, ok=False))
        )
