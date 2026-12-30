"""Replay deletion on real input traces. Compare every remaining key in visit order."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_set_visit import audited_removal, check_graph, rows_literal, source
from test_typed import installed


DRIVER = r"""
fn snapshot(g: &DecrementalConnectivity) -> Vec<Vec<usize>> {
    g.adjacent.iter().map(|s| s.iter().copied().collect()).collect()
}

fn main() {
    for capacity in [0, 4, 64, 128] {
        let mut a = vec![HashSet::with_capacity(capacity); 9];
        for (x, y) in [(0, 1), (0, 2), (0, 3), (1, 4), (1, 5), (2, 6), (2, 7), (2, 8)] {
            a[x].insert(y);
            a[y].insert(x);
        }
        let mut g = DecrementalConnectivity::new(a).unwrap();
        println!("{:?}", snapshot(&g));
        std::panic::set_hook(Box::new(|_| {}));
        for (u, v) in [(0, 3), (7, 2), (1, 0), (2, 0), (4, 1), (2, 6), (8, 2), (1, 5)] {
            g.delete(u, v);
            assert_eq!(g.connected(u,v), Some(false));
            println!("[{u},{v},{:?},{:?},{},{:?},{}]",
                     snapshot(&g), g.component, g.count, g.visited, g.dfs_id);
            if (u,v) == (0,3) {
                assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| g.delete(u, v))).is_err());
            }
        }
    }
}
"""


def cases(lines, prefix=""):
    method = prefix + "DecrementalConnectivity_"
    assert len(lines) == 36
    for i in range(0, len(lines), 9):
        initial = rows_literal(json.loads(lines[i]))
        body = [f'match try {method}new({initial}) {{',
                '.Err(_) => assert false, .Ok(g) => {']
        for line in lines[i+1:i+9]:
            u, v, rows, component, count, visited, dfs = json.loads(line)
            body.extend([
                f'{method}delete(mut g, {u}, {v})',
                f'assert g.component == {component}',
                f'assert g.count == {count}u64',
                f'assert g.visited == {visited}',
                f'assert g.dfs_id == {dfs}u64',
                f'assert {method}connected(g, {u}, {v}) == Option<bool>.Some(false)',
            ])
            for at, row in enumerate(rows):
                body.append(f'assert g.adjacent[{at}].order == {row}')
        yield f'test "cut {i}" {{\n' + "\n".join(body) + "\n} } }"


@unittest.skipUnless(installed(), "requires installed tools")
class SetDelete(unittest.TestCase):
    @unittest.skipUnless((CHECKOUT / "Cargo.toml").exists(), "requires TheAlgorithms/Rust")
    def test_pinned(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source(), DRIVER)
            meta = json.loads((port / "translation.json").read_text())
            if not check_graph(self, root, meta):
                return
            native(root, port, list(cases(rows)))
            with (port / "port.blood").open("a") as module:
                module.write(f"""
test "missing edge" {{
    match try DecrementalConnectivity_new({rows_literal(json.loads(rows[0]))}) {{
        .Err(_) => (),
        .Ok(g) => {{
            DecrementalConnectivity_delete(mut g, 0, 3)
            DecrementalConnectivity_delete(mut g, 0, 3)
        }}
    }}
}}
""")
            run = subprocess.run(
                ["blood", "test", "baport.missing edge", "--engine", "native", "--db", root / "trap"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
            self.assertIn("blood trap:", output)

    def test_boundary(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, lines = translate_and_run(root, BOUNDARY, ORACLE)
            meta = json.loads((port / "translation.json").read_text())
            blocked = {r["rust"]: r["todo"] for r in meta["functions"] if r["todo"]}
            negative = {"alias", "insert", "computed", "custom", "escape", "rebuild", "effect"}
            if not audited_removal(root):
                self.assertEqual(set(blocked), negative | {"erase", "wrapper"})
                self.assertEqual(blocked["erase"], "unproven hash set visit order")
                self.assertFalse(any(r["rust"] == "erase" and not r["todo"] for r in meta["instances"]))
                return
            self.assertEqual(set(blocked), negative)
            special = [r["name"] for r in meta["instances"] if r["rust"] == "erase" and not r["todo"]]
            self.assertEqual(len(special), 1)
            probes = []
            for op in ["erase<u32>", special[0], "wrapper"]:
                init = json.loads(lines[0])
                body = [f"let g = Graph {{ rows: [BaSetVisit<u32> {{ order: {init} }}] }}"]
                for line in lines[1:]:
                    key, found, after = json.loads(line)
                    extra = "" if op == "wrapper" else ", 19u32"
                    body.append(f"assert {op}(mut g, 0, {key}u32{extra}) == ({json.dumps(found)}, 19u32)")
                    body.append(f"assert g.rows[0].order == {after}")
                probes.append(f'test "remove {op}" {{\n' + "\n".join(body) + "\n}")
            native(root, port, probes)


BOUNDARY = """
use std::collections::HashSet;
pub struct Graph { rows: Vec<HashSet<u32>> }
pub fn erase<T: Copy>(g: &mut Graph, row: usize, key: u32, tag: T) -> (bool, T) {
    (g.rows[row].remove(&key), tag)
}
pub fn wrapper(g: &mut Graph, row: usize, key: u32) -> (bool,u32) {
    erase(g, row, key, 19)
}
pub fn alias(g: &mut Graph, row: usize, key: u32) -> bool {
    let r = &mut g.rows[row];
    r.remove(&key)
}
pub fn insert(g: &mut Graph, row: usize, key: u32) -> bool {
    g.rows[row].remove(&key);
    g.rows[row].insert(key)
}
pub fn computed(g: &mut Graph, row: usize, key: u32) -> bool {
    g.rows[row+1].remove(&key)
}
pub fn effect(g: &mut Graph, row: usize, key: u32, count: &mut u32) -> bool {
    g.rows[row].remove(&{ *count += 1; key })
}
pub fn escape(g: &mut Graph, row: usize) -> &mut HashSet<u32> { &mut g.rows[row] }
pub fn rebuild(g: &mut Graph, row: usize) { g.rows[row] = HashSet::new(); }
pub struct Other { rows: Vec<HashSet<u32, std::hash::BuildHasherDefault<std::hash::DefaultHasher>>> }
pub fn custom(g: &mut Other, row: usize, key: u32) -> bool { g.rows[row].remove(&key) }
"""
ORACLE = """
fn main() {
    let mut g = Graph { rows: vec![(0..80).chain([u32::MAX]).collect()] };
    println!("{:?}", g.rows[0].iter().collect::<Vec<_>>());
    for key in [21, 77, 21, 0, u32::MAX, 80, 79] {
        let (found, tag) = wrapper(&mut g, 0, key);
        assert_eq!(tag, 19);
        println!("[{key},{found},{:?}]", g.rows[0].iter().collect::<Vec<_>>());
    }
}
"""


if __name__ == "__main__":
    unittest.main()
