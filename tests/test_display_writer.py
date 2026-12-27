import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_itoa_buffer import native, translate
from test_json_compound import BLOOD_SINK, JSON_ROOT, ROOT, RUST_SINK


ORACLE = RUST_SINK + r"""
use serde::ser::SerializeMap;
use std::fmt;

struct Pieces;
impl fmt::Display for Pieces {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ab\n")?;
        f.write_str("")?;
        f.write_str("c\"dé")?;
        f.write_str("xyz")
    }
}

impl serde::Serialize for Pieces {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

fn main() {
    for key in [false, true] {
        for fail_at in 0..=12 {
            let mut w = Sink::default();
            // The public map constructor also writes an opening brace.
            let offset = usize::from(key);
            if fail_at != 0 { w.fail_at = fail_at + offset; }
            let mut s = serde_json::Serializer::new(&mut w);
            let result = if key {
                s.serialize_map(None).unwrap().serialize_key(&Pieces)
            } else {
                s.collect_str(&Pieces)
            };
            if let Err(e) = &result {
                assert_eq!(e.io_error_kind(), Some(io::ErrorKind::BrokenPipe));
            } else if fail_at != 0 {
                break;
            }
            s.serialize_bool(true).unwrap();
            println!("{} {} {} {:?}", key, fail_at, w.calls - offset, &w.bytes[offset..]);
        }
    }
}
"""

ADAPTER = "___a_mut_ser__Serializer_W__F__as_serde__Serializer___collect_str__Adapter__ser__W__F__write_str"
BLOOD = BLOOD_SINK + r"""
struct Pieces {}
struct Render {}

impl BaDisplayTo<Pieces, Sink, CompactFormatter> for Render {
    fn run(value: Pieces, mut w: Sink, mut f: CompactFormatter, mut status: Option<BaIoError>,
           write: fn(mut Sink, str, mut CompactFormatter, mut Option<BaIoError>) -> std.Result<(), Ext_core__fmt__Error>) -> std.Result<(), Ext_core__fmt__Error> {
        match write(mut w, "ab\n", mut f, mut status) { .Err(e) => return .Err(e), _ => () }
        match write(mut w, "", mut f, mut status) { .Err(e) => return .Err(e), _ => () }
        match write(mut w, "c\"dé", mut f, mut status) { .Err(e) => return .Err(e), _ => () }
        write(mut w, "xyz", mut f, mut status)
    }
}

test "write_str saves the original error and returns fmt Error" {
    let w = Sink { bytes: [], calls: 0, fail_at: 2 }
    let f = CompactFormatter {}
    let status: Option<BaIoError> = .None
    assert ADAPTER<Sink, CompactFormatter>(mut w, "a", mut f, mut status).ok().is_some()
    assert status.is_none()
    assert ADAPTER<Sink, CompactFormatter>(mut w, "bc", mut f, mut status).ok().is_none()
    assert match status {
        .Some(e) => e.message == "stop" && match e.kind { .BrokenPipe => true, _ => false },
        .None => false
    }
    assert w.calls == 2
    let expected: Vec<u8> = [97u8,98u8]
    assert w.bytes == expected
}
""".replace("ADAPTER", ADAPTER)


def generate(rows):
    yield BLOOD
    for row in rows.splitlines():
        key, fail, calls, data = row.split(" ", 3)
        method = "ser__MapKeySerializer__a__W__F__" if key == "true" else "__a_mut_ser__Serializer_W__F__"
        expected = ", ".join(f"{b}u8" for b in json.loads(data))
        yield f"""
test "collect_str key {key} fail {fail}" {{
    let sink = Sink {{ bytes: [], calls: 0, fail_at: {fail} }}
    let s = Serializer {{ writer: sink, formatter: CompactFormatter {{}} }}
    let result = try {method}collect_str<Sink, CompactFormatter, Pieces, Render>(mut s, Pieces {{}})
    assert match result {{ .Ok(_) => {fail}u64 == 0, .Err(e) => {fail}u64 != 0 && checkError(e.value) }}
    assert (try __a_mut_ser__Serializer_W__F__serialize_bool<Sink, CompactFormatter>(mut s, true)).ok().is_some()
    assert s.writer.calls == {calls}
    let expected: Vec<u8> = [{expected}]
    assert s.writer.bytes == expected
}}
"""


@unittest.skipUnless((JSON_ROOT / "Cargo.toml").exists() and shutil.which("blood"), "requires serde_json and Blood")
class DisplayWriter(unittest.TestCase):
    def test_unsupported_writers(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="control"\nversion="0.1.0"\nedition="2021"\n'
            )
            (root / "src/lib.rs").write_text(r"""
#![allow(dead_code)]
use std::fmt::{self, Write};
use std::io;
pub struct Dest<W,F> { pub sink: W, pub format: F }

pub struct Override<'a,W,F> { a: &'a mut W, b: &'a mut F, status: Option<io::Error> }
impl<W,F> Write for Override<'_,W,F> {
    fn write_str(&mut self, _: &str) -> fmt::Result { Ok(()) }
    fn write_fmt(&mut self, _: fmt::Arguments<'_>) -> fmt::Result { Err(fmt::Error) }
}
pub fn overridden<W,F,T: fmt::Display>(d: &mut Dest<W,F>, v: &T) -> fmt::Result {
    let mut adapter = Override { a: &mut d.sink, b: &mut d.format, status: None };
    write!(adapter, "{}", v)
}

pub struct Rebind<'a,W> { a: &'a mut W, b: &'a mut W, status: Option<io::Error> }
impl<W> Write for Rebind<'_,W> {
    fn write_str(&mut self, _: &str) -> fmt::Result {
        std::mem::swap(&mut self.a, &mut self.b);
        Ok(())
    }
}

pub struct Guard<'a,W,F> { a: &'a mut W, b: &'a mut F, status: Option<io::Error> }
impl<W,F> Drop for Guard<'_,W,F> {
    fn drop(&mut self) { eprintln!("drop"); }
}
impl<W,F> Write for Guard<'_,W,F> {
    fn write_str(&mut self, _: &str) -> fmt::Result { self.status = None; Ok(()) }
}
pub fn guarded<W,F,T: fmt::Display>(d: &mut Dest<W,F>, v: &T) -> fmt::Result {
    let mut adapter = Guard { a: &mut d.sink, b: &mut d.format, status: None };
    write!(adapter, "{}", v)
}

pub struct Plain<'a,W,F> { a: &'a mut W, b: &'a mut F, status: Option<io::Error> }
impl<W,F> Write for Plain<'_,W,F> {
    fn write_str(&mut self, _: &str) -> fmt::Result { Ok(()) }
}
pub fn computed<W,F,T: fmt::Display>(d: &mut Dest<W,F>, v: &T) -> fmt::Result {
    let mut adapter = Plain { a: &mut d.sink, b: &mut d.format, status: None };
    write!(adapter, "{}", { eprintln!("effect"); v })
}
pub fn padding<W,F,T: fmt::Display>(d: &mut Dest<W,F>, v: &T) -> fmt::Result {
    let mut adapter = Plain { a: &mut d.sink, b: &mut d.format, status: None };
    write!(adapter, "{:>10}", v)
}
""")
            text = (translate(root) / "port.blood").read_text()
            for name in ("overridden", "guarded", "computed", "padding"):
                self.assertIn(f"// TODO {name} at", text)
            self.assertRegex(text, r"// TODO .*Rebind.*::write_str .*unproven writer field loan")
            self.assertRegex(text, r"// TODO .*Guard.*::write_str ")

    def test_streaming(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            port = root / "port"
            subprocess.run([sys.executable, ROOT / "skills/blood-anything/scripts/ba.py",
                            "translate", "--rustc", JSON_ROOT / "Cargo.toml", port],
                           check=True, stdout=subprocess.DEVNULL)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="streaming"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nserde="1"\nserde_json={path="' + str(JSON_ROOT) + '"}\n'
            )
            (root / "src/main.rs").write_text(ORACLE)
            rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, text=True)
            native(self, root, port, "".join(generate(rows)))


if __name__ == "__main__":
    unittest.main()
