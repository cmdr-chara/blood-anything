"""Boundary documentation for the host-ABI post-trap comparison.

The meaningful positive case — a trap inside the rows frame after the
descent, observable through the FFI boundary — requires a user key type
whose Ord::cmp panics on a poison value. That path is currently blocked
by the generic-ordering gap: blood cannot order user structs in generic
dispatch without instance-substituted lowering, so the driver surfaces
"unsupported ordering". This suite pins the blocker exactly: when the
instance lowering lands, the assertions here flip and the full harness
(single exported call, Host.record mirroring, catch_unwind comparison —
design in the continuity notes) can be built on validated mechanics.

Validated separately: the FFI trap channel itself — a trapping exported
function reports blood_last_trap_code() nonzero, the process survives
and later calls succeed.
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


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and REAL.exists(),
    "blood/cargo/pinned clone missing",
)
class RowsAbiTrap(unittest.TestCase):
    def test_user_key_ordering_boundary(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "c"
        (crate / "src").mkdir(parents=True)
        shutil.copy(REAL, crate / "src/avl_tree.rs")
        (crate / "src/lib.rs").write_text(
            "pub mod avl_tree;\n"
            "use avl_tree::AVLTree;\n"
            "use std::cmp::Ordering;\n"
            "pub struct Key(pub u32);\n"
            "impl PartialEq for Key {\n"
            "    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }\n"
            "}\n"
            "impl Eq for Key {}\n"
            "impl PartialOrd for Key {\n"
            "    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }\n"
            "}\n"
            "impl Ord for Key {\n"
            "    fn cmp(&self, other: &Self) -> Ordering {\n"
            "        if self.0 == 666 || other.0 == 666 { panic!(\"poison\"); }\n"
            "        self.0.cmp(&other.0)\n"
            "    }\n"
            "}\n"
            "pub fn insert_key(tree: &mut AVLTree<Key>, x: u32) -> bool {\n"
            "    tree.insert(Key(x))\n"
            "}\n"
        )
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "abiavl"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        self.assertTrue((out / "translation.json").exists())
        rep = json.loads((out / "translation.json").read_text())
        todos = {f["name"]: f.get("todo") for f in rep["functions"]}
        # the user Ord bodies themselves translate fine — the boundary is
        # purely the generic ordering dispatch on the user struct
        self.assertIsNone(todos.get("Key_cmp"), todos.get("Key_cmp"))
        insert_todo = todos.get("insert_key")
        self.assertIsNotNone(insert_todo, "flip signal: instance lowering landed")
        self.assertIn("unsupported ordering", insert_todo)

    def test_ffi_trap_channel(self):
        # the blood runtime reports traps through the FFI boundary: nonzero
        # trap code, process survives, subsequent calls succeed
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        port = tmp / "port"
        port.mkdir()
        (port / "package.blood").write_text(
            'Package {\n    name: "baport"\n    version: "0.1.0"\n'
            '    toolchain: "0.0.23"\n'
            '    ffi: Ffi { symbols: ["trapping", "clean"] }\n}\n'
        )
        (port / "port.blood").write_text(
            "namespace baport\n\n"
            '@export("trapping")\npub fn trapping(x: i32) -> i32 {\n'
            "    if x == 0 {\n        assert false\n    }\n    x + 1\n}\n\n"
            '@export("clean")\npub fn clean(x: i32) -> i32 {\n    x * 2\n}\n'
        )
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(tmp / "ffi.db"), "--release",
             "--emit", "staticlib", "-o", str(tmp / "libowner.a")],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, (build.stderr or build.stdout)[-300:])
        host = tmp / "host.rs"
        host.write_text(
            '#[link(name = "owner", kind = "static")]\n'
            'unsafe extern "C" {\n'
            "    fn blood_thread_enter() -> i32;\n"
            "    fn blood_thread_leave();\n"
            "    fn blood_last_trap_code() -> i32;\n"
            "    fn trapping(x: i32) -> i32;\n"
            "    fn clean(x: i32) -> i32;\n"
            "}\n"
            "fn main() {\n    unsafe {\n"
            "        assert_eq!(blood_thread_enter(), 0);\n"
            "        assert_eq!(clean(21), 42);\n"
            "        assert_eq!(blood_last_trap_code(), 0);\n"
            "        trapping(0);\n"
            "        assert_ne!(blood_last_trap_code(), 0);\n"
            "        assert_eq!(clean(3), 6);\n"
            "        assert_eq!(trapping(5), 6);\n"
            "        blood_thread_leave();\n"
            "    }\n}\n"
        )
        compile = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(tmp), "-o", str(tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile.returncode, 0, compile.stderr[-300:])
        run = subprocess.run([str(tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-300:])


if __name__ == "__main__":
    unittest.main()
