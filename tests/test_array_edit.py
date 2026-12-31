"""Write through generic array fields without returning a mutable Blood slice."""

from pathlib import Path
import tempfile
import unittest

from test_key_table import native, translate
from test_typed import installed


@unittest.skipUnless(installed(), "requires Blood and rustc")
class ArrayEdit(unittest.TestCase):
    def test_scoped_updates_require_a_mutable_array_projection(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text("""
pub struct Row<T>(pub [T; 3]);
impl<T: Copy> Row<T> {
    pub fn all(&mut self) -> &mut [T] { &mut self.0 }
    pub fn at(&mut self, n: usize) -> &mut T { &mut self.0[n] }
    pub fn read(&mut self) -> &[T] { &self.0 }
    pub fn reversed(&mut self, n: usize) -> &mut T { &mut self.0[2 - n] }
}
""")
            out = root / "port"
            report = translate(source, out)
            methods = {f["rust"].split("::")[-1]: f["name"] for f in report["functions"]}
            text = (out / "port.blood").read_text()
            for name in ("all", "at"):
                self.assertIn("pub fn baWithMut_" + methods[name] + "<", text)
            for name in ("read", "reversed"):
                self.assertNotIn("baWithMut_" + methods[name], text)
            native(self, out, f"""
test "scoped field writes preserve neighbors and return the callback result" {{
    let row = Row<u32> {{ field0: [3, 5, 7] }}
    let total = baWithMut_{methods['all']}<u32, u32>(mut row, {{ (mut xs: [u32]) -> u32 => {{
        assert xs.len() == 3
        xs[0] += 10
        xs[2] += 20
        xs[0] + xs[2]
    }} }})
    let old = baWithMut_{methods['at']}<u32, u32>(mut row, 1, {{ (mut xs: [u32]) -> u32 => {{
        assert xs.len() == 1
        let saved = xs[0]
        xs[0] = 91
        saved
    }} }})
    assert total == 40 && old == 5
    assert row.field0[0] == 13 && row.field0[1] == 91 && row.field0[2] == 27
}}
""", 1)
