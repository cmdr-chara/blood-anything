import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed


def rust_oracle(root, calls, traps):
    # Check the same panic cases with overflow checks off.
    runner = root / "runner.rs"
    lines = ['include!("euclid.rs");', "fn main() {"]
    for call in calls:
        lines.append(f'println!("    assert {call} == {{}}", {call});')
    for call in traps:
        lines.append(f"assert!(std::panic::catch_unwind(|| {call}).is_err());")
    runner.write_text("\n".join([*lines, "}"]))
    binary = root / "runner"
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "-O", runner, "-o", binary], check=True)
    return subprocess.run([binary], capture_output=True, text=True, check=True).stdout


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EuclideanDivision(unittest.TestCase):
    def test_integer_methods(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "euclid.rs", root / "port"
            functions = ["""
pub fn effects() -> i64 {
    let mut n = 0;
    let mut x = -7i64;
    let q = { n = n * 10 + 1; x }.div_euclid({ n = n * 10 + 2; x = -3; x });
    let r = { n = n * 10 + 3; x }.rem_euclid({ n = n * 10 + 4; 2 });
    n * 100 + q * 10 + r
}
pub fn literals() -> i64 { i64::div_euclid(-7, 3) + i64::rem_euclid(7, 3) }
"""]
            calls = ["effects()", "literals()"]
            traps = []
            for ty in ("i8", "i16", "i32", "i64", "isize", "u8", "u16", "u32", "u64", "usize"):
                signed = ty.startswith("i")
                bits = sys.maxsize.bit_length() + 1 if ty.endswith("size") else int(ty[1:])
                limit = 1 << (bits - 1 if signed else bits)
                maximum = limit - 1
                pairs = [(0, 3), (7, 3), (maximum, 1), (maximum, maximum)]
                if signed:
                    minimum = -limit
                    pairs += [
                        (-7, 3), (7, -3), (-7, -3), (-6, -3),
                        (minimum, 1), (minimum, -3), (-1, minimum), (minimum, minimum),
                    ]
                for op in ("div_euclid", "rem_euclid"):
                    name = f"{op}_{ty}"
                    functions.append(
                        f"pub fn {name}(x: {ty}, y: {ty}) -> {ty} {{ x.{op}(y) }}\n"
                    )
                    calls.extend(f"{name}({x}, {y})" for x, y in pairs)
                    if ty in ("i64", "u64"):
                        traps.append(f"{name}(7, 0)")
                    if ty == "i64":
                        traps.append(f"{name}({minimum}, -1)")
            source.write_text("".join(functions))
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)

            checks = rust_oracle(root, calls, traps)
            tests = ["namespace baport", 'test "results" {', checks, "}"]
            for i, call in enumerate(traps):
                tests.append(f'test "trap{i}" {{ let v = {call}\n    assert v == v }}')
            (port / "euclid_test.blood").write_text("\n".join(tests) + "\n")
            subprocess.run(["blood", "check"], cwd=port, check=True)
            subprocess.run(["blood", "test", "results", "--engine", "native"], cwd=port, check=True)
            for i, call in enumerate(traps):
                with self.subTest(call=call):
                    run = subprocess.run(
                        ["blood", "test", f"trap{i}", "--engine", "native"],
                        cwd=port, capture_output=True, text=True,
                    )
                    self.assertNotEqual(run.returncode, 0)
                    self.assertIn("assertion_failed", run.stdout + run.stderr)
