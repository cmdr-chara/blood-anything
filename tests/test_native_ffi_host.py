"""One real cross-platform callback round-trip for the native witness linker."""
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

from native_ffi_host import run_host


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustc"),
                     "requires native Blood and Rust")
class NativeHostTests(unittest.TestCase):
    def test_callback_roundtrip(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            port = root / "port"
            port.mkdir()
            (port / "package.blood").write_text(
                'Package { name: "baport", version: "0.1.0", toolchain: "0.0.30", '
                'ffi: Ffi { symbols: ["host_twice", "roundtrip"] } }\n'
            )
            (port / "port.blood").write_text("""
namespace baport
extern service Host {
    fn twice(x: i32) -> i32 = "host_twice"
}
@export("roundtrip")
pub fn roundtrip(x: i32) -> i32 {
    provide { Host } { Host.twice(x) + 1 }
}
""")
            host = root / "host.rs"
            host.write_text("""
#[link(name = "probe", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn roundtrip(x: i32) -> i32;
}
#[unsafe(no_mangle)]
extern "C" fn host_twice(x: i32) -> i32 { x * 2 }
fn main() {
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        assert_eq!(roundtrip(20), 41);
        assert_eq!(blood_last_trap_code(), 0);
        blood_thread_leave();
    }
}
""")
            exe = root / ("host.exe" if sys.platform == "win32" else "host")
            run_host(port, root, "probe", host,
                     ["rustc", "--edition=2024", host, "-L", root, "-o", exe],
                     exe, root / "ffi.db")

    def test_direct_export(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            port = root / "port"
            port.mkdir()
            (port / "package.blood").write_text(
                'Package { name: "baport", version: "0.1.0", toolchain: "0.0.30", '
                'ffi: Ffi { symbols: ["roundtrip"] } }\n'
            )
            (port / "port.blood").write_text("""
namespace baport
@export("roundtrip")
pub fn roundtrip(x: i32) -> i32 { x + 1 }
""")
            host = root / "host.rs"
            host.write_text("""
#[link(name = "probe", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn roundtrip(x: i32) -> i32;
}
fn main() {
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        assert_eq!(roundtrip(41), 42);
        assert_eq!(blood_last_trap_code(), 0);
        blood_thread_leave();
    }
}
""")
            exe = root / ("host.exe" if sys.platform == "win32" else "host")
            run_host(port, root, "probe", host,
                     ["rustc", "--edition=2024", host, "-L", root, "-o", exe],
                     exe, root / "ffi.db")
