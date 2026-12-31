"""Rust's unstable permutation and pretty Debug output for float tuples."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_print_services import capture
from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
SOURCE = CHECKOUT / "src/dynamic_programming/fractional_knapsack.rs"

# The same layout as the input matters to the unstable sort. Record comparisons
# separately, without adding sequence numbers to the elements.
ORACLE = r'''
fn main() {
    let mut reordered = false;
    for (capacity, weights, values) in [
        (10., vec![], vec![]),
        (10., vec![30.], vec![500.]),
        (50., vec![10., 20., 30.], vec![60., 100., 120.]),
        (60., vec![40., 10., 20., 24.], vec![280., 100., 120., 120.]),
        (36., vec![10., 11., 12., 4., 2.], vec![20., 22., 24., 6., 2.]),
        (2., vec![1., 2., 4.], vec![-0., 1.]),
        (0., vec![1., 2.], vec![4., 2., 7.]),
        (128., (1..=35).map(f64::from).collect(),
               (1..=35).map(|i| f64::from(i * (i % 5))).collect()),
    ] {
        let input: Vec<(f64, f64)> = weights.iter().zip(&values).map(|(&w, v)| (w, v/w)).collect();
        let pos = |x: &(f64, f64)| input.iter().position(|v| v.0 == x.0).unwrap();
        let mut rows = input.clone();
        let mut trace = Vec::new();
        rows.sort_unstable_by(|a, b| {
            let cmp = b.1.partial_cmp(&a.1).unwrap();
            trace.push([pos(a), pos(b), (cmp as i32 + 1) as usize]);
            cmp
        });
        let order: Vec<_> = rows.iter().map(pos).collect();
        reordered |= rows.windows(2).any(|p| p[0].1 == p[1].1 && pos(&p[0]) > pos(&p[1]));
        let result = candidate::fractional_knapsack(capacity, weights.clone(), values.clone());
        println!("[{capacity:?}, {weights:?}, {values:?}, {trace:?}, {order:?}, {}]", result.to_bits());
    }
    assert!(reordered);
    std::panic::set_hook(Box::new(|_| {}));
    let failed = std::panic::catch_unwind(|| candidate::fractional_knapsack(
        1., vec![1., 2.], vec![3., f64::NAN]));
    assert!(failed.is_err());
}
'''

NEGATIVE = '''
pub fn captured(mut v: Vec<(f64, f64)>, n: &mut usize) {
    v.sort_unstable_by(|a,b| { *n += 1; b.1.partial_cmp(&a.1).unwrap() });
}
pub fn different(mut v: Vec<(f64, f64)>) {
    v.sort_unstable_by(|a,b| b.1.partial_cmp(&a.0).unwrap());
}
pub fn same(mut v: Vec<(f64, f64)>) {
    v.sort_unstable_by(|a,_| a.0.partial_cmp(&a.0).unwrap());
}
pub fn effect(mut v: Vec<(f64, f64)>) {
    v.sort_unstable_by(|a,b| a.1.partial_cmp(&b.1).expect({ println!("here"); "unordered" }));
}
pub fn other(v: Vec<(u32, u32)>) { eprintln!("{v:#?}"); }
pub fn width(v: f64) { eprintln!("{v:#10?}"); }
pub fn ascending(mut v: Vec<(f32, f64)>) {
    v.sort_unstable_by(|a,b| a.0.partial_cmp(&b.0).unwrap());
}
'''


def service(index, trace, order):
    calls = ','.join(f'({a}u64,{b}u64,{c}u64)' for a, b, c in trace)
    return f'''
layer Sort{index}: BaUnstableTuple_f64_f64 {{
    fn apply(mut values: [(f64, f64)], compare: ((f64, f64), (f64, f64)) -> Ext_std__cmp__Ordering) {{
        let calls: Vec<(u64,u64,u64)> = [{calls}]
        for call in calls {{
            let actual = compare(values[call.0], values[call.1])
            assert (match actual {{ .Less => 0u64, .Equal => 1u64, .Greater => 2u64 }}) == call.2
        }}
        let order: Vec<u64> = {order}
        assert values.len() == order.len()
        let rows: Vec<(f64, f64)> = []
        for i in order {{ rows.push(values[i]) }}
        for i in 0u64..values.len() {{ values[i] = rows[i] }}
    }}
}}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UnstableFloatProjection(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def run_ok(self, *args):
        result = subprocess.run(args, cwd=self.port if self.port.exists() else self.root,
                                capture_output=True, text=True,
                                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
        self.assertEqual(result.returncode, 0, (result.stderr + result.stdout)[-2200:])
        return result

    def translate(self, path):
        self.run_ok(*CLI, path, self.port)
        report = json.loads((self.port / "translation.json").read_text())
        self.run_ok("blood", "check", "--all-errors")
        return {f["rust"]: f for f in report["functions"]}

    def test_only_projected_primitive_comparisons(self):
        source = self.root / "negative.rs"
        source.write_text(NEGATIVE)
        functions = self.translate(source)
        self.assertEqual({name for name, f in functions.items() if not f["todo"]}, {"ascending"})
        self.assertEqual(functions["ascending"]["needs"], ["BaUnstableTuple_f32_f64"])

    @unittest.skipUnless(SOURCE.is_file(), "requires the pinned TheAlgorithms/Rust checkout")
    def test_knapsack(self):
        path = self.root / "main.rs"
        path.write_text(f'#[path = "{SOURCE}"] mod candidate;\n' + ORACLE)
        self.run_ok("rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", path)
        expected = self.run_ok(self.root / "main")
        fn = self.translate(SOURCE)["fractional_knapsack"]
        self.assertIsNone(fn["todo"])
        self.assertCountEqual(fn["needs"], ["BaUnstableTuple_f64_f64", "BaStderr"])
        declarations = ["namespace baport", capture("Stderr", expected.stderr.encode())]
        lines = ['test "unstable projections" {', '    provide { RecordStderr } {']
        for i, row in enumerate(expected.stdout.splitlines()):
            cap, weights, values, trace, order, result = json.loads(row)
            declarations.append(service(i, trace, order))
            lines.extend([f'        provide {{ Sort{i} }} {{',
                          f'            let weights: Vec<f64> = {weights}',
                          f'            let values: Vec<f64> = {values}',
                          f'            let value = fractional_knapsack({cap}f64, move weights, move values)',
                          f'            assert value.to_bits() == {result}u64', '        }'])
        lines.extend(['        InspectStderr.verify()', '    }', '}'])
        test = self.port / "projection_test.blood"
        test.write_text("\n".join(declarations + lines))
        self.run_ok("blood", "check", "--all-errors")
        log = self.run_ok("blood", "test", "--engine", "native", test.name)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", log.stdout + log.stderr)

        # A two-element slice reaches the callback once. Ignore its answer
        # so the only possible failure is the translated expect on None.
        trap = self.port / "unordered_test.blood"
        trap.write_text("""namespace baport
layer Unordered: BaUnstableTuple_f64_f64 {
    fn apply(mut values: [(f64, f64)], compare: ((f64, f64), (f64, f64)) -> Ext_std__cmp__Ordering) {
        let result = compare(values[1], values[0])
    }
}
test "unordered projection" {
    provide { RecordStderr, Unordered } {
        let weights: Vec<f64> = [1.0, 2.0]
        let values: Vec<f64> = [3.0, f64.from_bits(9221120237041090560u64)]
        let result = fractional_knapsack(1.0f64, move weights, move values)
    }
}
""")
        self.run_ok("blood", "check", "--all-errors")
        failed = subprocess.run(["blood", "test", "--engine", "native", trap.name],
                                cwd=self.port, text=True, capture_output=True,
                                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("blood trap: assertion_failed", failed.stdout + failed.stderr)
