"""Exact slice::fill Clone/clone_from semantics."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed

APP = r'''
#[derive(Copy)]
pub struct Odd(pub u8);
impl Clone for Odd {
    fn clone(&self) -> Self { Odd(self.0 + 1) }
}
#[derive(Copy)]
pub struct Over(pub u8);
impl Clone for Over {
    fn clone(&self) -> Self { Over(self.0 + 10) }
    fn clone_from(&mut self, source: &Self) { self.0 = self.0 + source.0 + 20; }
}
#[derive(Copy)]
pub struct Seq(pub u8);
impl Clone for Seq {
    fn clone(&self) -> Self { Seq(self.0) }
    fn clone_from(&mut self, source: &Self) {
        if self.0 == 1 { panic!("clone order reached second slot") }
        self.0 = source.0 + 30;
    }
}
pub struct NoCopy(pub u8);
impl Clone for NoCopy {
    fn clone(&self) -> Self { NoCopy(self.0) }
}
pub fn fill_copy<T: Copy + Clone>(values: &mut [T], value: T) { values.fill(value) }
pub fn fill_odd(values: &mut [Odd], value: Odd) { fill_copy(values, value) }
pub fn fill_over(values: &mut [Over], value: Over) { fill_copy(values, value) }
pub fn fill_seq(values: &mut [Seq], value: Seq) { fill_copy(values, value) }
pub fn direct_odd(values: &mut [Odd], value: Odd) { values.fill(value) }
pub fn subslice_odd(values: &mut [Odd], value: Odd) { values[1..4].fill(value) }
pub fn fill_nocopy(values: &mut [NoCopy], value: NoCopy) { values.fill(value) }
'''

ORACLE = r'''
use app::{Odd, Over, Seq};
fn main() {
    let mut empty: Vec<Odd> = vec![];
    app::fill_odd(&mut empty, Odd(7));
    assert!(empty.is_empty());

    let mut one = vec![Odd(100)];
    app::fill_odd(&mut one, Odd(7));
    assert_eq!(one.iter().map(|x| x.0).collect::<Vec<_>>(), vec![7]);

    let mut odd = vec![Odd(100), Odd(101), Odd(102)];
    app::fill_copy(&mut odd, Odd(7));
    assert_eq!(odd.iter().map(|x| x.0).collect::<Vec<_>>(), vec![8, 8, 7]);

    let mut direct = vec![Odd(100), Odd(101), Odd(102)];
    app::direct_odd(&mut direct, Odd(3));
    assert_eq!(direct.iter().map(|x| x.0).collect::<Vec<_>>(), vec![4, 4, 3]);

    let mut sub = vec![Odd(90), Odd(100), Odd(101), Odd(102), Odd(91)];
    app::subslice_odd(&mut sub, Odd(5));
    assert_eq!(sub.iter().map(|x| x.0).collect::<Vec<_>>(), vec![90, 6, 6, 5, 91]);

    let mut over = vec![Over(100), Over(101), Over(102)];
    app::fill_over(&mut over, Over(1));
    assert_eq!(over.iter().map(|x| x.0).collect::<Vec<_>>(), vec![121, 122, 1]);

    let mut seq = vec![Seq(0), Seq(1), Seq(2)];
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app::fill_seq(&mut seq, Seq(1));
    })).is_err();
    assert!(panicked);
    assert_eq!(seq.iter().map(|x| x.0).collect::<Vec<_>>(), vec![31, 1, 2]);
}
'''

@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class SliceFillClone(unittest.TestCase):
    def test_clone_from_order_and_override(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package = root / "app"
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n')
            (package / "src/lib.rs").write_text(APP)
            (package / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=package, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, package / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["fill_copy", "fill_odd", "fill_over", "fill_seq", "direct_odd", "subslice_odd"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertIsNotNone(functions["fill_nocopy"]["todo"])
            text = (port / "port.blood").read_text()
            self.assertIn("BaTrait_std_clone_Clone.clone_from(mut values[baFillAt6]", text)
            self.assertIn("impl BaTrait_std_clone_Clone for Over", text)

            (port / "fill_test.blood").write_text(r'''namespace baport
test "slice fill clone_from semantics" {
    let empty: Vec<Odd> = []
    fill_odd(mut empty, Odd { field0: 7u8 })
    assert empty.len() == 0u64

    let one: Vec<Odd> = [Odd { field0: 100u8 }]
    fill_odd(mut one, Odd { field0: 7u8 })
    assert one[0].field0 == 7u8

    let generic: Vec<Odd> = [Odd { field0: 100u8 }, Odd { field0: 101u8 }, Odd { field0: 102u8 }]
    fill_copy<Odd>(mut generic, Odd { field0: 7u8 })
    assert generic[0].field0 == 8u8
    assert generic[1].field0 == 8u8
    assert generic[2].field0 == 7u8

    let instance: Vec<Odd> = [Odd { field0: 100u8 }, Odd { field0: 101u8 }, Odd { field0: 102u8 }]
    fill_copy__Odd(mut instance, Odd { field0: 7u8 })
    assert instance[0].field0 == 8u8
    assert instance[1].field0 == 8u8
    assert instance[2].field0 == 7u8

    let direct: Vec<Odd> = [Odd { field0: 100u8 }, Odd { field0: 101u8 }, Odd { field0: 102u8 }]
    direct_odd(mut direct, Odd { field0: 3u8 })
    assert direct[0].field0 == 4u8
    assert direct[1].field0 == 4u8
    assert direct[2].field0 == 3u8

    let sub: Vec<Odd> = [Odd { field0: 90u8 }, Odd { field0: 100u8 }, Odd { field0: 101u8 }, Odd { field0: 102u8 }, Odd { field0: 91u8 }]
    subslice_odd(mut sub, Odd { field0: 5u8 })
    assert sub[0].field0 == 90u8
    assert sub[1].field0 == 6u8
    assert sub[2].field0 == 6u8
    assert sub[3].field0 == 5u8
    assert sub[4].field0 == 91u8

    let over: Vec<Over> = [Over { field0: 100u8 }, Over { field0: 101u8 }, Over { field0: 102u8 }]
    fill_over(mut over, Over { field0: 1u8 })
    assert over[0].field0 == 121u8
    assert over[1].field0 == 122u8
    assert over[2].field0 == 1u8
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "fill_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "fill_panic_test.blood").write_text(r'''namespace baport
test "clone_from panic traps" {
    let values: Vec<Seq> = [Seq { field0: 0u8 }, Seq { field0: 1u8 }, Seq { field0: 2u8 }]
    fill_seq(mut values, Seq { field0: 1u8 })
}
''')
            trapped = subprocess.run(["blood", "test", "fill_panic_test.blood", "--engine", "native", "--db", root / "panic.db"], cwd=port, env=env, capture_output=True, text=True)
            panic_output = trapped.stdout + trapped.stderr
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", panic_output)

if __name__ == "__main__":
    unittest.main()
