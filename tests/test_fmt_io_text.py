import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
use std::{borrow::Cow, io};
pub fn show<T>(e: &io::Error, s: &Cow<'_, str>, _: T) -> String { format!("{} / {e} / {0}", s) }
pub fn wrapper(e: &io::Error, s: &Cow<'_, str>) -> String { show(e, s, 0u8) }
pub fn sequence(e: &io::Error, s: &Cow<'_, str>, n: &mut u32) -> String {
    format!("{1} | {0} | {1}", { *n += 1; e }, { *n *= 2; s })
}
pub fn debug(e: &io::Error) -> String { format!("{e:?}") }
pub fn pad(e: &io::Error) -> String { format!("{e:>8}") }
pub fn owned(e: io::Error) -> String { format!("{e}") }
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    for (index, text) in ["", "a\0b", "café λ", "🦊\n\""].into_iter().enumerate() {
        for borrowed in [true, false] {
            let s = if borrowed { Cow::Borrowed(text) } else { Cow::Owned(text.to_owned()) };
            let variant = if borrowed { "Borrowed" } else { "Owned" };
            let e = io::Error::new(io::ErrorKind::Other, format!("I/O {text}"));
            let mut n = 2;
            let expected = sequence(&e, &s, &mut n);
            println!("test \"format {index} {variant}\" {{");
            println!("    let s = BaCowStr.{variant} {{ field0: {text:?} }}");
            println!("    let e = BaIoError {{ kind: .Other, message: {:?} }}", e.to_string());
            println!("    let n = 2u32");
            println!("    assert sequence(e, s, mut n) == {expected:?}");
            println!("    assert n == {n}");
            println!("    assert show<u8>(e, {text:?}, 0u8) == {:?}", show(&e, &s, 0u8));
            println!("    assert show__u8(e, s, 0u8) == {:?}", show(&e, &s, 0u8));
            println!("    assert wrapper(e, s) == {:?}", wrapper(&e, &s));
            println!("    assert owned(move e) == {:?}", owned(e));
            println!("}}");
        }
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FormatIoText(unittest.TestCase):
    def test_display_io_error_and_cow(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "display.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"] + report["instances"]}
            for name in ("show", "show__u8", "wrapper", "sequence", "owned"):
                self.assertIsNone(items[name]["todo"], name)
            for name in ("debug", "pad"):
                self.assertTrue(items[name]["todo"])
            source.write_text(SOURCE + ORACLE)
            exe = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                            source, "-o", exe], check=True)
            (port / "display_test.blood").write_bytes(subprocess.check_output([exe]))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, env=env, check=True)
            out = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                           root / "test"], cwd=port, env=env, text=True)
            self.assertIn("executed=8 passed=8 failed=0 skipped=0 refused=0", out)
