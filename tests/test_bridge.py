import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
BA = ROOT / "skills/blood-anything/scripts/ba.py"
MATH = ROOT / "examples/bridge"
SPEC = importlib.util.spec_from_file_location("bridge", BA.with_name("bridge.py"))
bridge = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(bridge)


class Bridges(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.dest = self.root / "generated"

    def test_scaffold(self):
        result = bridge.generate(MATH / "math.rs", self.dest)
        self.assertTrue(result["needs_port"])
        self.assertIn("mut dst: [u8]", (self.dest / "port.blood").read_text())
        self.assertIn("mut x1", (self.dest / "exports.blood").read_text())
        with self.assertRaisesRegex(ValueError, "implement"):
            bridge.build(self.dest)

    def test_no_overwrite(self):
        bridge.generate(MATH / "math.blood", self.dest)
        with self.assertRaises(FileExistsError):
            bridge.generate(MATH / "math.rs", self.dest)

    def test_reject_unsupported(self):
        for text in ["pub fn f(x: String) -> i32 {", "pub fn f() -> Vec<u8> {",
                     "pub fn f(x: i32, x: i32) -> i32 {", "pub fn f() -> bool {",
                     "pub fn f<T>(x: T) -> u64 {", "pub fn f(a: &str) -> i32 {"]:
            with self.subTest(text=text), self.assertRaises(ValueError):
                bridge.signatures(text, True)

    def test_signature_drift(self):
        bridge.generate(MATH / "math.blood", self.dest)
        src = self.dest / "port.blood"
        src.write_text(src.read_text().replace("i32", "i64"))
        with self.assertRaisesRegex(ValueError, "drift"):
            bridge.build(self.dest)

    def test_matching_shapes(self):
        for suffix in ["rs", "blood"]:
            bridge.generate(MATH / ("math." + suffix), self.root / suffix)
        for file in ("bindings.rs", "bindings.py"):
            self.assertEqual((self.root / "rs" / file).read_bytes(),
                             (self.root / "blood" / file).read_bytes())

    def test_all_numeric_types(self):
        for name in bridge.NUM:
            fn = bridge.signatures(f"pub fn echo(x: {name}) -> {name} {{", False)
            rust, python = bridge.bindings(fn)
            compile(python, "bindings.py", "exec")
            self.assertIn("Result<"+name+", i32>", rust)

    @unittest.skipUnless(all(shutil.which(x) for x in ["blood", "rustc", "cc"])
                         and sys.platform == "linux", "requires native Linux tools")
    def test_compiled_hosts(self):
        subprocess.run([sys.executable, BA, "bridge", MATH / "math.rs", self.dest], check=True)
        port = (MATH / "math.blood").read_text().replace("namespace mathport", "namespace baport")
        (self.dest / "port.blood").write_text(port)
        subprocess.run([sys.executable, BA, "bridge", self.dest, "--build"], check=True)
        for host in ["host.py", "host.rs", "host.c"]:
            shutil.copy(MATH / host, self.root)
        for cmd in [[sys.executable, "host.py"],
                    ["rustc", "--edition", "2024", "host.rs", "-L", "generated", "-o", "rs"], ["./rs"],
                    ["cc", "host.c", "generated/libba_bridge.a", "-lm", "-o", "c"], ["./c"]]:
            subprocess.run(cmd, check=True, cwd=self.root)

    def test_wrong_abi(self):
        header = """extern int32_t blood_thread_enter(void);
extern void blood_thread_leave(void);
extern int32_t blood_last_trap_code(void);
extern uint32_t ba_value(int32_t x0);"""
        fn = bridge.signatures("pub fn value(x: i32) -> u64 {", False)
        with self.assertRaisesRegex(ValueError, "ABI mismatch"):
            bridge.check_header(header, fn)

    def test_changed_bindings(self):
        bridge.generate(MATH / "math.blood", self.dest)
        (self.dest / "bindings.rs").write_text("// replaced")
        with self.assertRaisesRegex(ValueError, "changed"):
            bridge.build(self.dest)
