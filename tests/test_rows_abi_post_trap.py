"""Host-ABI post-trap comparison: caller panics after the child returns.

The exported blood scenario inserts and removes through the real AVL
module (rows conversion included), mirroring the tree fingerprint through
the Host provider after each step, then traps in the caller after the
child mutations committed. The Rust side replays the same operations
under catch_unwind. Required: identical event streams up to the trap, a
nonzero trap code through blood_last_trap_code, and the final state
matching the rust-observable post-trap tree — proving copy-representation
writeback commits before any subsequent trap exactly as Rust exposes the
mutations.
"""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REAL = pathlib.Path(
    os.environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust")
) / "src/data_structures/avl_tree.rs"

LIB = """pub mod avl_tree;
use avl_tree::AVLTree;
pub fn insert_one(tree: &mut AVLTree<u32>, x: u32) -> bool {
    tree.insert(x)
}
pub fn fingerprint(tree: &AVLTree<u32>) -> u64 {
    let mut acc = 0u64;
    for probe in [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 10] {
        acc = acc * 2 + if tree.contains(&probe) { 1u64 } else { 0u64 };
    }
    acc
}
pub fn build_tree() -> AVLTree<u32> {
    AVLTree::new()
}
pub fn remove_one(tree: &mut AVLTree<u32>, x: u32) -> bool {
    tree.remove(&x)
}
"""

BRIDGE = """
namespace baport
extern service Host {
    fn record(step: i32, fp: u64) -> i32 = "host_record"
}
@export("scenario")
pub fn scenario(mode: i32) -> i32 {
    provide { Host } {
        let tree = build_tree()
        insert_one(mut tree, 5u32)
        assert Host.record(1, fingerprint(tree)) == 0
        insert_one(mut tree, 3u32)
        assert Host.record(2, fingerprint(tree)) == 0
        insert_one(mut tree, 8u32)
        assert Host.record(3, fingerprint(tree)) == 0
        insert_one(mut tree, 1u32)
        assert Host.record(4, fingerprint(tree)) == 0
        remove_one(mut tree, 3u32)
        assert Host.record(5, fingerprint(tree)) == 0
        if mode == 1 {
            assert false
        }
        0
    }
}
"""

HOST = '''
use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
mod avl_tree;
use avl_tree::AVLTree;

thread_local! {
    static EVENTS: RefCell<Vec<(i32, u64)>> = RefCell::new(Vec::new());
}

#[unsafe(no_mangle)]
extern "C" fn host_record(step: i32, fp: u64) -> i32 {
    EVENTS.with(|e| e.borrow_mut().push((step, fp)));
    0
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn scenario(mode: i32) -> i32;
}

fn fingerprint(tree: &AVLTree<u32>) -> u64 {
    let mut acc = 0u64;
    for probe in [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 10] {
        acc = acc * 2 + if tree.contains(&probe) { 1u64 } else { 0u64 };
    }
    acc
}

fn rust_scenario(mode: i32, events: &mut Vec<(i32, u64)>) {
    let mut tree = AVLTree::new();
    for (i, key) in [5u32, 3, 8, 1].iter().enumerate() {
        tree.insert(*key);
        events.push((i as i32 + 1, fingerprint(&tree)));
    }
    tree.remove(&3);
    events.push((5, fingerprint(&tree)));
    if mode == 1 {
        panic!("caller after child writes");
    }
}

fn main() {
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        scenario(1);
        let code = blood_last_trap_code();
        blood_thread_leave();
        assert_ne!(code, 0, "blood trap must be reported through the ABI");
    }
    let blood_events = EVENTS.with(|e| e.borrow().clone());
    let mut rust_events: Vec<(i32, u64)> = Vec::new();
    let outcome = catch_unwind(AssertUnwindSafe(|| rust_scenario(1, &mut rust_events)));
    assert!(outcome.is_err(), "rust must panic as well");
    assert_eq!(blood_events, rust_events, "event streams must match exactly");
    assert_eq!(blood_events.len(), 5, "all five steps observed before the trap");
    let mut verify_tree = AVLTree::new();
    for k in [5u32, 3, 8, 1] { verify_tree.insert(k); }
    verify_tree.remove(&3);
    assert_eq!(blood_events.last().unwrap().1, fingerprint(&verify_tree),
               "state mutated before the trap matches the rust-observable state");
    println!("ABI-POST-TRAP-OK");
}
'''


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and REAL.exists(),
    "blood/cargo/pinned clone missing",
)
class RowsAbiPostTrap(unittest.TestCase):
    def test_mutations_before_trap_match_catch_unwind(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "c"
        (crate / "src").mkdir(parents=True)
        shutil.copy(REAL, crate / "src/avl_tree.rs")
        (crate / "src/lib.rs").write_text(LIB)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "c"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        rep = json.loads((out / "translation.json").read_text())
        todos = {f["name"]: f.get("todo") for f in rep["functions"]}
        for key in ("insert_one", "fingerprint", "build_tree", "remove_one"):
            self.assertIsNone(todos.get(key), f"{key}: {todos.get(key)}")
        (out / "bridge.blood").write_text(BRIDGE)
        pkg = out / "package.blood"
        pkg.write_text(pkg.read_text().replace(
            "\n}", '\n    ffi: Ffi { symbols: ["scenario", "host_record"] }\n}'))
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(tmp / "ffi.db"), "--release",
             "--emit", "staticlib", "-o", str(tmp / "libowner.a")],
            cwd=out, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, (build.stderr or build.stdout)[-400:])
        shutil.copy(REAL, tmp / "avl_tree.rs")
        host = tmp / "host.rs"
        host.write_text(HOST)
        compile = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(tmp), "-o", str(tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile.returncode, 0, compile.stderr[-400:])
        run = subprocess.run([str(tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-300:] + run.stdout[-200:])
        self.assertIn("ABI-POST-TRAP-OK", run.stdout)

    def test_treap_mutations_before_trap_match_catch_unwind(self):
        treap_src = REAL.parent / "treap.rs"
        if not treap_src.exists():
            self.skipTest("treap source missing")
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "c"
        (crate / "src").mkdir(parents=True)
        shutil.copy(treap_src, crate / "src/treap.rs")
        (crate / "src/lib.rs").write_text(
            "pub mod treap;\nuse treap::Treap;\n"
            "pub fn insert_one(tree: &mut Treap<u32>, x: u32) -> bool { tree.insert(x) }\n"
            "pub fn fingerprint(tree: &Treap<u32>) -> u64 {\n"
            "    let mut acc = 0u64;\n"
            "    for probe in [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 10] {\n"
            "        acc = acc * 2 + if tree.contains(&probe) { 1u64 } else { 0u64 };\n"
            "    }\n    acc\n}\n"
            "pub fn build_tree() -> Treap<u32> { Treap::new() }\n"
            "pub fn remove_one(tree: &mut Treap<u32>, x: u32) -> bool { tree.remove(&x) }\n"
        )
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "c"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        rep = json.loads((out / "translation.json").read_text())
        todos = {f["name"]: f.get("todo") for f in rep["functions"]}
        for key in ("insert_one", "fingerprint", "build_tree", "remove_one"):
            self.assertIsNone(todos.get(key), f"{key}: {todos.get(key)}")
        treap_bridge = BRIDGE.replace(
            "@export(\"scenario\")",
            """layer FixedClock: BaClock {
    fn since_unix_epoch() -> std.Result<BaDuration, BaDurationError> {
        .Ok(BaDuration { secs: 42u64, nanos: 1u32 })
    }
}
@export(\"scenario\")""").replace(
            "provide { Host } {", "provide { Host, FixedClock } {")
        (out / "bridge.blood").write_text(treap_bridge)
        pkg = out / "package.blood"
        pkg.write_text(pkg.read_text().replace(
            "\n}", '\n    ffi: Ffi { symbols: ["scenario", "host_record"] }\n}'))
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(tmp / "ffi.db"), "--release",
             "--emit", "staticlib", "-o", str(tmp / "libowner.a")],
            cwd=out, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, (build.stderr or build.stdout)[-400:])
        shutil.copy(treap_src, tmp / "avl_tree.rs")
        host = tmp / "host.rs"
        # the host module file is named avl_tree.rs in HOST but carries the
        # treap source: adjust the type references
        host_text = HOST.replace("AVLTree", "Treap")
        host.write_text(host_text)
        compile = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(tmp), "-o", str(tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile.returncode, 0, compile.stderr[-400:])
        run = subprocess.run([str(tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-300:] + run.stdout[-200:])
        self.assertIn("ABI-POST-TRAP-OK", run.stdout)



if __name__ == "__main__":
    unittest.main()
