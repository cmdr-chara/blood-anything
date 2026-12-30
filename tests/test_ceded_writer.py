import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
MANIFEST = '[package]\nname = "cededprobe"\nversion = "0.1.0"\nedition = "2021"\n'
BLOCKED = {
    "read_back", "literal_read_back", "callers_writer", "literal_callers", "in_loop",
    "take_back", "swap_out", "exchange", "replaced", "maybe", "peek", "prelude", "noisy",
}
ROOMS = [0, 1, 2, 5, 8, 9, 10, 12, 17, 18, 40]
# Runs one chain and prints its results, then what the lent writer received.
DRIVER = """use cededprobe::*;
fn main() {
    for room in [%s] { for wide in [false, true] { for direct in [false, true] {
        let mut sink = Sink { bytes: Vec::new(), room, flushes: 0 };
        let mut n = Vec::new();
        {
            let mut pen = if direct { Pen::new(&mut sink, wide) } else { PenBuilder::new(&mut sink).wide(wide).build() };
            for text in ["alpha", "", "be"] { n.push(pen.put(text.as_bytes()).map_or(0, |v| v)); }
            pen.done().unwrap();
        }
        println!("{room} {wide} {direct} {} {n:?} {:?} {}", last_use(room, wide), sink.bytes, sink.flushes);
    } } }
}
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CededWriter(unittest.TestCase):
    def test_stored_writer_matches_and_reuse_stays_blocked(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        crate = Path(tmp.name) / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(MANIFEST)
        shutil.copy(ROOT / "tests/fixtures/ceded_writer.rs", crate / "src/lib.rs")
        (crate / "src/main.rs").write_text(DRIVER % ", ".join(map(str, ROOMS)))
        run = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                             cwd=crate, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        rows = run.stdout.splitlines()
        self.assertEqual(len(rows), len(ROOMS) * 4)

        output = Path(tmp.name) / "port"
        subprocess.run([*CLI, crate / "Cargo.toml", output], check=True, capture_output=True)
        report = json.loads((output / "translation.json").read_text())
        blocked = {item["name"] for item in report["functions"] if item["todo"]}
        self.assertEqual(blocked, BLOCKED)
        tests = []
        for at, row in enumerate(rows):
            room, wide, direct, last, n, data, flushes = re.fullmatch(
                r"(\d+) (\w+) (\w+) (\d+) \[(.*?)\] \[(.*?)\] (\d+)", row).groups()
            start = (f"Pen__a__W__new(move sink, {wide})" if direct == "true" else
                     f"PenBuilder__a__W__build(move PenBuilder__a__W__wide(move PenBuilder__a__W__new(move sink), {wide}))")
            puts = "\n".join(
                f'    let r{i}: u32 = match (try Pen__a__W__put(mut pen, "{text}")) {{ .Ok(v) => v, .Err(_) => 0 }}\n    assert r{i} == {value}'
                for i, (text, value) in enumerate(zip(["alpha", "", "be"], n.split(", "))))
            tests.append(f'''test "case {at}" {{
    assert last_use({room}, {wide}) == {last}
    let sink = Sink {{ bytes: [], room: {room}, flushes: 0 }}
    let pen: Pen<Sink> = {start}
{puts}
    match (try Pen__a__W__done(mut pen)) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}
    let want: Vec<u8> = [{data}]
    assert pen.out.bytes == want
    assert pen.out.flushes == {flushes}
}}''')
        (output / "port_tests.blood").write_text("namespace baport\n\n" + "\n".join(tests) + "\n")
        result = subprocess.run(["blood", "test", "--engine", "native"], cwd=output, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(f"passed={len(rows)} failed=0", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
