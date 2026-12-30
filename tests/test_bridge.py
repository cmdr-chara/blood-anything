import importlib.util
import os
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

    def test_native_library_names(self):
        self.assertEqual(bridge.native_library_names("linux"), ("libba_bridge.a", "libba_bridge.so"))
        self.assertEqual(bridge.native_library_names("darwin"), ("libba_bridge.a", "libba_bridge_shared.dylib"))
        self.assertEqual(bridge.native_library_names("win32"), ("ba_bridge.lib", "ba_bridge_shared.dll"))
        with self.assertRaises(ValueError):
            bridge.native_library_names("unknown")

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

    @unittest.skipUnless(sys.platform == "win32" and shutil.which("blood")
                         and shutil.which("rustc"), "requires native Windows tools")
    def test_windows_dynamic_rust_host(self):
        bridge.generate(MATH / "math.blood", self.dest)
        built = bridge.build(self.dest)
        self.assertEqual(built["libraries"], ["ba_bridge.lib", "ba_bridge_shared.dll"])
        host = self.dest / "host.rs"
        host.write_text('mod bindings; fn main() { assert_eq!(bindings::add(19,23), Ok(42)); }')
        binary = self.root / "host.exe"
        subprocess.run(["rustc", "--edition=2024", host, "-L", self.dest, "-o", binary],
                       check=True)
        subprocess.run([binary], check=True, env=bridge.native_host_env(self.dest))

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

    def test_restore_bindings(self):
        bridge.generate(MATH / "math.blood", self.dest)
        original = (self.dest / "port.blood").read_bytes()
        output = self.dest / "jvm/BloodBridge.java"
        expected = output.read_bytes()
        output.write_text("edited")
        with self.assertRaisesRegex(ValueError, "changed"):
            bridge.build(self.dest)
        (self.dest / "bindings.go").unlink()
        subprocess.run([sys.executable, BA, "bridge", self.dest, "--regenerate"], check=True)
        self.assertEqual(output.read_bytes(), expected)
        self.assertTrue((self.dest / "bindings.go").is_file())
        self.assertEqual((self.dest / "port.blood").read_bytes(), original)
        (self.dest / "port.blood").write_bytes(
            original.replace(b"left: i32, right: i32", b"right: i32, left: i32")
        )
        with self.assertRaisesRegex(ValueError, "drift"):
            bridge.regenerate(self.dest)

    @unittest.skipUnless(shutil.which("blood") and sys.platform in ("linux", "darwin", "win32"),
                         "requires a native linker and Blood")
    def test_changed_signature_rebuilds_callers(self):
        bridge.generate(MATH / "math.blood", self.dest)
        bridge.build(self.dest)
        source = self.dest / "port.blood"
        updated = source.read_text().replace("left: i32, right: i32", "left: i32, right: i32, extra: i32")
        updated = updated.replace("left + right", "left + right + extra")
        source.write_text(updated)
        subprocess.run([sys.executable, BA, "bridge", self.dest, "--regenerate",
                        "--update-signatures"], check=True)
        self.assertFalse((self.dest / "bridge.h").exists())
        self.assertFalse((self.dest / bridge.native_library_names(sys.platform)[0]).exists())
        self.assertEqual(source.read_text(), updated)
        library = bridge.build(self.dest)["libraries"][1]
        subprocess.run([sys.executable, "-c",
                        f"from bindings import Bridge; assert Bridge({library!r}).add(1, 2, 4) == 7"],
                       cwd=self.dest, check=True)

    @unittest.skipUnless(sys.platform == "linux" and all(
        shutil.which(tool) for tool in ("blood", "cc", "javac", "java", "kotlinc", "mcs", "mono")
    ), "requires Linux with JDK, Kotlin, Mono and Blood")
    def test_managed_callers(self):
        def run(*argv):
            subprocess.run(argv, cwd=self.dest, check=True, timeout=90,
                           env={**os.environ, "LD_LIBRARY_PATH": str(self.dest)})

        bridge.generate(MATH / "math.blood", self.dest)
        bridge.build(self.dest)
        include = Path(shutil.which("javac")).resolve().parents[1] / "include"
        run("cc", "-std=c11", "-O2", "-Wall", "-Werror", "-fPIC", "-shared", "-I", include,
            "-I", include / "linux", "jvm/bridge.c", "-L.", "-lba_bridge", "-o", "libba_jni.so")
        (self.dest / "Probe.java").write_text("""
public class Probe {
    public static void main(String[] args) {
        System.loadLibrary("ba_jni");
        if (BloodBridge.ba_add(3, -5) != -2) throw new AssertionError();
        byte[] dst = new byte[2];
        if (BloodBridge.ba_copy_bytes(new byte[]{-1,2,3}, dst) != 2 || dst[0] != -1)
            throw new AssertionError();
        if (BloodBridge.ba_copy_bytes(new byte[0], dst) != 0) throw new AssertionError();
        try { BloodBridge.ba_copy_bytes(dst, dst); throw new AssertionError(); }
        catch (IllegalArgumentException expected) {}
    }
}
""")
        run("javac", "-d", ".", "jvm/BloodBridge.java", "Probe.java")
        run("java", "-Xcheck:jni", "Probe")
        (self.dest / "Check.kt").write_text("""
fun main() {
    System.loadLibrary("ba_jni")
    check(BloodBindings.ba_add(-2, 3) == 1)
    val dst = ByteArray(2)
    check(BloodBindings.ba_copy_bytes(byteArrayOf(1,2,3), dst) == 2L)
    check(dst.contentEquals(byteArrayOf(1,2)))
}
""")
        run("kotlinc", "-classpath", ".", "jvm/BloodBindings.kt", "Check.kt",
            "-include-runtime", "-d", "check.jar")
        run("java", "-cp", ".:check.jar", "CheckKt")
        (self.dest / "Test.cs").write_text("""
using System;
class Test {
    static void Main() {
        if (BloodBridge.ba_add(6, -8) != -2) throw new Exception();
        byte[] dst = new byte[2];
        if (BloodBridge.ba_copy_bytes(new byte[]{255,2,3}, dst) != 2 || dst[0] != 255)
            throw new Exception();
        if (BloodBridge.ba_copy_bytes(new byte[0], dst) != 0) throw new Exception();
        try { BloodBridge.ba_copy_bytes(dst, dst); throw new Exception(); }
        catch (ArgumentException) {}
    }
}
""")
        run("mcs", "-out:Test.exe", "BloodBridge.cs", "Test.cs")
        run("mono", "Test.exe")
