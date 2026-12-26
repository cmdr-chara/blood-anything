import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedTryFoldBoxSlice(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_tail_try_fold_and_boxed_slice_differentially(self):
        source = self.root / "try_fold_box.rs"
        source.write_text("""
fn folded(cycles: &[u64], ilen: u64) -> Option<u64> {
    cycles.iter().enumerate().try_fold(0u64, |acc, (i, &c)| {
        acc.checked_mul(ilen - i as u64).and_then(|count| count.checked_add(c))
    })
}
fn boxed_fold(cycles: &Box<[u64]>, ilen: u64) -> Option<u64> {
    cycles.iter().enumerate().try_fold(0u64, |acc, (i, &c)| {
        acc.checked_mul(ilen - i as u64).and_then(|count| count.checked_add(c))
    })
}
pub fn fold_real(n: i32) -> i32 {
    let cycles = vec![n as u64, 2, 3];
    match folded(&cycles, 4) {
        Some(value) => value as i32,
        None => -1,
    }
}
pub fn box_fold_real(n: i32) -> i32 {
    let cycles: Box<[u64]> = vec![n as u64, 2, 3].into_boxed_slice();
    match boxed_fold(&cycles, 4) {
        Some(value) => value as i32,
        None => -1,
    }
}
pub fn box_collect_real(n: i32) -> i32 {
    let values: Box<[u64]> = (0..3u64).collect();
    values.iter().sum::<u64>().wrapping_add(n as u64) as i32
}
pub struct BoxedItem(pub u64);
pub fn box_collect_move_real(n: i32) -> i32 {
    let values: Box<[BoxedItem]> = [1u64, 2, 3].iter().map(|v| BoxedItem(*v)).collect();
    values.iter().map(|item| item.0).sum::<u64>().wrapping_add(n as u64) as i32
}
""")
        output = self.root / "port"
        subprocess.run([*CLI, source, output, "--verify", "--edges"], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["fold_real", "box_fold_real", "box_collect_real", "box_collect_move_real"])
        self.assertEqual(report["verified_samples"], 128)
        self.assertIsNone(items["folded"]["todo"])
        self.assertIsNone(items["boxed_fold"]["todo"])

    def test_boxed_slice_index_and_writeback(self):
        source = self.root / "box_index.rs"
        source.write_text(r"""
pub fn inspect(values: &Option<Box<[Option<i32>]>>, x: i32) -> Option<i32> {
    let slice = values.as_ref()?;
    if (x as u32) < 2 { slice[x as usize] } else { None }
}
pub fn change(values: &mut Box<[i32]>, at: usize, value: i32) -> i32 {
    let old = values[at];
    values[at] = value;
    old
}
pub fn read_next(values: &Box<[i32]>, next: &mut usize) -> i32 {
    values[{ let i = *next; *next += 1; i }]
}
pub fn array(values: &Box<[i32; 2]>, at: usize) -> i32 { values[at] }
pub fn array_write(values: &mut Box<[i32; 2]>, at: usize) { values[at] = 7; }
pub fn restore(values: &mut Box<[i32; 2]>, source: &[i32; 2], calls: &mut i32) {
    values.copy_from_slice(&{ *calls += 1; *source });
}
fn replace_then_fail(values: &mut Box<[i32; 2]>, source: &[i32; 2]) -> Option<i32> {
    values.copy_from_slice(source);
    None
}
pub fn try_replace(values: &mut Box<[i32; 2]>, source: &[i32; 2]) -> Option<i32> {
    let value = replace_then_fail(values, source)?;
    values[0] = value;
    Some(value)
}
pub fn replace_on_return(values: &mut Box<[i32; 2]>) -> i32 {
    return { values.copy_from_slice(&[31, -7]); values[1] };
}
pub fn mismatch(values: &mut Box<[i32; 2]>, source: &[i32; 1]) {
    values.copy_from_slice(source);
}
pub fn read_after(values: &mut Box<[i32; 2]>) -> i32 {
    values[{ values[0] = 42; 0 }]
}
pub fn read_replaced(mut values: Box<[i32; 2]>) -> i32 {
    values[{ values = Box::new([37, 0]); 0 }]
}
pub fn effects(values: &mut Box<[i32; 2]>, calls: &mut i32) {
    values[{ *calls = *calls * 10 + 2; values[0] = 77; 1 }] =
        { *calls = *calls * 10 + 1; values[0] };
}
pub struct Data { pub values: Box<[i32; 2]> }
pub fn update(data: &mut Data) { data.values[1] = data.values[0]; }
pub fn nested(data: &mut Box<Data>) { data.values[0] = 19; }
pub fn complex(values: &mut Box<[(i32, i32); 2]>) { values[1] = (3, 4); }
pub fn arc(values: &std::sync::Arc<[i32]>, at: usize) -> i32 { values[at] }
pub fn rc(values: &std::rc::Rc<[i32]>, at: usize) -> i32 { values[at] }
pub struct Other(pub i32);
impl std::ops::Index<usize> for Other {
    type Output = i32;
    fn index(&self, _: usize) -> &i32 { &self.0 }
}
pub fn custom(values: &Box<Other>, at: usize) -> i32 { values[at] }
""")
        port = self.root / "port"
        subprocess.run([*CLI, source, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        blocked = [item["name"] for item in report["functions"] if item["todo"]]
        self.assertCountEqual(blocked, ["complex", "mismatch"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + r"""
fn main() {
    let input = Some(vec![Some(-7), None].into_boxed_slice());
    println!("    let input: Option<Vec<Option<i32>>> = .Some([.Some(-7), .None])");
    for x in [-1, 0, 1, 2, i32::MAX] {
        let expected = match inspect(&input, x) {
            Some(n) => format!(".Some(v) => v == {n}i32, .None => false"),
            None => ".Some(_) => false, .None => true".to_owned(),
        };
        println!("    assert match inspect(input, {x}i32) {{ {expected} }}");
    }
    let mut data = vec![1, 2].into_boxed_slice();
    println!("    let data: Vec<i32> = [1, 2]");
    println!("    assert change(mut data, 1, -9) == {}", change(&mut data, 1, -9));
    let mut next = 0;
    println!("    let next: u64 = 0");
    for _ in 0..2 {
        println!("    assert read_next(data, mut next) == {}i32", read_next(&data, &mut next));
        println!("    assert next == {next}u64");
    }
    println!("    assert custom(Other {{ field0: 31 }}, 99) == {}", custom(&Box::new(Other(31)), 99));
    let values = [13, -17];
    let mut boxed = Box::new(values);
    let mut calls = 0;
    array_write(&mut boxed, 0);
    effects(&mut boxed, &mut calls);
    println!("    let boxed = std.Box.new([13i32, -17i32])");
    println!("    let calls: i32 = 0");
    println!("    array_write(mut boxed, 0)");
    println!("    effects(mut boxed, mut calls)");
    println!("    assert calls == {calls}i32");
    let mut copy = Box::new([9, 9]);
    let mut source = [12, -3];
    restore(&mut copy, &source, &mut calls);
    source[1] = 19;
    println!("    let copy = std.Box.new([9i32, 9i32])");
    println!("    let source = [12i32, -3i32]");
    println!("    restore(mut copy, source, mut calls)");
    println!("    source[1] = 19");
    println!("    assert calls == {calls}i32");
    println!("    assert array(copy, 0) == {}i32", copy[0]);
    println!("    assert array(copy, 1) == {}i32", copy[1]);
    println!("    assert source[1] == {}i32", source[1]);
    assert_eq!(try_replace(&mut copy, &source), None);
    println!("    assert try_replace(mut copy, source) == Option<i32>.None");
    println!("    assert array(copy, 1) == {}i32", copy[1]);
    println!("    assert replace_on_return(mut copy) == {}i32", replace_on_return(&mut copy));
    println!("    assert array(copy, 0) == {}i32", copy[0]);
    println!("    assert array(copy, 1) == {}i32", copy[1]);
    let mut changed = Box::new([1, 2]);
    println!("    let changed = std.Box.new([1i32, 2i32])");
    println!("    assert read_after(mut changed) == {}i32", read_after(&mut changed));
    println!("    assert read_replaced(move changed) == {}i32", read_replaced(changed));
    let mut data = Data { values: Box::new(values) };
    update(&mut data);
    println!("    let holder = Data {{ values: std.Box.new([13i32, -17i32]) }}");
    println!("    update(mut holder)");
    let mut wrapped = Box::new(Data { values: Box::new(values) });
    nested(&mut wrapped);
    println!("    let wrapped = Data {{ values: std.Box.new([13i32, -17i32]) }}");
    println!("    nested(mut wrapped)");
    for i in 0..2 {
        println!("    assert array(wrapped.values, {i}) == {}i32", wrapped.values[i]);
        println!("    assert array(boxed, {i}) == {}i32", boxed[i]);
        println!("    assert array(holder.values, {i}) == {}i32", data.values[i]);
        println!("    assert array(std.Box.new([13i32, -17i32]), {i}) == {}i32", array(&Box::new(values), i));
        println!("    assert rc([13, -17], {i}) == {}i32", rc(&values.into(), i));
        println!("    assert arc([13, -17], {i}) == {}i32", arc(&values.into(), i));
    }
}
""")
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                        oracle, "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        test = port / "index_test.blood"
        test.write_text('namespace baport\ntest "index" {\n' + checks + '}\n')
        checked = subprocess.check_output(["blood", "check", "--json", "--all-errors", "--db",
                                           self.root / "check.db"], cwd=port, text=True)
        self.assertTrue(json.loads(checked)["ok"])
        result = subprocess.check_output(["blood", "test", "--engine", "native",
                                          "--db", self.root / "native.db"], cwd=port, text=True)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_try_fold_writeback_order_matches_rust(self):
        body = """
pub fn writeback(xs: Vec<u64>, out: &mut u64) -> Option<u64> {
    xs.into_iter().try_fold(0u64, |acc, x| {
        *out += 1;
        let z = acc.checked_add(x)?;
        *out += 10;
        Some(z + { *out += 100; 0 })
    })
}
"""
        source = self.root / "try_fold_writeback.rs"
        source.write_text(body)
        oracle = self.root / "try_fold_writeback_oracle.rs"
        oracle.write_text(body + """
fn main() {
    let mut out = 0;
    assert_eq!(writeback(vec![1, 2, 3], &mut out), Some(6));
    assert_eq!(out, 333);
    let mut failed = 0;
    assert_eq!(writeback(vec![1, u64::MAX, 3], &mut failed), None);
    assert_eq!(failed, 112);
}
""")
        binary = self.root / "try_fold_writeback_oracle"
        subprocess.run(["rustc", oracle, "-o", binary], check=True)
        subprocess.run([binary], check=True)
        output = self.root / "writeback_port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["writeback"]["todo"])
        with open(output / "port.blood", "a") as test:
            test.write("""
test "try fold question mark preserves writeback ordering" {
    let out: u64 = 0
    assert writeback([1u64, 2, 3], mut out) == Option<u64>.Some(6u64)
    assert out == 333u64
    let failed: u64 = 0
    assert writeback([1u64, 18446744073709551615u64, 3], mut failed) == Option<u64>.None
    assert failed == 112u64
}
""")
        result = subprocess.run(["blood", "test"], cwd=output, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_try_fold_rejects_nested_recovered_question_mark(self):
        source = self.root / "try_fold_nested.rs"
        source.write_text("""
pub fn nested(xs: Vec<u64>) -> Option<u64> {
    xs.into_iter().try_fold(0u64, |acc, x| {
        let helper = || -> Option<u64> {
            let z = x.checked_add(1)?;
            Some(z)
        };
        let y = helper().unwrap_or(0);
        Some(acc.checked_add(y)?)
    })
}
""")
        output = self.root / "nested_port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(items["nested"]["todo"], "nested closure ? in try_fold")

    def test_try_fold_question_mark_must_reach_the_function_result(self):
        source = self.root / "try_fold_non_tail.rs"
        source.write_text("""
pub fn non_tail(xs: Vec<u64>) -> Option<u64> {
    let out = xs.into_iter().try_fold(0u64, |acc, x| Some(acc.checked_add(x)?));
    out
}
""")
        output = self.root / "port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(items["non_tail"]["todo"], "try_fold is not the function result")


if __name__ == "__main__":
    unittest.main()
