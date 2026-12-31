import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_nested_cursor import ITERTOOLS
from test_typed import CLI, TOOLCHAIN, installed


def methods():
    # Keep the actual iterator methods. Unrelated formatting and reduction
    # methods would expand the set of witnesses required by the harness.
    src = (ITERTOOLS / "src/adaptors/multi_product.rs").read_text()
    return (
        src[src.index("use Option::"):src.index("use alloc::vec")]
        + src[src.index("pub struct MultiProduct<"):src.index("impl<I> std::fmt::Debug")]
        + "#[derive(Clone)]\n" + src[src.index("struct MultiProductIter<"):src.index("impl<I> MultiProductIter")]
        + src[src.index("impl<I> Iterator"):src.index("    fn count(")]
        + src[src.index("    fn last("):src.index("impl<I> std::iter::Fused")]
    )


NEGATIVE = """
struct StateData { data: Option<Vec<i32>> }
pub struct Wrapper(Option<StateData>);
impl Wrapper {
    pub fn replace(&mut self) -> Option<i32> {
        let row = self.0.as_mut()?;
        match &mut row.data {
            Some(data) => {
                let value = data.pop();
                self.0 = Some(StateData { data: Some(vec![]) });
                value
            }
            None => None,
        }
    }
    pub fn observe(&mut self) -> Option<i32> {
        let row = self.0.as_mut()?;
        match &mut row.data {
            Some(data) => {
                let value = data.pop();
                if self.0.is_some() { value } else { None }
            }
            None => None,
        }
    }
}
"""

# Cloning either a cursor or its item changes the observable value. The
# custom last also detects replacing this method with a loop over next.
ORACLE = """
struct Mark(i32);
impl Clone for Mark {
    fn clone(&self) -> Self { Mark(self.0 + 1000) }
}
struct Cursor { at: i32, end: i32, extra: i32 }
impl Clone for Cursor {
    fn clone(&self) -> Self { Self { at: self.at, end: self.end, extra: self.extra + 10 } }
}
impl Iterator for Cursor {
    type Item = Mark;
    fn next(&mut self) -> Option<Mark> {
        if self.at >= self.end { return None }
        self.at += 1;
        Some(Mark(self.at + self.extra))
    }
    fn last(self) -> Option<Mark> {
        (self.at < self.end).then_some(Mark(self.end + self.extra + 100))
    }
}
fn show(value: Option<Vec<Mark>>) {
    match value {
        None => println!("none"),
        Some(v) => println!("{:?}", v.into_iter().map(|m| m.0).collect::<Vec<_>>()),
    }
}
fn run(lengths: &[i32], n: usize) {
    let iters = lengths.iter().map(|&end| {
        let iter_orig = Cursor { at: 0, end, extra: 0 };
        MultiProductIter { iter: iter_orig.clone(), iter_orig }
    }).collect();
    let mut p = MultiProduct(ProductInProgress(MultiProductInner { iters, cur: None }));
    for _ in 0..n { show(p.next()); }
    show(p.last());
}
"""

WITNESSES = """namespace baport

struct Mark { n: i32 }
struct Cursor { at: i32, end: i32, extra: i32 }
impl BaTrait_std_clone_Clone for Cursor {
    fn clone_op(arg0: Self) -> Self {
        Cursor { at: arg0.at, end: arg0.end, extra: arg0.extra + 10 }
    }
}
impl BaTrait_std_clone_Clone for Mark {
    fn clone_op(arg0: Self) -> Self { Mark { n: arg0.n + 1000 } }
}
impl BaTrait_std_iter_Iterator<Mark> for Cursor {
    fn next(mut arg0: Self) -> Option<Mark> {
        if arg0.at >= arg0.end { return .None }
        arg0.at += 1
        .Some(Mark { n: arg0.at + arg0.extra })
    }
    fn last(move arg0: Self) -> Option<Mark> {
        if arg0.at >= arg0.end { return .None }
        .Some(Mark { n: arg0.end + arg0.extra + 100 })
    }
}
"""


@unittest.skipUnless(installed() and (ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
class NestedOptionRows(unittest.TestCase):
    def test_consumption_matches_rust(self):
        cases = [([], 0), ([], 2), ([2, 0, 3], 0), ([2, 0, 3], 2), ([1], 1)]
        cases += [([2, 1, 3], n) for n in (0, 1, 3, 5, 6, 8)]
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = methods()
            main = "".join(f"run(&{lengths}, {n});" for lengths, n in cases)
            (root / "oracle.rs").write_text(source + ORACLE + "fn main() {" + main + "}")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            rows = iter(subprocess.check_output([root / "oracle"], text=True).splitlines())
            (root / "input.rs").write_text(source + NEGATIVE)
            port = root / "port"
            translation = subprocess.run([*CLI, root / "input.rs", port], capture_output=True, text=True)
            self.assertEqual(translation.returncode, 0, translation.stdout + translation.stderr)
            functions = json.loads((port / "translation.json").read_text())["functions"]
            items = {f["rust"].rsplit("::", 1)[-1]: f["todo"] for f in functions}
            names = {f["rust"].rsplit("::", 1)[-1]: f["name"] for f in functions}
            self.assertTrue(items["replace"], items)
            self.assertTrue(items["observe"], items)
            self.assertIsNone(items["next"], items)
            self.assertIsNone(items["last"], items)
            checks = [WITNESSES, 'test "iterator rows and exhausted states" {']
            for case, (lengths, n) in enumerate(cases):
                iters = f"rows{case}"
                state = f"p{case}"
                checks.append(f"    let {iters}: Vec<MultiProductIter<Cursor>> = []")
                for end in lengths:
                    checks.append(f"    {iters}.push(MultiProductIter<Cursor> {{ "
                                  f"iter: Cursor {{ at: 0, end: {end}, extra: 10 }}, "
                                  f"iter_orig: Cursor {{ at: 0, end: {end}, extra: 0 }} }})")
                checks.append(f"    let {state} = MultiProduct<Cursor, Mark> {{ field0: "
                              f".Some(MultiProductInner<Cursor, Mark> {{ iters: {iters}, cur: .None }}) }}")
                for step in range(n + 1):
                    op = "next" if step < n else "last"
                    mode = "mut" if step < n else "move"
                    call = f"{names[op]}<Mark, Cursor>({mode} {state})"
                    row = next(rows)
                    if row == "none":
                        checks.append(f"    assert {call} is .None")
                        continue
                    values = json.loads(row)
                    checks.append(f"    match move {call} {{ .None => {{ assert false }}, .Some(v) => {{")
                    checks.append(f"        assert v.len() == {len(values)}")
                    for i, value in enumerate(values):
                        checks.append(f"        assert v[{i}].n == {value}")
                    checks.append("    } }")
            checks.append("}")
            test = port / "rows_test.blood"
            test.write_text("\n".join(checks) + "\n")
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native", test],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("passed=1", run.stdout + run.stderr)
