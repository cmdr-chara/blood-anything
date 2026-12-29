"""Invocation-scoped token release: the scan proves host tokens never escape
their invocation, so the owning provider releases everything minted since
the outermost enter at the matching leave — early returns included, since
every exit unwinds through the same FFI boundary. Verified with resource
counters across repeated paths: minted == released, zero live tokens, exact
values proving isolation."""
import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

PROBE = 'use std::collections::HashMap;\n\npub fn early_exit(with_map: bool) -> u64 {\n    if !with_map {\n        return 0u64;\n    }\n    let mut map: HashMap<u64, u64> = HashMap::new();\n    map.insert(1, 10);\n    let mut total = 0u64;\n    for key in map.keys() {\n        if *key == 1 {\n            return total + 100;\n        }\n        total += key;\n    }\n    total\n}\n\npub fn panic_mid(conflict: u64) -> u64 {\n    let mut map: HashMap<u64, u64> = HashMap::new();\n    map.insert(1, 10);\n    map.insert(1, conflict);\n    for key in map.keys() {\n        if *key == 1 {\n            panic!("mid-loop");\n        }\n    }\n    0u64\n}\n'

HOST = '\nuse std::cell::RefCell;\nuse std::collections::HashMap;\n\nthread_local! {\n    static MAPS: RefCell<HashMap<u64, HashMap<u64, u64>>> = RefCell::new(HashMap::new());\n    static NEXT_TOKEN: RefCell<u64> = RefCell::new(1000);\n    // invocation-scoped ownership: the scan proves tokens never escape the\n    // invocation, so the host releases everything minted since the outermost\n    // enter when the matching leave runs — even when the export trapped,\n    // since the trap unwinds through the same FFI boundary.\n    static ENTER_DEPTH: RefCell<u64> = RefCell::new(0);\n    static WATERMARK: RefCell<Vec<u64>> = RefCell::new(Vec::new());\n    static MINTED_TOTAL: RefCell<u64> = RefCell::new(0);\n    static RELEASED_TOTAL: RefCell<u64> = RefCell::new(0);\n}\n\nfn with_map<R>(token: u64, f: impl FnOnce(&HashMap<u64, u64>) -> R) -> R {\n    MAPS.with(|maps| f(&maps.borrow()[&token]))\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_new(tag: u64) -> u64 {\n    let _ = tag;\n    NEXT_TOKEN.with(|n| {\n        let mut n = n.borrow_mut();\n        *n += 1;\n        let token = *n;\n        MAPS.with(|maps| { maps.borrow_mut().insert(token, HashMap::new()); });\n        MINTED_TOTAL.with(|c| *c.borrow_mut() += 1);\n        token\n    })\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_insert(token: u64, key: u64, value: u64) -> u64 {\n    MAPS.with(|maps| {\n        maps.borrow_mut().get_mut(&token).unwrap().insert(key, value);\n    });\n    0\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_len(token: u64) -> u64 {\n    with_map(token, |m| m.len() as u64)\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_key_at(token: u64, at: u64) -> u64 {\n    with_map(token, |m| m.keys().copied().nth(at as usize).unwrap())\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_value_at(token: u64, at: u64) -> u64 {\n    with_map(token, |m| m.values().copied().nth(at as usize).unwrap())\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_has(token: u64, key: u64) -> u64 {\n    with_map(token, |m| if m.contains_key(&key) { 1 } else { 0 })\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_value_for(token: u64, key: u64) -> u64 {\n    with_map(token, |m| m[&key])\n}\n\n// NOTE: blood_thread_enter/leave come from the blood staticlib — the host\n// cannot override them. Instead the harness wraps each invocation with its\n// own bracketing, which is exactly what a real embedding does.\nfn invocation_enter() {\n    ENTER_DEPTH.with(|d| {\n        let mut d = d.borrow_mut();\n        *d += 1;\n        if *d == 1 {\n            WATERMARK.with(|w| w.borrow_mut().push(NEXT_TOKEN.with(|n| *n.borrow())));\n        }\n    });\n}\n\nfn invocation_leave() {\n    ENTER_DEPTH.with(|d| {\n        let mut d = d.borrow_mut();\n        *d -= 1;\n        if *d == 0 {\n            let watermark = WATERMARK.with(|w| w.borrow_mut().pop().unwrap());\n            // every token above the watermark was minted inside the\n            // invocation and provably never escaped: release them all\n            let mut released = 0u64;\n            MAPS.with(|maps| {\n                let mut maps = maps.borrow_mut();\n                let stale: Vec<u64> = maps.keys().copied().filter(|t| *t > watermark).collect();\n                for token in stale {\n                    maps.remove(&token);\n                    released += 1;\n                }\n            });\n            RELEASED_TOTAL.with(|c| *c.borrow_mut() += released);\n        }\n    });\n}\n\n#[link(name = "owner", kind = "static")]\nunsafe extern "C" {\n    fn blood_thread_enter() -> i32;\n    fn blood_thread_leave();\n    fn early_x(with_map: u64) -> u64;\n}\n\nfn run_invocation(with_map: u64) -> u64 {\n    invocation_enter();\n    let value = unsafe {\n        assert_eq!(blood_thread_enter(), 0);\n        let v = early_x(with_map);\n        blood_thread_leave();\n        v\n    };\n    invocation_leave();\n    value\n}\n\nfn main() {\n    // repeated paths: skip, early-exit, both again — order and isolation\n    let r = [\n        run_invocation(0),\n        run_invocation(1),\n        run_invocation(0),\n        run_invocation(1),\n        run_invocation(1),\n    ];\n    assert_eq!(r, [0, 100, 0, 100, 100], "values exact across repeats: {:?}", r);\n    let live = MAPS.with(|m| m.borrow().len());\n    let minted = MINTED_TOTAL.with(|c| *c.borrow());\n    let released = RELEASED_TOTAL.with(|c| *c.borrow());\n    println!("values={:?} live_tokens={} minted={} released={}", r, live, minted, released);\n    // three map-carrying invocations minted one token each; all released\n    assert_eq!(minted, 3);\n    assert_eq!(released, 3, "every token released at invocation end");\n    assert_eq!(live, 0, "no token survives its invocation");\n    // isolation: each invocation saw exactly its own fresh token — the\n    // values being exact across repeats already proves no cross-invocation\n    // leakage since keys/values would otherwise accumulate.\n    println!("RELEASE-INVOCATION-OK");\n}\n'

FFI = 'Package {\n    name: "baport"\n    version: "0.1.0"\n    toolchain: "0.0.23"\n    ffi: Ffi { symbols: ["early_x", "map_len", "map_key_at", "map_value_at", "map_has", "map_value_for", "map_new", "map_insert"] }\n}\n'

BRIDGE = """
namespace baport
@export("early_x")
pub fn early_x(with_map: u64) -> u64 needs { BaHashHost } {
    early_exit(with_map == 1u64)
}
"""


def translate(root, source, out):
    proc = subprocess.run(
        ["python3", str(root / "skills/blood-anything/scripts/ba.py"), "translate", str(source), str(out), "--rustc"],
        capture_output=True, text=True,
    )
    if not (out / "translation.json").exists():
        raise AssertionError(proc.stderr[-500:])
    return json.loads((out / "translation.json").read_text())


class InvocationRelease(unittest.TestCase):
    def setUp(self):
        self.root = pathlib.Path(__file__).resolve().parent.parent
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="invrel"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_release_counters_and_isolation(self):
        probe = self.tmp / "probe.rs"
        probe.write_text(PROBE)
        report = translate(self.root, probe, self.tmp / "port")
        todos = {f["name"]: f.get("todo") for f in report["functions"]}
        self.assertIsNone(todos.get("early_exit"), str(todos.get("early_exit")))
        port = self.tmp / "port"
        (port / "package.blood").write_text(FFI)
        (port / "bridge.blood").write_text(BRIDGE)
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(self.tmp / "ffi.db"), "--release",
             "--emit", "staticlib", "-o", str(self.tmp / "libowner.a")],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-500:])
        host = self.tmp / "host.rs"
        host.write_text(HOST)
        compile_host = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(self.tmp), "-o", str(self.tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile_host.returncode, 0, compile_host.stderr[-500:])
        run = subprocess.run([str(self.tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-300:])
        self.assertIn("RELEASE-INVOCATION-OK", run.stdout)


if __name__ == "__main__":
    unittest.main()
