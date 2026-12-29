"""Compare both iterator entry points and every step on supplied link vectors."""
import ast
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_initial_records import pinned
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, installed


def source(*, search=False):
    # Keep the original types, iterator impls and destructor. The oracle
    # supplies node levels directly without invoking the random builder.
    text = pinned("skip_list")
    return ("#![allow(unused)]\n" + text[text.index("use std::"):text.index("    pub fn new(max_level")]
            + (text[text.index("    pub fn search"):text.index("    pub fn insert")] if search else "")
            + text[text.index("    pub fn iter("):text.index("fn random_value")]
            + text[text.index("pub struct Iter"):text.index("#[cfg(test)]")])


WRAPPERS = """
type List = SkipList<i32, u32>;
type Cursor<'a> = Iter<'a, i32, u32>;
pub fn start(list: &List) -> Cursor<'_> { list.iter() }
pub fn from_list(list: &List) -> Cursor<'_> { Iter::new(list) }
pub fn step<'a>(iter: &mut Cursor<'a>) -> Option<(&'a i32, &'a u32)> { iter.next() }
pub fn advance<'a>(iter: &mut Cursor<'a>) -> Option<(&'a i32, &'a u32)> { step(iter) }
"""

NEGATIVE = """
pub fn alias(list: &List) -> Cursor<'_> { let other = list; other.iter() }
pub fn change(list: &mut List) -> Cursor<'_> { list.level += 1; list.iter() }
pub fn affine(list: &SkipList<i32, String>) -> Iter<'_, i32, String> { list.iter() }
pub fn spoof(list: &List) -> Cursor<'_> { Iter { current_node: null_mut(), _marker: PhantomData } }
pub fn callback<'a>(it: &mut Cursor<'a>) -> Option<(&'a i32, &'a u32)> {
    it.next().map(|p| { println!("visit"); p })
}
pub fn twice<'a>(it: &mut Cursor<'a>) -> Option<(&'a i32, &'a u32)> { it.next(); it.next() }
fn raw(it: &mut Cursor<'_>) -> *mut Node<i32,u32> { it.current_node }
pub fn escape<'a>(it: &mut Cursor<'a>) -> Option<&'a i32> { it.next().map(|p| p.0) }
"""

SNAPSHOT = """
    let mut nodes = data.iter().map(|(k, v, links)| Box::new(Node {
        key: (*k != -1).then_some(*k),
        value: (*v != -1).then_some(*v as u32),
        forward: vec![null_mut(); links.len()],
    })).collect::<Vec<_>>();
    let ids = nodes.iter_mut().map(|n| &mut **n as *mut Node<i32,u32>).collect::<Vec<_>>();
    for (i, (_, _, links)) in data.iter().enumerate() {
        for (j, &id) in links.iter().enumerate() {
            let ptr = ids[i];
            unsafe { (&mut (*ptr).forward)[j] = if id == 0 { null_mut() } else { ids[id - 1] }; }
        }
    }
    // Box storage remains owned by nodes throughout. The list only observes it.
    let list = std::mem::ManuallyDrop::new(List {
        header: ids[header - 1], level, max_level: data[header - 1].2.len(), marker: PhantomData,
    });
"""


DRIVER = """
fn trace(data: Vec<(i32, i64, Vec<usize>)>, header: usize, count: usize) {
    let level = 0;
""" + SNAPSHOT + """
    let mut cursor = start(&list);
    let mut trace = Vec::new();
    for _ in 0..count {
        let pair = advance(&mut cursor).map(|(&k, &v)| (k, i64::from(v))).unwrap_or((-1, -1));
        let at = ids.iter().position(|&p| p == cursor.current_node).unwrap() + 1;
        trace.push((pair, at));
    }
    println!("({header}, {data:?}, {trace:?})");
}
fn main() {
    trace(vec![(-1, -1, vec![])], 1, 2);
    trace(vec![(-1, -1, vec![0,0,0])], 1, 2);
    trace(vec![(i32::MAX, 0, vec![0,0]), (-1,-1, vec![4,1,0]),
               (0, u32::MAX as i64, vec![1]), (i32::MIN, 0, vec![3])], 2, 5);
    trace(vec![(5, 3, vec![0]), (5, 3, vec![1]), (-1,-1,vec![2])], 3, 4);
    trace(vec![(-1,-1, vec![2]), (-1, 4, vec![3]), (3,-1,vec![4]), (4, 6, vec![])], 1, 6);
    trace(vec![(7, 2, vec![3]), (-1,-1,vec![1]), (8, 3, vec![1])], 2, 6);
}
"""


def snapshot(header, data, name, level=None):
    rows = []
    for k, v, links in data:
        key = "None" if k == -1 else f"Some({k}i32)"
        value = "None" if v == -1 else f"Some({v}u32)"
        forward = ", ".join(f"{id_}u64" for id_ in links)
        rows.append(f"""{name}<i32, u32> {{ key: Option<i32>.{key}, value: Option<u32>.{value},
            forward: [{forward}] }}""")
    height = "" if level is None else f", {level}u64"
    return f"""let rows: Vec<{name}<i32, u32>> = [{', '.join(rows)}]
    let data = ({header}u64, rows{height})"""


def cases(rows, prefix=""):
    start = prefix + "SkipList_K__V__iter"
    new = prefix + "Iter__a__K__V__new"
    step = prefix + "Iter__a__K__V__next"
    node = "Node_3" if prefix else "Node"
    calls = [(entry + "<i32, u32>", step + "<i32, u32>") for entry in (start, new)]
    if not prefix:
        calls.extend([(entry + "__i32_u32", step + "__i32_u32") for entry in (start, new)])
        calls.extend([("start", "step"), ("from_list", "advance")])
    tests = []
    for line in rows:
        header, data, trace = ast.literal_eval(line)
        for entry, advance in calls:
            body = [snapshot(header, data, node), f"let state = {entry}(data)", f"assert state.0 == {header}u64"]
            for (k, v), index in trace:
                result = "None" if (k, v) == (-1, -1) else f"Some(({k}i32, {v}u32))"
                body.append(f"assert {advance}(mut state) == Option<(i32, u32)>.{result}")
                body.append(f"assert state.0 == {index}u64")
            tests.append('test "levels %d" {\n    %s\n}' % (len(tests), "\n    ".join(body)))
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class LinkLevels(unittest.TestCase):
    def test_steps(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS + NEGATIVE, DRIVER)
            self.assertEqual(len(rows), 6)
            meta = json.loads((port / "translation.json").read_text())
            free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
            self.assertEqual({f for f in free if not free[f]}, {"start", "from_list", "step", "advance"})
            for name in ("alias", "change", "affine", "spoof", "callback", "twice", "raw", "escape"):
                self.assertTrue(free[name])
            native(root, port, cases(rows))
            with (port / "port.blood").open("a") as module:
                for i, (header, links) in enumerate([(0, [0]), (2, [0]), (1, [0, 2])]):
                    module.write(f"""
test "bad level {i}" {{
    {snapshot(header, [(-1, -1, links)], "Node")}
    let _ = start(data)
}}
""")
            for i in range(3):
                result = subprocess.run(
                    ["blood", "test", f"baport.bad level {i}", "--engine", "native",
                     "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                output = result.stdout + result.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)

    def test_unproved_step(self):
        for old, new in (
            (".forward.first();", ".forward.last();"),
            ("self.current_node = forward_0;", "self.current_node = forward_0.add(0);"),
            ("self.current_node = forward_0;", "println!(\"advance\"); self.current_node = forward_0;"),
            ("forward_0?;", "let _ = forward_0;"),
            ("(*forward_0).key.as_ref()", "(*self.current_node).key.as_ref()"),
        ):
            with self.subTest(new=new), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / "input.rs"
                path.write_text(source().replace(old, new) + WRAPPERS)
                subprocess.run([*CLI, path, root / "port"], check=True, stdout=subprocess.DEVNULL)
                meta = json.loads((root / "port/translation.json").read_text())
                rows = [r for r in meta["functions"] if r["rust"].split("::")[-1] in ("next", "step", "advance")]
                self.assertEqual(len(rows), 3)
                self.assertTrue(all(r["todo"] for r in rows), rows)


if __name__ == "__main__":
    unittest.main()
