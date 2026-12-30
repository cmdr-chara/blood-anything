"""Sequential mutable loans must write into the original chain, in head order."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_typed import installed


def source():
    stack = CHECKOUT / "src/data_structures/stack_using_singly_linked_list.rs"
    return stack.read_text().split("#[cfg(test)]")[0]


WRAPPERS = """
pub fn start(p: &mut Stack<u32>) -> IterMut<'_, u32> { p.iter_mut() }
pub fn advance<'a>(it: &mut IterMut<'a, u32>) -> Option<&'a mut u32> { it.next() }
"""

DRIVER = """
fn main() {
    for (input, steps) in [
        (vec![], 2), (vec![9], 3), (vec![0, 1, 1, u32::MAX], 6),
        (vec![7, 4, 5], 0), (vec![9, 8, 7, 6], 2)
    ] {
        let mut stack = Stack::new();
        for &v in &input { stack.push(v); }
        let mut it = stack.iter_mut();
        let mut trace = Vec::new();
        for i in 0..steps {
            match it.next() {
                Some(value) => {
                    trace.push(i64::from(*value));
                    *value = 200 + i;
                }
                None => trace.push(-1),
            }
        }
        let after = stack.iter().copied().collect::<Vec<_>>();
        println!("[{:?},{:?},{:?}]", input, trace, after);
    }
}
"""


def cases(lines, prefix="", wrappers=False):
    assert len(lines) == 5
    pairs = [(prefix + "Stack_T__iter_mut<u32>", prefix + "IterMut__a__T__next<u32>")]
    if wrappers:
        pairs.extend([("Stack_T__iter_mut__u32", "IterMut__a__T__next__u32"), ("start", "advance")])
    for mode, (start, advance) in enumerate(pairs):
        for index, line in enumerate(lines):
            values, trace, after = json.loads(line)
            body = [f"let stack = {prefix}Stack_T__new<u32>()"]
            body.extend(f"{prefix}Stack_T__push<u32>(mut stack, {v}u32)" for v in values)
            body.append(f"let cursor = {start}(mut stack)")
            for step, value in enumerate(trace):
                if value == -1:
                    arms = ".Some(_) => assert false, .None => ()"
                elif mode == 0:
                    arms = (".None => assert false, .Some(slot) => {\n"
                            f"assert slot.1 < slot.0.len()\nassert slot.0[slot.1] == {value}u32\n"
                            f"slot.0[slot.1] = {200 + step}u32\n}}")
                else:
                    arms = (".None => assert false, .Some(slot) => {\n"
                            f"assert slot.len() == 1\nassert slot[0] == {value}u32\n"
                            f"slot[0] = {200 + step}u32\n}}")
                body.append(f"match {advance}(mut cursor) {{ {arms} }}")
            body.append(f"assert stack.head == {after[::-1]}")
            yield f'test "sequential loans {mode} {index}" {{\n' + "\n".join(body) + "\n}"


NEGATIVE = """
pub fn overlap(p: &mut Stack<u32>) {
    let mut it = p.iter_mut();
    let a = it.next().unwrap();
    let b = it.next().unwrap();
    *a = *b;
}
pub fn escape(p: &mut Stack<u32>) -> Option<&mut u32> { p.iter_mut().next() }
pub fn callback(p: &mut Stack<u32>, f: fn(&mut u32)) { p.iter_mut().for_each(f) }
pub fn effect(p: &mut Stack<u32>) -> IterMut<'_, u32> {
    println!("observed");
    IterMut { next: p.head.as_deref_mut() }
}
pub fn absent(_p: &mut Stack<u32>) -> IterMut<'_, u32> { IterMut { next: None } }
pub fn alias(p: &mut Stack<u32>) -> IterMut<'_, u32> {
    let u = p;
    IterMut { next: u.head.as_deref_mut() }
}
pub fn selected(p: &mut [Stack<u32>], i: usize) -> IterMut<'_, u32> { p[i].iter_mut() }
pub fn store(p: &mut Stack<u32>) -> Vec<IterMut<'_, u32>> { vec![p.iter_mut()] }
pub fn take_cursor(p: IterMut<'_, u32>) -> IterMut<'_, u32> { p }
pub fn interior(p: &mut Stack<std::cell::Cell<u32>>) -> IterMut<'_, std::cell::Cell<u32>> {
    p.iter_mut()
}
"""


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned stack")
class MutableChainIter(unittest.TestCase):
    def test_pinned(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS + NEGATIVE, DRIVER)
            meta = json.loads((port / "translation.json").read_text())
            blocked = {r["rust"] for r in meta["functions"] if r["todo"]}
            self.assertEqual(blocked, {"overlap", "escape", "callback", "effect", "absent",
                                       "alias", "selected", "store", "take_cursor", "interior"})
            native(root, port, list(cases(rows, wrappers=True)))
            with (port / "port.blood").open("a") as module:
                module.write("""
test "overlapping loans" {
    let stack = Stack<u32> { head: [4u32, 5u32] }
    let cursor = start(mut stack)
    match advance(mut cursor) {
        .None => assert false,
        .Some(first) => {
            let second = advance(mut cursor)
            first[0] = 8u32
        }
    }
}
""")
            bad = subprocess.run(
                ["blood", "check", "--all-errors", "--db", root / "overlap"], cwd=port,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True, capture_output=True,
            )
            self.assertNotEqual(bad.returncode, 0)
            self.assertIn("live_view", bad.stdout + bad.stderr)

    def test_unproved_step(self):
        for code in ["println!(\"step\"); self.next = node.next.as_deref_mut();",
                     "self.next = None;"]:
            with self.subTest(step=code), tempfile.TemporaryDirectory() as directory:
                modified = source().replace("self.next = node.next.as_deref_mut();", code)
                port, _ = translate_and_run(Path(directory), modified + WRAPPERS, "fn main() {}")
                meta = json.loads((port / "translation.json").read_text())
                blocked = {r["name"] for r in meta["functions"] if r["todo"]}
                self.assertEqual(blocked, {"IterMut__a__T__next", "advance"})
                self.assertFalse(any(r["name"] == "IterMut__a__T__next__u32" and not r["todo"]
                                     for r in meta["instances"]))


if __name__ == "__main__":
    unittest.main()
