"""Differential checks of a stored FnMut and the mapped iterator's own fold."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed
from tests.test_position_fold_routing_real_port import (
    ITERTOOLS, ORACLE_MAIN, WITNESSES, case_inputs,
)

ORACLE = ORACLE_MAIN.partition("fn main()")[0] + r"""
fn main() {
    for data in [
        vec![], vec![7], vec![1, 2], vec![1, 2, 3], vec![2, 2, 2],
        vec![1, 3, 3, 2], vec![5, 4, 3, 2, 1], vec![1, 4, 2, 0, 3, 1],
        vec![7, 0, 4, 1, 2, 6, 3], vec![0, 3, 1, 4, 2, 0, 3, 1],
    ] {
        for method in ["min", "max", "minmax"] {
            let iter = Rev { data: data.clone(), pos: 0 };
            let mut visits = vec![];
            let key = |x| {
                visits.push(x);
                (visits.len() as u64 * 2 + x) % 5
            };
            use itertools::MinMaxResult::*;
            let value = match method {
                "min" => enc(iter.position_min_by_key(key)),
                "max" => enc(iter.position_max_by_key(key)),
                _ => match iter.position_minmax_by_key(key) {
                    NoElements => 999,
                    OneElement(a) => 100 + a as u64,
                    MinMax(a,b) => (10 * a + b) as u64,
                },
            };
            println!("[{data:?}, \"{method}\", {visits:?}, {value}]");
        }
    }
}
"""


def comparison(index, data, method, visits, value):
    expression = (
        "match move result { .NoElements => 999u64, .OneElement { field0: i } => 100u64 + i, "
        ".MinMax { field0: i, field1: j } => i * 10u64 + j }" if method == "minmax" else "enc(move result)"
    )
    return f"""
test "projection {index} {method}" {{
    let iter = Rev {{ data: {data}, pos: 0 }}
    let key = Project {{ calls: 0, visits: {visits} }}
    let result = position_{method}_by_key<u64, Rev, u64, Project, BaMapState<Rev, Project>>(move iter, move key)
    let encoded = {expression}
    assert encoded == {value}u64
}}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MappedTerminal(unittest.TestCase):
    def run_ok(self, cmd, path):
        run = subprocess.run(cmd, cwd=path, text=True, capture_output=True,
                             env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
        self.assertEqual(run.returncode, 0, (run.stderr + run.stdout)[-1400:])
        return run.stdout

    @unittest.skipUnless(ITERTOOLS.is_dir(), "requires pinned itertools")
    def test_positions(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "map-oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\nitertools = {{ path = "{ITERTOOLS.as_posix()}" }}\n')
            raw = self.run_ok(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], root)
            cases = [json.loads(line) for line in raw.splitlines()]
            self.assertEqual(len(cases), 30)
            self.assertTrue(any(x != v for x, method, v, _ in cases if method == "max"))
            self.assertTrue(all(x == v for x, method, v, _ in cases if method == "minmax"))

            port = root / "port"
            self.run_ok([*CLI, ITERTOOLS / "Cargo.toml", port], root)
            (port / "base.blood").write_text(WITNESSES.replace("CASEINPUTS", case_inputs()))
            (port / "mapped.blood").write_text(
                Path(__file__).with_name("mapped_terminal.blood").read_text())
            tests = [comparison(i, *case) for i, case in enumerate(cases)]
            (port / "map_test.blood").write_text("namespace baport\n" + "".join(tests))
            self.run_ok(["blood", "check", "--all-errors"], port)
            log = self.run_ok(["blood", "test", "--engine", "native", "map_test.blood"], port)
            self.assertIn("executed=30 passed=30 failed=0 skipped=0 refused=0", log)

    def test_mapped_override_does_not_call_default(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text("""
pub trait Tools: Iterator + Sized {
    fn first(mut self) -> bool { self.next().is_some() }
    fn projected<K, F: FnMut(Self::Item) -> K>(self, f: F) -> bool {
        self.map(f).first()
    }
}
impl<I, F> Tools for std::iter::Map<I, F> where Self: Iterator {
    fn first(self) -> bool { false }
}
""")
            port = root / "out"
            self.run_ok([*CLI, source, port], root)
            self.run_ok(["blood", "check", "--all-errors"], port)
            self.assertNotIn("BaMapIterator", (port / "port.blood").read_text())
