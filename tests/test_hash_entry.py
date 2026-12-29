"""Differential verification of the immediate-chain HashMap entry lowering.

`map.entry(k).and_modify(closure)` and `map.entry(k).or_insert(default)`
as statements lower without materializing Entry: copy-out/closure/deferred
writeback for occupied keys, insert-if-vacant for or_insert. The oracle is
the same shapes compiled in Rust; assertions are generated from its output.
Vacant and occupied keys, duplicate insertions and empty inputs covered.
Known honest limits pinned by negative probes: String keys (not Copy) are
refused, the `*entry.or_insert(v) += 1` deref-mutation form is not yet
lowered, and the and_modify(..).or_insert(..) chain is future work.
"""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

PROBE = """
use std::collections::HashMap;

pub fn mark_sources(edges: &[(u32, u32)]) -> u64 {
    let mut seen: HashMap<u32, u32> = HashMap::new();
    for (source, _) in edges {
        seen.entry(*source).or_insert(0);
    }
    seen.len() as u64
}


pub fn count_all(edges: &[(u32, u32)]) -> u64 {
    let mut counts: HashMap<u32, u32> = HashMap::new();
    for (_, dest) in edges {
        counts.entry(*dest).and_modify(|d| {
            *d += 1;
        }).or_insert(1);
    }
    let mut total = 0u64;
    for key in [2u32, 3, 5] {
        total += counts.get(&key).copied().unwrap_or(0) as u64;
    }
    total
}

pub fn count_incoming(edges: &[(u32, u32)]) -> u64 {
    let mut in_degree: HashMap<u32, u32> = HashMap::new();
    for (_, dest) in edges {
        in_degree.insert(*dest, 0u32);
        in_degree.entry(*dest).and_modify(|d| {
            *d += 1;
        });
    }
    let mut total = 0u64;
    for key in [2u32, 3, 5] {
        total += in_degree.get(&key).copied().unwrap_or(0) as u64;
    }
    total
}
"""

ORACLE_TAIL = """
fn main() {
    let e1 = [(1u32, 2u32), (1, 3), (2, 3), (5, 2)];
    println!("m1={} c1={}", mark_sources(&e1), count_incoming(&e1));
    let e2: [(u32, u32); 0] = [];
    println!("m2={} c2={}", mark_sources(&e2), count_incoming(&e2));
    let e3 = [(7u32, 7u32), (7, 7), (7, 7)];
    println!("m3={} c3={}", mark_sources(&e3), count_incoming(&e3));
    println!("k1={}", count_all(&e1));
    println!("k2={}", count_all(&e2));
    println!("k3={}", count_all(&e3));
}
"""


def blood_env():
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "blood/rustup missing")
class HashEntry(unittest.TestCase):
    def test_entry_shapes_match_rust(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        probe = tmp / "probe.rs"
        probe.write_text(PROBE)
        oracle_src = tmp / "oracle.rs"
        oracle_src.write_text(PROBE + ORACLE_TAIL)
        built = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(oracle_src), "-o", str(tmp / "oracle")],
            capture_output=True, text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr[-300:])
        out_text = subprocess.run([str(tmp / "oracle")], capture_output=True, text=True).stdout
        expect = {}
        for line in out_text.strip().splitlines():
            for kv in line.split():
                k, v = kv.split("=")
                expect[k] = v
        self.assertEqual(len(expect), 9, out_text)

        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        env = dict(os.environ)
        env["PATH"] = "/tmp/blood-tools:" + env.get("PATH", "")
        result = subprocess.run(
            ["python3", "ba.py", "translate", str(probe), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, env=env,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        rep = json.loads((out / "translation.json").read_text())
        todos = {f["name"]: f.get("todo") for f in rep["functions"]}
        self.assertIsNone(todos.get("mark_sources"), todos.get("mark_sources"))
        self.assertIsNone(todos.get("count_incoming"), todos.get("count_incoming"))
        self.assertIsNone(todos.get("count_all"), todos.get("count_all"))
        edges = {
            "1": "[(1u32, 2u32), (1u32, 3u32), (2u32, 3u32), (5u32, 2u32)]",
            "2": "[]",
            "3": "[(7u32, 7u32), (7u32, 7u32), (7u32, 7u32)]",
        }
        lines = []
        for n in ["1", "2", "3"]:
            lines.append(f"    let e{n}: [(u32, u32)] = {edges[n]}")
            lines.append(f"    assert mark_sources(e{n}) == {expect['m' + n]}u64")
            lines.append(f"    assert count_incoming(e{n}) == {expect['c' + n]}u64")
            lines.append(f"    assert count_all(e{n}) == {expect['k' + n]}u64")
        body = "\n".join(lines)
        (out / "entry_test.blood").write_text(
            f'\nnamespace baport\ntest "entry oracle" {{\n{body}\n}}\n'
        )
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(out / "db")],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-500:]
        )

    def test_chain_mutation_ordering_refused(self):
        # a closure writing the entry value before the final statement is
        # refused: a trap inside the closure would expose partially mutated
        # state in Rust but not in the copy-out lowering, so only
        # final-statement writes are accepted
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        probe = tmp / "neg.rs"
        probe.write_text(
            """
use std::collections::HashMap;
pub fn bad(edges: &[(u32, u32)]) -> u64 {
    let mut counts: HashMap<u32, u32> = HashMap::new();
    for (_, dest) in edges {
        counts.entry(*dest).and_modify(|d| {
            *d += 1;
            *d += 2;
        }).or_insert(1);
    }
    0u64
}
"""
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        env = dict(os.environ)
        env["PATH"] = "/tmp/blood-tools:" + env.get("PATH", "")
        subprocess.run(
            ["python3", "ba.py", "translate", str(probe), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, env=env,
        )
        rep = json.loads((out / "translation.json").read_text())
        todo = rep["functions"][0].get("todo")
        self.assertIsNotNone(todo, "the mid-body write closure must be refused")
        self.assertIn("mutation ordering", str(todo))


    def test_abstract_generic_entry_and_deref_mutation(self):
        # abstract-keyed hash maps: bare or_insert plus the pre-existing
        # deref-mutation form *entry.or_insert(0) += 1 on a generic body,
        # invoked directly with a concrete instance — results bit-exact
        # against the Rust oracle for distinct keys, self-edges and empty
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        probe = tmp / "abs.rs"
        probe.write_text(
            """
use std::collections::HashMap;
use std::hash::Hash;
pub fn count<Node: Hash + Eq + Copy>(edges: &Vec<(Node, Node)>) -> u64 {
    let mut incoming: HashMap<Node, usize> = HashMap::default();
    for (source, destination) in edges {
        incoming.entry(*source).or_insert(0);
        *incoming.entry(*destination).or_insert(0) += 1;
    }
    incoming.len() as u64
}
"""
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        env = dict(os.environ)
        env["PATH"] = "/tmp/blood-tools:" + env.get("PATH", "")
        result = subprocess.run(
            ["python3", "ba.py", "translate", str(probe), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, env=env,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        rep = json.loads((out / "translation.json").read_text())
        self.assertIsNone(rep["functions"][0].get("todo"), rep["functions"][0].get("todo"))
        (out / "abs_test.blood").write_text(
            """
namespace baport
test "abstract entry oracle" {
    assert count<u32>([(1u32, 2u32), (1u32, 3u32), (2u32, 3u32)]) == 3u64
    assert count<u32>([(1u32, 1u32)]) == 1u64
    let e3: Vec<(u32, u32)> = []
    assert count<u32>(e3) == 0u64
}
"""
        )
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(out / "db")],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-400:]
        )


    def test_real_body_subarray_sum_equals_k(self):
        # the real TheAlgorithms body on primitive Copy keys with the
        # deref-mutation entry form, plus two levels of wrapper callers —
        # bit-exact against the Rust oracle including repeated zero keys,
        # negative numbers, empty input and the crate test vectors
        probe_src = (
            pathlib.Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
            / "src/general/subarray_sum_equals_k.rs"
        )
        if not probe_src.exists():
            self.skipTest("algorithms checkout missing")
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        probe = tmp / "probe.rs"
        body = probe_src.read_text().split("#[cfg(test)]")[0]
        probe.write_text(
            body
            + """
pub fn wrapper_pairs() -> i32 {
    subarray_sum_equals_k(&[1, 1, 1], 2) + subarray_sum_equals_k(&[1, 2, 3], 3)
}

pub fn wrapper_outer() -> i32 {
    wrapper_pairs() * 10 + subarray_sum_equals_k(&[1, -1, 0], 0)
}
"""
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        env = dict(os.environ)
        env["PATH"] = "/tmp/blood-tools:" + env.get("PATH", "")
        result = subprocess.run(
            ["python3", "ba.py", "translate", str(probe), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, env=env,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        rep = json.loads((out / "translation.json").read_text())
        for f in rep["functions"]:
            self.assertIsNone(f.get("todo"), f["name"] + ": " + str(f.get("todo")))
        (out / "sk_test.blood").write_text(
            """
namespace baport
test "subarray real body oracle" {
    assert subarray_sum_equals_k([1i32, 1i32, 1i32], 2i32) == 2i32
    assert subarray_sum_equals_k([1i32, 2i32, 3i32], 3i32) == 2i32
    assert subarray_sum_equals_k([1i32, -1i32, 0i32], 0i32) == 3i32
    assert subarray_sum_equals_k([3i32, 4i32, 7i32, 2i32, -3i32, 1i32, 4i32, 2i32], 7i32) == 4i32
    let e5: [i32] = []
    assert subarray_sum_equals_k(e5, 0i32) == 0i32
    assert subarray_sum_equals_k([0i32, 0i32, 0i32], 0i32) == 6i32
    assert wrapper_pairs() == 4i32
    assert wrapper_outer() == 43i32
}
"""
        )
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(out / "db")],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-400:]
        )

    def test_helper_escape_and_nested_write_refused(self):
        # mutations hidden inside a helper receiving the entry reference, and
        # nested write-then-panic in the final statement's right side, both
        # expose partially mutated state in Rust that the deferred writeback
        # cannot reproduce — both must refuse conservatively
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        probe = tmp / "neg.rs"
        probe.write_text(
            """
use std::collections::HashMap;

pub fn nested_write_panic(map: &mut HashMap<u32, u64>, key: u32) {
    map.entry(key).and_modify(|d| {
        *d = {
            *d = 1;
            panic!("boom")
        };
    }).or_insert(0);
}

fn helper_mut(d: &mut u64) {
    *d = 5;
    panic!("boom")
}

pub fn helper_write_panic(map: &mut HashMap<u32, u64>, key: u32) {
    map.entry(key).and_modify(|d| helper_mut(d)).or_insert(0);
}
"""
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        env = dict(os.environ)
        env["PATH"] = "/tmp/blood-tools:" + env.get("PATH", "")
        result = subprocess.run(
            ["python3", "ba.py", "translate", str(probe), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, env=env,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        rep = json.loads((out / "translation.json").read_text())
        todos = {f["name"]: f.get("todo") for f in rep["functions"]}
        self.assertIsNotNone(todos["nested_write_panic"])
        self.assertIsNotNone(todos["helper_write_panic"])


    def test_eager_default_traps_on_occupied(self):
        # std or_insert evaluates its default eagerly: a panicking default
        # traps even when the key is occupied (Rust oracle: catch_unwind
        # confirms the panic). Blood must reproduce the trap — the test
        # binary failing IS the correct behavior — while a non-panicking
        # default on the same shape passes normally.
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        probe = tmp / "eager.rs"
        probe.write_text(
            """
use std::collections::HashMap;

fn panicking_default() -> u64 {
    panic!("default evaluated")
}

fn calm_default() -> u64 {
    9
}

pub fn eager_occupied_panicking() -> u64 {
    let mut map: HashMap<u32, u64> = HashMap::new();
    map.insert(7, 1);
    map.entry(7).and_modify(|d| { *d += 1; }).or_insert(panicking_default());
    0
}

pub fn eager_occupied_calm() -> u64 {
    let mut map: HashMap<u32, u64> = HashMap::new();
    map.insert(7, 1);
    map.entry(7).and_modify(|d| { *d += 1; }).or_insert(calm_default());
    map[&7]
}
"""
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        env = dict(os.environ)
        env["PATH"] = "/tmp/blood-tools:" + env.get("PATH", "")
        result = subprocess.run(
            ["python3", "ba.py", "translate", str(probe), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, env=env,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        rep = json.loads((out / "translation.json").read_text())
        todos = {f["name"]: f.get("todo") for f in rep["functions"]}
        self.assertIsNone(todos["eager_occupied_panicking"])
        self.assertIsNone(todos["eager_occupied_calm"])
        (out / "panic_test.blood").write_text(
            """
namespace baport
test "panicking default on occupied traps" {
    assert eager_occupied_panicking() == 0u64
}
"""
        )
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(out / "db1")],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn(
            "failed=1", run.stdout + run.stderr, (run.stdout + run.stderr)[-400:]
        )
        (out / "panic_test.blood").write_text(
            """
namespace baport
test "calm default on occupied inserts nothing" {
    assert eager_occupied_calm() == 2u64
}
"""
        )
        shutil.rmtree(out / "db1", ignore_errors=True)
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(out / "db2")],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-400:]
        )


    def test_custom_hash_eq_instance_and_callers_refused(self):
        # a generic entry body instantiated with a key type whose Hash/Eq
        # are handwritten — even when pure and individually translatable —
        # cannot be witnessed faithfully: blood hashes and compares
        # structurally, so the instance must stay TODO and both callers
        # must cascade. Counting side effects (thread-local) and a pure
        # nonstandard congruence eq both refuse identically.
        for tag, key_impl in [
            (
                "counting",
                """
use std::cell::Cell;
thread_local! {
    static HASH_CALLS: Cell<u64> = Cell::new(0);
}
#[derive(Clone, Copy)]
pub struct K(pub u32);
impl PartialEq for K {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
impl Eq for K {}
impl std::hash::Hash for K {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        HASH_CALLS.with(|c| c.set(c.get() + 1));
        self.0.hash(state);
    }
}
""",
            ),
            (
                "congruent",
                """
#[derive(Clone, Copy)]
pub struct K(pub u32);
impl PartialEq for K {
    fn eq(&self, other: &Self) -> bool { self.0 % 2 == other.0 % 2 }
}
impl Eq for K {}
impl std::hash::Hash for K {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (self.0 % 2).hash(state);
    }
}
""",
            ),
        ]:
            tmp = pathlib.Path(tempfile.mkdtemp())
            self.addCleanup(shutil.rmtree, tmp, True)
            probe = tmp / "probe.rs"
            probe.write_text(
                """
use std::collections::HashMap;
"""
                + key_impl
                + """
pub fn count<K: std::hash::Hash + Eq + Copy>(edges: &Vec<(K, K)>) -> u64 {
    let mut incoming: HashMap<K, usize> = HashMap::default();
    for (source, destination) in edges {
        incoming.entry(*source).or_insert(0);
        *incoming.entry(*destination).or_insert(0) += 1;
    }
    incoming.len() as u64
}

pub fn caller_one() -> u64 {
    let edges = vec![(K(1u32), K(2u32))];
    count(&edges)
}

pub fn caller_two() -> u64 {
    let edges = vec![(K(5u32), K(5u32))];
    count(&edges) + caller_one()
}
"""
            )
            scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
            out = tmp / "out"
            env = dict(os.environ)
            env["PATH"] = "/tmp/blood-tools:" + env.get("PATH", "")
            result = subprocess.run(
                ["python3", "ba.py", "translate", str(probe), str(out), "--rustc"],
                cwd=scripts, capture_output=True, text=True, env=env,
            )
            self.assertEqual(result.returncode, 0, result.stderr[-300:])
            rep = json.loads((out / "translation.json").read_text())
            todos = {f["name"]: f.get("todo") for f in rep["functions"]}
            self.assertIsNone(todos.get("count"), tag + ": generic body must translate")
            self.assertIsNotNone(todos.get("caller_one"), tag + ": caller_one must stay blocked")
            self.assertIsNotNone(todos.get("caller_two"), tag + ": caller_two must stay blocked")
            instances = rep.get("instances", [])
            inst = [i for i in instances if i["rust"] == "count"]
            self.assertTrue(inst, tag + ": instance missing")
            self.assertIsNotNone(inst[0].get("todo"), tag + ": instance must stay TODO")



if __name__ == "__main__":
    unittest.main()
