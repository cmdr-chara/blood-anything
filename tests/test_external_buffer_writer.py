import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

DEP = r"""
pub struct Writer { pub tag: u8 }

pub struct Writer_extra { pub tag: u8 }
impl Writer_extra {
    pub fn part(&self, a: &str, b: &str, out: &mut String) {
        use std::fmt::Write;
        write!(out, "{a}{}{b}", self.tag).unwrap();
    }
}

impl Writer {
    pub fn extra_part(&self, a: &str, b: &str, out: &mut String) {
        use std::fmt::Write;
        write!(out, "{b}{}{a}", self.tag).unwrap();
    }
    pub fn bytes(&self, a: &[u8], b: &[u8], out: &mut Vec<u8>) {
        out.extend_from_slice(b);
        out.push(self.tag);
        out.extend_from_slice(a);
    }
    pub fn text(&self, a: &str, b: &str, out: &mut String) {
        use std::fmt::Write;
        write!(out, "{b}{}{a}", char::from(self.tag)).unwrap();
    }
    #[track_caller]
    pub fn location(&self, _: &str, _: &str, out: &mut String) {
        out.push_str(std::panic::Location::caller().file());
    }
    pub fn consume(self, a: &str, b: &str, out: &mut String) {
        self.text(a, b, out)
    }
}
"""

APP = r"""
pub struct Context<'a> {
    pub writer: dep::Writer,
    pub data: &'a [u8],
    pub label: &'a str,
}
pub fn binary(ctx: &Context<'_>, part: &[u8], out: &mut Vec<u8>) {
    ctx.writer.bytes(ctx.data, part, out);
}
pub fn text(ctx: &Context<'_>, part: &str, out: &mut String) {
    ctx.writer.text(ctx.label, part, out);
}
pub fn twice(ctx: &Context<'_>, part: &str, out: &mut String) {
    text(ctx, part, out);
    text(ctx, "", out);
}
pub fn location(ctx: &Context<'_>, part: &str, out: &mut String) {
    ctx.writer.location(ctx.label, part, out);
}
pub fn consume(ctx: Context<'_>, part: &str, out: &mut String) {
    ctx.writer.consume(ctx.label, part, out);
}
pub fn a_name(ctx: &Context<'_>, part: &str, out: &mut String) {
    ctx.writer.extra_part(ctx.label, part, out);
}
pub struct Other<'a> { pub writer: dep::Writer_extra, pub label: &'a str }
pub fn b_name(ctx: &Other<'_>, part: &str, out: &mut String) {
    ctx.writer.part(ctx.label, part, out);
}
"""

ORACLE = r"""
fn main() {
    let ctx = app::Context { writer: dep::Writer { tag: 33 }, data: &[255, 0], label: "ø" };
    let mut bytes = vec![1u8];
    app::binary(&ctx, &[128, 2], &mut bytes);
    let mut text = String::from("pre");
    app::twice(&ctx, "β", &mut text);
    println!("{bytes:?}");
    println!("{text}");
}
"""

PROBE = """
namespace baport

priv layer Bytes: BaWrite_Ext_dep__Writer_bytes {
    fn write(receiver: Ext_dep__Writer, first: [u8], second: [u8], mut dst: Vec<u8>) {
        for byte in second { dst.push(byte) }
        dst.push(receiver.tag)
        for byte in first { dst.push(byte) }
    }
}
priv layer Text: BaWrite_Ext_dep__Writer_text {
    fn write(receiver: Ext_dep__Writer, first: str, second: str, mut dst: str) {
        assert receiver.tag == 33u8
        std.text.push(mut dst, second)
        std.text.push(mut dst, "!")
        std.text.push(mut dst, first)
    }
}
test "external buffer writer" {
    let ctx = Context { writer: Ext_dep__Writer { tag: 33u8 }, data: [255u8, 0u8], label: "ø" }
    let bytes: Vec<u8> = [1u8]
    let output: str = "pre"
    provide { Bytes, Text } {
        binary(ctx, [128u8, 2u8], mut bytes)
        twice(ctx, "β", mut output)
    }
    assert bytes == BYTE_RESULT
    assert output == TEXT_RESULT
}
"""


@unittest.skipUnless(shutil.which("blood"), "requires Blood")
class ExternalBufferWriter(unittest.TestCase):
    def test_forward_borrowed_inputs_and_mutate_original_buffer(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name, source in [("dep", DEP), ("app", APP)]:
                crate = root / name
                (crate / "src").mkdir(parents=True)
                manifest = f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
                if name == "app":
                    manifest += '[dependencies]\ndep={path="../dep"}\n'
                (crate / "Cargo.toml").write_text(manifest)
                (crate / "src/lib.rs").write_text(source)
            app = root / "app"
            (app / "src/main.rs").write_text(ORACLE)
            data, text = subprocess.check_output(
                ["cargo", "run", "--quiet"], cwd=app, text=True
            ).splitlines()
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            for name, writer in [("binary", "bytes"), ("text", "text"), ("twice", "text")]:
                self.assertIsNone(items[name]["todo"], items[name])
                self.assertEqual(items[name]["needs"], [f"BaWrite_Ext_dep__Writer_{writer}"])
            for name in ("location", "consume"):
                self.assertIsNotNone(items[name]["todo"], items[name])
            collisions = [items[name]["todo"] for name in ("a_name", "b_name")]
            self.assertCountEqual(collisions, [None, "format service name collision"])

            expected = "[" + ", ".join(f"{n}u8" for n in json.loads(data)) + "]"
            probe = PROBE.replace("BYTE_RESULT", expected).replace("TEXT_RESULT", json.dumps(text, ensure_ascii=False))
            (port / "writer_test.blood").write_text(probe)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, env=env, check=True)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)
