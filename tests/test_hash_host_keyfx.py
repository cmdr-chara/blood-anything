"""Key-effects in get lookup: the key expression evaluates exactly once per
lookup even though the protocol pairs map_has with map_value_for — verified
bit-exact against the Rust oracle with a counting key. Mixed direct+forward
parameters are conservatively disqualified."""
import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

PROBE = 'use std::collections::HashMap;\n\npub fn key_effects(map: &HashMap<u64, u64>) -> u64 {\n    let mut calls = 0u64;\n    let mut total = 0u64;\n    for key in map.keys() {\n        total += key;\n    }\n    let hit = map.get(&{ calls += 1; 37u64 }).copied().unwrap_or(0u64);\n    let miss = map.get(&{ calls += 1; 999u64 }).copied().unwrap_or(0u64);\n    total + hit + miss + calls\n}\n'

HOST = '\nuse std::cell::RefCell;\nuse std::collections::HashMap;\n\nthread_local! {\n    static MAP: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_len(token: u64) -> u64 {\n    let _ = token;\n    MAP.with(|m| m.borrow().len() as u64)\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_key_at(token: u64, at: u64) -> u64 {\n    let _ = token;\n    MAP.with(|m| m.borrow().keys().copied().nth(at as usize).unwrap())\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_value_at(token: u64, at: u64) -> u64 {\n    let _ = token;\n    MAP.with(|m| m.borrow().values().copied().nth(at as usize).unwrap())\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_has(token: u64, key: u64) -> u64 {\n    let _ = token;\n    MAP.with(|m| if m.borrow().contains_key(&key) { 1 } else { 0 })\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_value_for(token: u64, key: u64) -> u64 {\n    let _ = token;\n    MAP.with(|m| m.borrow()[&key])\n}\n\n#[link(name = "owner", kind = "static")]\nunsafe extern "C" {\n    fn blood_thread_enter() -> i32;\n    fn blood_thread_leave();\n    fn key_fx_x(token: u64) -> u64;\n}\n\nfn key_effects_rust(map: &HashMap<u64, u64>) -> u64 {\n    let mut calls = 0u64;\n    let mut total = 0u64;\n    for key in map.keys() {\n        total += key;\n    }\n    let hit = map.get(&{ calls += 1; 37u64 }).copied().unwrap_or(0u64);\n    let miss = map.get(&{ calls += 1; 999u64 }).copied().unwrap_or(0u64);\n    total + hit + miss + calls\n}\n\nfn main() {\n    for k in [37u64, 5, 91, 12] {\n        MAP.with(|m| { m.borrow_mut().insert(k, k * 10); });\n    }\n    let oracle = MAP.with(|m| key_effects_rust(&m.borrow()));\n    unsafe {\n        assert_eq!(blood_thread_enter(), 0);\n        let blood = key_fx_x(1);\n        blood_thread_leave();\n        assert_eq!(blood, oracle, "blood={} rust={}", blood, oracle);\n        println!("key-effects blood={} rust={} (calls counted once each)", blood, oracle);\n    }\n    println!("KEY-FX-ABI-OK");\n}\n'

BRIDGE = """
namespace baport
@export("key_fx_x")
pub fn key_fx_x(token: u64) -> u64 needs { BaHashHost } {
    key_effects(token)
}
"""

FFI = 'Package {\n    name: "baport"\n    version: "0.1.0"\n    toolchain: "0.0.23"\n    ffi: Ffi { symbols: ["key_fx_x", "map_len", "map_key_at", "map_value_at", "map_has", "map_value_for", "map_new", "map_insert"] }\n}\n'


def translate(root, source, out):
    proc = subprocess.run(
        ["python3", str(root / "skills/blood-anything/scripts/ba.py"), "translate", str(source), str(out), "--rustc"],
        capture_output=True, text=True,
    )
    if not (out / "translation.json").exists():
        raise AssertionError(proc.stderr[-500:])
    return json.loads((out / "translation.json").read_text())


class HashHostKeyEffects(unittest.TestCase):
    def setUp(self):
        self.root = pathlib.Path(__file__).resolve().parent.parent
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="hhostfx"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_key_effects_bit_exact(self):
        probe = self.tmp / "probe.rs"
        probe.write_text(PROBE)
        report = translate(self.root, probe, self.tmp / "port")
        todos = {f["name"]: f.get("todo") for f in report["functions"]}
        self.assertIsNone(todos.get("key_effects"), str(todos.get("key_effects")))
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
        self.assertIn("KEY-FX-ABI-OK", run.stdout)


if __name__ == "__main__":
    unittest.main()
