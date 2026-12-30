"""Compare searches on identical supplied node tables and active levels."""
import ast
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_link_levels import SNAPSHOT, snapshot, source
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, installed


WRAPPERS = """
type List = SkipList<i32, u32>;
pub fn read(list: &List, key: i32) -> Option<&u32> { list.search(key) }
pub fn forward(list: &List, key: i32) -> Option<&u32> { read(list, key) }
"""

NEGATIVE = """
pub fn alias(list: &List, key: i32) -> Option<&u32> { let other = list; other.search(key) }
pub fn computed(list: &List, key: i32) -> Option<&u32> { list.search(key + 1) }
pub fn callback(list: &List, key: i32) -> Option<&u32> {
    list.search(key).inspect(|_| println!("found"))
}
pub fn twice(list: &List, key: i32) -> Option<&u32> { list.search(key); list.search(key) }
pub fn change(list: &mut List, key: i32) -> Option<&u32> { list.level += 1; list.search(key) }
pub fn affine(list: &SkipList<i32, String>, key: i32) -> Option<&String> { list.search(key) }
fn raw(list: &List) -> *mut Node<i32, u32> { list.header }
pub fn escape(list: &List, key: i32) -> Option<*const u32> { list.search(key).map(|v| v as _) }
#[derive(PartialEq, Eq, PartialOrd, Clone, Copy)]
pub struct Loud(i32);
impl Ord for Loud {
    fn cmp(&self, rhs: &Self) -> Ordering { println!("cmp"); self.0.cmp(&rhs.0) }
}
pub fn noisy(list: &SkipList<Loud, u32>, key: Loud) -> Option<&u32> { list.search(key) }
"""

DRIVER = """
fn trace(data: Vec<(i32, i64, Vec<usize>)>, header: usize, level: usize) {
""" + SNAPSHOT + """
    for key in [i32::MIN, -10, -1, 0, 1, 2, 4, 5, 6, i32::MAX] {
        let result = std::panic::catch_unwind(|| forward(&list, key).copied());
        let value = match result { Ok(Some(v)) => i64::from(v), Ok(None) => -1, Err(_) => -2 };
        println!("({header}, {level}, {data:?}, {key}, {value})");
    }
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    trace(vec![(-1,-1,vec![0,0])], 1, 0);
    trace(vec![(i32::MAX, 42, vec![0,0,0]), (-1,-1, vec![4,3,1]),
               (0, u32::MAX as i64, vec![5,1]), (i32::MIN, 0, vec![3]), (5, 42, vec![1])], 2, 3);
    trace(vec![(5, 3, vec![0]), (5, 4, vec![1]), (-1,-1,vec![2])], 3, 1);
    trace(vec![(-1,-1, vec![2]), (-1, 4, vec![3]), (3,-1,vec![4]), (4, 6, vec![0])], 1, 1);
    // The same links return different duplicate values at different heights.
    for level in [1, 2] {
        trace(vec![(-1,-1, vec![2,3]), (5, 4, vec![4]), (2, 6, vec![4,0]), (5, 9, vec![0])], 1, level);
    }
    trace(vec![(-1,-1,vec![])], 1, 0);
    trace(vec![(-1,-1,vec![0])], 1, 2);
}
"""


def cases(rows, prefix=""):
    search = "SkipList_K__V__search"
    entries = [prefix + search + "<i32, u32>"]
    if not prefix:
        entries.extend([search + "__i32_u32", "read", "forward"])
    tests = []
    for line in rows:
        header, level, data, key, value = ast.literal_eval(line)
        if value == -2:
            continue
        setup = snapshot(header, data, "Node_3" if prefix else "Node", level)
        result = "None" if value == -1 else f"Some({value}u32)"
        for entry in entries:
            tests.append(f"""
test "level search {len(tests)}" {{
    {setup}
    assert {entry}(data, {key}i32) == Option<u32>.{result}
}}
""")
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class LevelSearch(unittest.TestCase):
    def test_search(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source(search=True) + WRAPPERS + NEGATIVE, DRIVER)
            meta = json.loads((port / "translation.json").read_text())
            free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
            self.assertEqual({f for f in free if not free[f]}, {"read", "forward"})
            for name in ("alias", "computed", "callback", "twice", "change", "affine", "raw", "escape", "noisy"):
                self.assertTrue(free[name])
            tests = cases(rows)
            self.assertEqual(len(tests), 240)
            native(root, port, tests)
            traps = [(h, level, data, key) for h, level, data, key, value in map(ast.literal_eval, rows)
                     if key == 0 and value == -2]
            self.assertEqual(len(traps), 2)
            traps.extend([(0, 0, [(-1, -1, [0])], 0), (1, 0, [(-1, -1, [0, 2])], 0)])
            with (port / "port.blood").open("a") as module:
                for i, (header, level, data, key) in enumerate(traps):
                    module.write(f"""
test "bad search {i}" {{
    {snapshot(header, data, "Node", level)}
    let _ = forward(data, {key}i32)
}}
""")
            for i in range(len(traps)):
                result = subprocess.run(
                    ["blood", "test", f"baport.bad search {i}", "--engine", "native",
                     "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                output = result.stdout + result.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)

    def test_unproved_search(self):
        for old, new in (
            ("self.level).rev()", "self.max_level).rev()"),
            ("0..self.level", "1..self.level"),
            (".forward[i]", ".forward[i + 1]"),
            ("continue 'outer;", "break 'outer;"),
            ("Ordering::Less =>", "Ordering::Greater =>"),
            ("x = forward_i;", "x = forward_i.add(0);"),
            ("x = forward_i;", "(*x).key = None; x = forward_i;"),
            ("Ordering::Equal =>", 'Ordering::Equal if { println!("hit"); true } =>'),
        ):
            with self.subTest(new=new), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / "input.rs"
                text = source(search=True)
                self.assertIn(old, text)
                path.write_text(text.replace(old, new, 1) + WRAPPERS)
                subprocess.run([*CLI, path, root / "port"], check=True, stdout=subprocess.DEVNULL)
                meta = json.loads((root / "port/translation.json").read_text())
                rows = [r for r in meta["functions"] if r["rust"].split("::")[-1] in ("search", "read", "forward")]
                self.assertEqual(len(rows), 3)
                self.assertTrue(all(r["todo"] for r in rows), rows)


if __name__ == "__main__":
    unittest.main()
