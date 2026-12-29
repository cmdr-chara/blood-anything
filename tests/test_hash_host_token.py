"""Host-backed hash provider increment 1: a borrowed &HashMap<u64, u64>
parameter typed as a u64 token, keys() iteration scanning the real host
collection in exact owner-imposed order through the extern service. The
probe computes an order-dependent fingerprint (last key, count) — matching
outputs on two independent map instances prove genuine order reproduction,
not order-independence."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

HOST = '''
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static MAP: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
}

#[unsafe(no_mangle)]
extern "C" fn map_len(token: u64) -> u64 {
    let _ = token;
    MAP.with(|m| m.borrow().len() as u64)
}

#[unsafe(no_mangle)]
extern "C" fn map_key_at(token: u64, at: u64) -> u64 {
    let _ = token;
    MAP.with(|m| m.borrow().keys().copied().nth(at as usize).unwrap())
}

#[unsafe(no_mangle)]
extern "C" fn map_value_at(token: u64, at: u64) -> u64 {
    let _ = token;
    MAP.with(|m| m.borrow().values().copied().nth(at as usize).unwrap())
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn scan_keys_export(token: u64) -> u64;
    fn scan_values_x(token: u64) -> u64;
    fn scan_entries_x(token: u64) -> u64;
}

fn scan_values_rust(map: &HashMap<u64, u64>) -> u64 {
    let mut last = 0u64;
    for value in map.values() {
        last = *value;
    }
    last
}

fn scan_entries_rust(map: &HashMap<u64, u64>) -> u64 {
    let mut acc = 0u64;
    for (key, value) in map.iter() {
        acc = acc * 31 + key * 3 + value;
    }
    acc
}

fn scan_keys_rust(map: &HashMap<u64, u64>) -> u64 {
    let mut last = 0u64;
    let mut count = 0u64;
    for key in map.keys() {
        last = *key;
        count += 1;
    }
    last * 100 + count
}

fn main() {
    for k in [37u64, 5, 91, 12, 68, 23, 50, 84, 1, 77] {
        MAP.with(|m| { m.borrow_mut().insert(k, k * 10); });
    }
    let oracle = MAP.with(|m| scan_keys_rust(&m.borrow()));
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        let blood_result = scan_keys_export(1);
        blood_thread_leave();
        assert_eq!(blood_result, oracle);
    }
    let ov = MAP.with(|m| scan_values_rust(&m.borrow()));
    let oe = MAP.with(|m| scan_entries_rust(&m.borrow()));
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        assert_eq!(scan_values_x(1), ov, "values order exact");
        assert_eq!(scan_entries_x(1), oe, "entries rolling order exact");
        blood_thread_leave();
    }
    MAP.with(|m| {
        let mut fresh = HashMap::new();
        for k in [3u64, 17, 42] {
            fresh.insert(k, k);
        }
        *m.borrow_mut() = fresh;
    });
    let oracle2 = MAP.with(|m| scan_keys_rust(&m.borrow()));
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        let blood2 = scan_keys_export(1);
        blood_thread_leave();
        assert_eq!(blood2, oracle2);
    }
    println!("HOST-TOKEN-ABI-OK");
}
'''


@unittest.skipUnless(shutil.which("blood"), "blood required")
class HashHostToken(unittest.TestCase):
    def translate(self, tmp, source_text):
        probe = tmp / "probe.rs"
        probe.write_text(source_text)
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        env = dict(os.environ)
        env["PATH"] = "/tmp/blood-tools:" + env.get("PATH", "")
        result = subprocess.run(
            ["python3", "ba.py", "translate", str(probe), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, env=env,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        return out

    def test_borrowed_keys_iteration_exact_host_order(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        out = self.translate(tmp, """
use std::collections::HashMap;

pub fn scan_keys(map: &HashMap<u64, u64>) -> u64 {
    let mut last = 0u64;
    let mut count = 0u64;
    for key in map.keys() {
        last = *key;
        count += 1;
    }
    last * 100 + count
}

pub fn scan_values(map: &HashMap<u64, u64>) -> u64 {
    let mut last = 0u64;
    for value in map.values() {
        last = *value;
    }
    last
}

pub fn scan_entries(map: &HashMap<u64, u64>) -> u64 {
    let mut acc = 0u64;
    for (key, value) in map.iter() {
        acc = acc * 31 + key * 3 + value;
    }
    acc
}
""")
        rep = json.loads((out / "translation.json").read_text())
        self.assertIsNone(rep["functions"][0].get("todo"))
        port_text = (out / "port.blood").read_text()
        self.assertIn("pub fn scan_keys(map: u64) -> u64 needs { BaHashHost }", port_text)
        self.assertIn("extern service BaHashHost", port_text)
        port = tmp / "ffi"
        shutil.copytree(out, port, dirs_exist_ok=True)
        (port / "package.blood").write_text(
            'Package {\n    name: "baport"\n    version: "0.1.0"\n'
            '    toolchain: "0.0.23"\n'
            '    ffi: Ffi { symbols: ["scan_keys_export", "scan_values_x", "scan_entries_x", "map_len", "map_key_at", "map_value_at", "map_has", "map_value_for", "map_new", "map_insert"] }\n}\n'
        )
        (port / "bridge.blood").write_text('''
namespace baport
@export("scan_keys_export")
pub fn scan_keys_export(token: u64) -> u64 needs { BaHashHost } {
    scan_keys(token)
}
@export("scan_values_x")
pub fn scan_values_x(token: u64) -> u64 needs { BaHashHost } {
    scan_values(token)
}
@export("scan_entries_x")
pub fn scan_entries_x(token: u64) -> u64 needs { BaHashHost } {
    scan_entries(token)
}
''')
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(tmp / "ffi.db"), "--release",
             "--emit", "staticlib", "-o", str(tmp / "libowner.a")],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, (build.stderr or build.stdout)[-400:])
        host = tmp / "host.rs"
        host.write_text(HOST)
        compile = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(tmp), "-o", str(tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile.returncode, 0, compile.stderr[-300:])
        run = subprocess.run([str(tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-300:] + run.stdout[-200:])
        self.assertIn("HOST-TOKEN-ABI-OK", run.stdout)

    def test_disqualified_uses_keep_native_path(self):
        # mutation through the borrowed map disqualifies host backing: the
        # insert use is outside the approved receiver shapes, so the body
        # must not token-type the parameter
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        out = self.translate(tmp, """
use std::collections::HashMap;

pub fn mutate(map: &mut HashMap<u64, u64>) {
    map.insert(1, 2);
}
""")
        rep = json.loads((out / "translation.json").read_text())
        port_text = (out / "port.blood").read_text()
        self.assertNotIn("scan_keys(map: u64)", port_text)
        self.assertNotIn("BaHashHost", port_text)


if __name__ == "__main__":
    unittest.main()
