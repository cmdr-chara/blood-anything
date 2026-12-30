import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_ceded_writer import CLI, ROOT, TOOLCHAIN, installed

MANIFEST = '[package]\nname = "apprules"\nversion = "0.1.0"\nedition = "2021"\n'
NUMBERS = [
    "", "+", "-", "0", "-0", "+7", "-1", "127", "128", "-128", "-129", "129x", "999x", "99999999999999999999",
    "-99999999999999999999", "99999999999999999999x", "255", "256", "9223372036854775807", "9223372036854775808",
    "-9223372036854775808", "-9223372036854775809", "18446744073709551615", "18446744073709551616", "x", "-x",
    "--1", " 1", "1 ", "\u00e9", "0x", "0x+", "0x-", "0x+1", "0x-\u00e9", "0xfF", "0xg", "-0x10", "-0x-1",
    "0x7fffffffffffffff", "0x8000000000000000", "4611686018427387904", "007",
]
TEXTS = ["", "a", "\u2502", "\u00e9\u00e8", "abcd", "abcdef", "abcdefghi", "abcdefghijk"]
KINDS = ["small", "byte", "long", "unsigned", "doubled", "raised"]
READS = [(size, step, fail, length) for size in (1, 16) for step in (1, 7, 9000)
         for fail in (0, 1, 3) for length in (0, 5, 16, 33)]
READS += [(9000, 5000, 0, 20000), (8192, 9000, 2, 20000), (100, 8192, 3, 20000)]

UNSAFE = """use std::io::Write;
pub struct Form<W: Write> { pub out: W, pub width: u64 }
impl<W: Write> Form<W> { pub fn width(&mut self, width: u64) -> &mut Self { self.width = width; self } }
pub fn chained<W: Write>(form: &mut Form<W>) -> u64 { form.width(3).width }
pub fn held<W: Write>(form: &mut Form<W>) { let same = form.width(3); same.width += 1; }
pub fn counted(n: i64) -> Result<i64, String> {
    let mut calls = 0;
    let mut step = |v: i64| { calls += 1; if v > 0 { Ok(v) } else { Err(String::new()) } };
    let a = step(n)?;
    let b = step(a)?;
    Ok(a + b + calls)
}
"""


def quoted(text):
    return json.dumps(text, ensure_ascii=False)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class AppRules(unittest.TestCase):
    def test_rules_found_by_real_apps_match_rust(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        crate = Path(tmp.name) / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(MANIFEST)
        shutil.copy(ROOT / "tests/fixtures/app_rules.rs", crate / "src/lib.rs")
        lines = [f'println!("{{}}", {kind}_text({quoted(n)}));' for kind in KINDS for n in NUMBERS]
        lines += [
            f"println!(\"{{}}\", match blocks(Steps {{ data: (0..{length}u32).map(|i| (i * 7) as u8).collect(), at: 0, "
            f"step: {step}, fail: {fail}, calls: 0 }}, {size}) {{ Ok(v) => v.to_string(), Err(_) => \"err\".into() }});"
            for size, step, fail, length in READS]
        lines += [f'{{ let mut v = Sink {{ bytes: Vec::new() }}; columns(&mut v, {quoted(t)}).unwrap(); println!("{{:?}}", v.bytes); }}' for t in TEXTS]
        (crate / "src/main.rs").write_text("use apprules::*;\nfn main() {\n" + "\n".join(lines) + "\n}\n")
        run = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                             cwd=crate, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        rows = iter(run.stdout.splitlines())

        output = Path(tmp.name) / "port"
        subprocess.run([*CLI, crate / "Cargo.toml", output], check=True, capture_output=True)
        report = json.loads((output / "translation.json").read_text())
        self.assertEqual({item["name"]: item["todo"] for item in report["functions"] if item["todo"]}, {})
        bodies = [f"assert {kind}_text({quoted(n)}) == {quoted(next(rows))}" for kind in KINDS for n in NUMBERS]
        for size, step, fail, length in READS:
            want = next(rows)
            arm = ".Ok(_) => { assert false }, .Err(_) => ()" if want == "err" else f".Ok(v) => {{ assert v == {want}u64 }}, .Err(_) => {{ assert false }}"
            bodies.append(
                f"let data: Vec<u8> = []\n    for i in 0u64..{length} {{ data.push(((i * 7) % 256).to_u8()) }}\n"
                f"    let steps = Steps {{ data: move data, at: 0, step: {step}, fail: {fail}, calls: 0 }}\n"
                f"    match (try blocks(move steps, {size})) {{ {arm} }}")
        for text in TEXTS:
            bodies.append(f"let sink = Sink {{ bytes: [] }}\n    match (try columns(mut sink, {quoted(text)})) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}\n"
                          f"    let want: Vec<u8> = {next(rows)}\n    assert sink.bytes == want")
        bodies.append("let form: Form<Sink> = Form<Sink> { out: Sink { bytes: [] }, width: 1, loud: true }\n"
                      "    assert set_width(mut form, 9) == 10\n    assert form.width == 9")
        tests = [f'test "case {i}" {{\n    {body}\n}}' for i, body in enumerate(bodies)]
        (output / "port_tests.blood").write_text("namespace baport\n\n" + "\n".join(tests) + "\n")
        result = subprocess.run(["blood", "test", "--engine", "native"], cwd=output, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, (result.stdout + result.stderr)[-6000:])
        self.assertIn(f"passed={len(bodies)} failed=0", result.stdout + result.stderr)

    def test_uses_without_a_proof_stay_blocked(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        crate = Path(tmp.name) / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(MANIFEST)
        (crate / "src/lib.rs").write_text(UNSAFE)
        output = Path(tmp.name) / "port"
        subprocess.run([*CLI, crate / "Cargo.toml", output], check=True, capture_output=True)
        report = json.loads((output / "translation.json").read_text())
        self.assertEqual({item["name"] for item in report["functions"] if item["todo"]}, {"chained", "held", "counted"})


if __name__ == "__main__":
    unittest.main()
