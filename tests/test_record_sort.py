"""Preserve Rust's unstable order on equal keys in Kruskal and job sequencing."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed

SOURCE = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones/Rust")) / "src"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RecordSort(unittest.TestCase):
    def run_ok(self, cmd, path):
        run = subprocess.run(cmd, cwd=path, text=True, capture_output=True,
                             env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
        self.assertEqual(run.returncode, 0, (run.stderr + run.stdout)[-1400:])
        return run.stdout

    @unittest.skipUnless(SOURCE.is_dir(), "requires the pinned TheAlgorithms/Rust checkout")
    def test_graph_and_schedule(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            shutil.copy(SOURCE / "graph/disjoint_set_union.rs", root / "graph.rs")
            shutil.copy(SOURCE / "greedy/job_sequencing.rs", root / "jobs.rs")
            (root / "mst.rs").write_text(
                (SOURCE / "graph/minimum_spanning_tree.rs").read_text() + """
impl Edge {
    pub fn parts(&self) -> (usize, usize, usize) {
        (self.source, self.destination, self.cost)
    }
}
""")
            shutil.copy(Path(__file__).with_name("record_sort_oracle.rs"), root / "main.rs")
            self.run_ok(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", "main.rs"], root)
            checks = self.run_ok([root / "main"], root)
            port = root / "port"
            self.run_ok([*CLI, SOURCE.parent / "Cargo.toml", port], root)
            (port / "order_test.blood").write_text(checks)
            self.run_ok(["blood", "check", "--all-errors"], port)
            log = self.run_ok(["blood", "test", "--engine", "native", "order_test.blood"], port)
            self.assertIn("executed=36 passed=36 failed=0 skipped=0 refused=0", log)

    def test_only_direct_fields_and_standard_reverse(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "lib.rs"
            path.write_text("""
#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct Reverse(u32);
pub struct Row { key: u32, other: u32 }
pub struct Tuple(u32, u32);
pub fn tuple(mut v: Vec<Tuple>) { v.sort_unstable_by_key(|r| r.1); }
pub fn asc(mut v: Vec<Row>) { v.sort_unstable_by_key(|r| r.key); }
pub fn desc(mut v: Vec<Row>) { v.sort_unstable_by_key(|r| std::cmp::Reverse(r.other)); }
pub fn fake(mut v: Vec<Row>) { v.sort_unstable_by_key(|r| Reverse(r.key)); }
pub fn captured(mut v: Vec<Row>, n: &mut u32) {
    v.sort_unstable_by_key(|r| { *n += 1; r.key });
}
""")
            port = root / "port"
            self.run_ok([*CLI, path, port], root)
            self.run_ok(["blood", "check", "--all-errors"], port)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual({f["name"] for f in report["functions"] if f["todo"]},
                             {"fake", "captured"})
