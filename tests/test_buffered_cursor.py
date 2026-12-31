"""Interleave parent and child iterators sharing a single buffered owner."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

import test_cursor_loan as cursor
from test_typed import installed


# Open two simultaneous parent iterators. Alternate first-element reads,
# late reads from older queues, dropping a pending group, and exhaustion.
ACTIONS = [0, 1, 10, 11, 10, 10, 10, 20, 0, 22, 1, 11, 21, 13, 0,
           14, 14, 13, 13, 13, 23, 1, 14, 24, 0, 1]

ORACLE = """
fn main() {
    let source = SOURCE;
    let mut parents = [(&source).into_iter(), (&source).into_iter()];
    let mut children = Vec::new();
    for action in ACTIONS {
        let mut key = -1;
        let mut child = -1;
        let mut item = -1;
        if action < 2 {
            if let Some(ENTRY) = parents[action].next() {
                KEY
                assert!(std::ptr::eq(open.parent, &source));
                child = open.index as i32;
                item = open.first.unwrap();
                children.push(Some(open));
            }
        } else if action < 20 {
            item = children[action - 10].as_mut().unwrap().next().unwrap_or(-1);
        } else {
            drop(children[action - 20].take().unwrap());
        }
        let state = source.inner.try_borrow_mut().unwrap();
        let queues: Vec<_> = state.buffer.iter().map(|q| q.as_slice()).collect();
        println!("{} {} {} {} {} {} {} {} {} {} {} {:?}", action, key, child, item,
            source.index.get(), state.iter.start, state.top_group, state.bottom_group,
            state.oldest_buffered_group, state.dropped_group, state.done, queues);
    }
}
"""


@unittest.skipUnless(installed() and (cursor.ITERTOOLS / "Cargo.toml").exists(),
                     "requires Blood, the pinned rustc and itertools")
class BufferedCursor(unittest.TestCase):
    translate = cursor.CursorLoanTest.translate
    native = cursor.CursorLoanTest.native
    group_oracle = cursor.CursorLoanTest.group_oracle
    group_fixtures = cursor.CursorLoanTest.group_fixtures

    def trace(self, root, items, grouped):
        if grouped:
            source = "new(0..14, |x| x / 3)"
            entry, key = "(k, open)", "key = k;"
            init = "new<i32, i32, RangeProbe, RangeProbe, TripleKey>(move range_probe(0, 14), move TripleKey { calls: 0 })"
            state = "GroupInner<i32, RangeProbe, TripleKey, i32>"
            generics = "<i32, i32, RangeProbe, TripleKey>"
            make = "__a_groupbylazy__ChunkBy_K__I__F__into_iter"
            step = "groupbylazy__Groups__a__K__I__F__next"
            child = "groupbylazy__Group__a__K__I__F__"
        else:
            source = "new_chunks(0..14, 3)"
            entry, key = "open", ""
            init = "new_chunks<i32, RangeProbe, RangeProbe>(move range_probe(0, 14), 3)"
            state = "GroupInner<u64, RangeProbe, ChunkIndex, i32>"
            generics = "<i32, RangeProbe>"
            make = "__a_groupbylazy__IntoChunks_I__into_iter"
            step = "groupbylazy__Chunks__a__I__next"
            child = "groupbylazy__Chunk__a__I__"
        for name in (make, step, child + "next", child + "drop"):
            self.assertIsNone(items[name], name + " " + str(items[name]))
        oracle = (ORACLE.replace("SOURCE", source).replace("ENTRY", entry)
                  .replace("KEY", key).replace("ACTIONS", str(ACTIONS)))
        rows = self.group_oracle(root, oracle)
        self.assertEqual(len(rows), len(ACTIONS))
        tests = f"""
test "interleave {step}" {{
    let storage = {init}
    let owner = BaBufferedOwner<{state}> {{
        token: 87, index: storage.index, state: .Some(move storage.inner.value.value)
    }}
    let p0 = {make}{generics}(owner)
    let p1 = {make}{generics}(owner)
    assert p0.token == 87u64 && p1.token == 87u64 && owner.index == 0u64
"""
        for row in rows:
            (action, key, slot, item, index, at, top, bottom, oldest, dropped,
             done, queues) = row.split(maxsplit=11)
            action = int(action)
            if action < 2:
                call = f"{step}{generics}(p{action}, mut owner)"
                if slot == "-1":
                    tests += f"    assert {call}.is_none()\n"
                else:
                    name = f"(k{slot}, c{slot})" if grouped else f"c{slot}"
                    tests += f"""
    let {name} = match move {call} {{
        .Some(opened) => move opened,
        .None => {{ assert false }},
    }}
    assert c{slot}.token == owner.token && c{slot}.index == {slot}u64
    assert c{slot}.first == {cursor.option(item)}
"""
                    if grouped:
                        tests += f"    assert k{slot} == {key}\n"
            elif action < 20:
                tests += (f"    assert {child}next{generics}(mut c{action - 10}, mut owner)"
                          f" == {cursor.option(item)}\n")
            else:
                tests += f"    {child}drop{generics}(c{action - 20}, mut owner)\n"
            buffer = json.loads(queues)
            checks = [f"s.buffer.len() == {len(buffer)}u64"]
            for j, queue in enumerate(buffer):
                checks.append(f"s.buffer[{j}].len() == {len(queue)}u64")
                checks += [f"s.buffer[{j}][{k}] == {v}" for k, v in enumerate(queue)]
            if grouped:
                checks.append(f"s.key.calls == {at}u32")
            tests += f"""
    assert owner.index == {index}u64
    assert match owner.state {{
        .Some(s) => s.iter.at == {at} && s.top_group == {top}u64 && s.done == {done}
            && s.bottom_group == {bottom}u64 && s.oldest_buffered_group == {oldest}u64
            && s.dropped_group == {dropped}u64 && {" && ".join(checks)},
        .None => false,
    }}
"""
        return tests + "}\n"

    def test_interleaved_cursors(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            items = self.translate(cursor.ITERTOOLS / "Cargo.toml", root)
            _, tests = self.group_fixtures()
            tests += """
pub struct TripleKey { calls: u32 }
impl baport.BaTrait_groupbylazy_KeyFunction<i32, i32> for TripleKey {
    fn call_mut_ref_A(mut arg0: Self, arg1: i32) -> i32 { arg0.calls += 1
        arg1 / 3 }
}
"""
            tests += self.trace(root, items, False)
            tests += self.trace(root, items, True)
            tests += """
test "first is already owned even while the parent is borrowed" {
    let owner = BaBufferedOwner<GroupInner<u64, RangeProbe, ChunkIndex, i32>> {
        token: 82, index: 4, state: .None
    }
    let child = BaItemCursor<GroupInner<u64, RangeProbe, ChunkIndex, i32>, i32> {
        token: 82, index: 3, first: .Some(22)
    }
    assert groupbylazy__Chunk__a__I__next<i32, RangeProbe>(mut child, mut owner) == Option<i32>.Some(22)
    assert child.first.is_none() && owner.state.is_none() && owner.index == 4u64
}
"""
            self.native(root, tests, 3)
            port = root / "port"
            conflict = ["namespace baport"]
            for name, token, first, call in [
                ("other owner", 8, ".Some(1)", "next<i32, RangeProbe>(mut c, mut owner)"),
                ("busy while polling", 7, ".None", "next<i32, RangeProbe>(mut c, mut owner)"),
                ("busy while dropping", 7, ".Some(1)", "drop<i32, RangeProbe>(c, mut owner)"),
            ]:
                conflict.append(f"""
test "{name}" {{
    let owner = BaBufferedOwner<GroupInner<u64, RangeProbe, ChunkIndex, i32>> {{
        token: 7, index: 1, state: .None
    }}
    let c = BaItemCursor<GroupInner<u64, RangeProbe, ChunkIndex, i32>, i32> {{
        token: {token}, index: 0, first: {first}
    }}
    groupbylazy__Chunk__a__I__{call}
    assert true
}}
""")
            (port / "conflict.blood").write_text("\n".join(conflict))
            result = subprocess.run(
                ["blood", "test", "conflict.blood", "--engine", "native", "--db", root / "conflict.db"],
                text=True, cwd=port, capture_output=True,
            )
            output = result.stdout + result.stderr
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("failed=3", output, output)
            self.assertIn("assertion_failed", output, output)

    def test_unproven_cursor_effects(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            module = (cursor.ITERTOOLS / "src/groupbylazy.rs").read_text()
            changes = {
                "Groups { parent: self }": "self.index.set(5); Groups { parent: self }",
                "self.parent.index.set(index + 1)": "self.parent.index.set(index + 2)",
                "self.parent.drop_group(self.index)": "self.parent.drop_group(self.index + 1)",
                "self.parent.step(self.index)": "self.parent.step(self.index + 1)",
            }
            for before, after in changes.items():
                self.assertIn(before, module)
                module = module.replace(before, after)
            src.write_text(f"""
extern crate alloc;
#[macro_use]
#[path = "{(cursor.ITERTOOLS / 'src/impl_macros.rs').resolve().as_posix()}"]
mod impl_macros;
""" + module)
            items = self.translate(src, root)
            for name in ["__a_ChunkBy_K__I__F__into_iter", "Groups__a__K__I__F__next",
                         "Chunks__a__I__next", "Group__a__K__I__F__drop", "Chunk__a__I__drop",
                         "Group__a__K__I__F__next", "Chunk__a__I__next"]:
                self.assertTrue(items[name], name)
            self.assertIsNone(items["__a_IntoChunks_I__into_iter"])


if __name__ == "__main__":
    unittest.main()
