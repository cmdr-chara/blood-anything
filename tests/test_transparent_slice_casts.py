import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = r"""
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Pair(pub [u8; 2]);

pub fn shared(slice: &[u8]) -> Pair {
    unsafe { *(slice.as_ptr() as *const Pair) }
}
pub fn mutable_ptr(slice: &mut [u8]) -> Pair {
    unsafe { *(slice.as_mut_ptr() as *const Pair) }
}
pub fn mutable_dest(slice: &[u8]) -> Pair {
    unsafe { *(slice.as_ptr() as *mut Pair) }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TransparentSliceCasts(unittest.TestCase):
    def test_only_inherent_const_slice_pointer_is_copied(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "transparent.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["shared"])
            self.assertTrue(todos["mutable_ptr"])
            self.assertTrue(todos["mutable_dest"])
            text = (port / "port.blood").read_text()
            self.assertIn("Pair { field0: [baTransparent", text)
            (port / "transparent_test.blood").write_text('''
test "transparent shared slice cast copies array lanes" {
    let pair = baport.shared([7u8, 9u8])
    assert pair.field0 == [7u8, 9u8]
}
''')
            subprocess.run(
                ["blood", "test", "--engine", "native"],
                cwd=port,
                check=True,
                stdout=subprocess.DEVNULL,
            )
