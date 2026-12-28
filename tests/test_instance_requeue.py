import json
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

# str::chars takes &self, so a standalone instance can never render its
# signature. The rev() chain shape exceeds the machine-inline fallback, so
# the instance request captures the call before the iterator machinery can
# serve it - exactly the shortest_palindrome regression in the Rust crate.
# The stable negative decision plus dependent requeue must recover the
# pre-existing fallback in every requesting body.
SINGLE = '''
pub fn probe_rev(x: u32) -> u32 {
    let reversed: Vec<char> = "ab".chars().rev().collect();
    reversed.len() as u32 + x
}
'''

TWO_REQUESTERS = '''
pub fn probe_rev(x: u32) -> u32 {
    let reversed: Vec<char> = "ab".chars().rev().collect();
    reversed.len() as u32 + x
}

pub fn probe_rev_indirect(x: u32) -> u32 {
    probe_rev(x) + probe_rev(x / 2)
}
'''


def build_crate(root: Path, source: str) -> Path:
    app = root / "app"
    (app / "src").mkdir(parents=True)
    (app / "Cargo.toml").write_text(
        '[package]\nname = "rqapp"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (app / "src/lib.rs").write_text(source)
    return app / "Cargo.toml"


class InstanceRequeue(unittest.TestCase):
    def translate(self, root: Path, source: str):
        manifest = build_crate(root, source)
        out = root / "out"
        subprocess.run(CLI + [str(manifest), str(out)], capture_output=True, timeout=280)
        return json.loads((out / "translation.json").read_text()), out

    def check_probe(self, out, name, cases):
        test = out / "direct_test.blood"
        lines = "\n".join(f"    assert {name}({x}u32) == {y}u32" for x, y in cases)
        test.write_text("namespace baport\n\n" + f'test "diff" {{\n{lines}\n}}\n')
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--json", "--db", str(out / "dbt"), str(test)],
            capture_output=True,
            timeout=240,
            cwd=out,
            env={"PATH": "/home/ubuntu/.local/ba-tools:/usr/bin:/bin", "BLOOD_NO_VERDICT_CACHE": "1"},
        )
        report = json.loads(run.stdout)
        self.assertEqual(report.get("passed"), 1, run.stdout[:400])
        self.assertEqual(report.get("failed"), 0)

    def assert_no_dead_instances(self, data):
        dead = [
            i["name"]
            for i in data.get("instances", [])
            if "chars" in i["name"]
        ]
        self.assertEqual(dead, [], "failed instance must be pruned from output")

    def test_single_requester_recovers_iterator_fallback(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp), SINGLE)
            probe = next(f for f in data["functions"] if f["name"] == "probe_rev")
            self.assertIsNone(probe.get("todo"), probe.get("todo"))
            self.assert_no_dead_instances(data)
            self.check_probe(out, "probe_rev", [(0, 2), (5, 7), (40, 42)])

    def test_two_requesters_both_recover(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp), TWO_REQUESTERS)
            for name in ("probe_rev", "probe_rev_indirect"):
                fn = next(f for f in data["functions"] if f["name"] == name)
                self.assertIsNone(fn.get("todo"), f"{name}: {fn.get('todo')}")
            self.assert_no_dead_instances(data)
            # probe_rev_indirect(x) = (2 + x) + (2 + x/2)
            self.check_probe(out, "probe_rev_indirect", [(0, 4), (4, 10), (10, 19)])

    def test_no_duplicate_emission(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp), TWO_REQUESTERS)
            names = [f["name"] for f in data["functions"]]
            self.assertEqual(len(names), len(set(names)), "requeue must not duplicate")


if __name__ == "__main__":
    unittest.main()
