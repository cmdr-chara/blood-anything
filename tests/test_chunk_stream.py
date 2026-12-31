"""Differential checks for lockstep copied slice iterators over complete chunks."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

ADAPTER = r"""
#[track_caller]
pub fn copy_columns<const C: usize, const W: usize>(target: &mut [u8], data: &[&[u8]]) {
    scatter::<C, W>(
        target.as_chunks_mut::<W>().0,
        <[_; C]>::try_from(data).unwrap().map(|x| x.as_chunks::<W>().0),
    )
}
"""

KERNEL = r"""
fn scatter<const C: usize, const W: usize>(dst: &mut [[u8; W]], sources: [&[[u8; W]]; C]) {
    let mut streams = sources.map(|s| s.iter().copied());
    for block in dst.as_chunks_mut::<C>().0 {
        let options = streams.each_mut().map(Iterator::next);
        for at in 0..C {
            block[at] = options[at].unwrap_or(block[at]);
        }
    }
}
"""

REJECTED = {
    "wrong_index": KERNEL.replace("options[at]", "options[0]"),
    "wrong_default": KERNEL.replace("unwrap_or(block[at])", "unwrap_or(block[0])"),
    "short_range": KERNEL.replace("0..C", "1..C"),
    "wrong_step": KERNEL.replace("as_chunks_mut::<C>", "as_chunks_mut::<W>"),
    "extra_write": KERNEL.replace("let options", "block[0] = [3; W]; let options"),
    "side_effect": ADAPTER.replace("x.as_chunks::<W>().0", "{ assert!(x.len() > 0); x.as_chunks::<W>().0 }"),
    "different_source": ADAPTER.replace("x.as_chunks", "data[0].as_chunks"),
    "unchecked_length": ADAPTER.replace(
        "<[_; C]>::try_from(data).unwrap()", "<[_; C]>::try_from(&data[..C]).unwrap()"
    ),
}

SOURCE = ADAPTER + KERNEL + """
pub fn pairs(dst: &mut [u8], data: &[&[u8]]) { copy_columns::<2, 2>(dst, data) }
pub fn triples(dst: &mut [u8], data: &[&[u8]]) { copy_columns::<3, 1>(dst, data) }
""" + "".join(
    source.replace("fn scatter", f"fn {name}").replace("fn copy_columns", f"fn {name}")
    for name, source in REJECTED.items()
)

# Full rows, a partial output group, a partial input chunk, an exhausted
# column, no complete groups and an input longer than the destination.
CASES = [
    ("pairs", 15, [[1, 2, 3, 4, 5], [6, 7, 8, 9, 10, 11, 12, 13]]),
    ("pairs", 3, [[1, 2], [3, 4]]),
    ("pairs", 0, [[], []]),
    ("triples", 11, [[7, 8], [], [4, 3, 2, 1]]),
    ("copy_columns<K1, K4>", 13, [[1, 2, 3, 4, 5, 6, 7, 8, 9]]),
]


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustc"), "requires rustc and Blood")
class ChunkStream(unittest.TestCase):
    def test_complete_groups_preserve_unfilled_slots(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            source = root / "columns.rs"
            source.write_text(SOURCE)
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stderr[-3000:])
            report = json.loads((port / "translation.json").read_text())
            items = {f["rust"]: f for f in report["functions"]}
            for name in ("scatter", "copy_columns", "pairs", "triples"):
                self.assertIsNone(items[name]["todo"], items[name])
                self.assertEqual(items[name]["mut_params"], [0])
            for name in REJECTED:
                self.assertIsNotNone(items[name]["todo"], name)

            main = [SOURCE, "fn main() {"]
            for fn, n, columns in CASES:
                call = fn.replace("<K1, K4>", "::<1, 4>")
                inputs = ", ".join(f"&{values}" for values in columns)
                main.extend([
                    f"let mut dst: Vec<u8> = {list(range(100, 100 + n))}.to_vec();",
                    f"{call}(&mut dst, &[{inputs}]);",
                    'println!("{:?}", dst);',
                ])
            oracle = root / "oracle.rs"
            oracle.write_text("\n".join([*main, "}"]))
            compiled = subprocess.run(
                ["rustc", "--edition=2021", oracle, "-o", root / "oracle"], capture_output=True, text=True
            )
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            expected = subprocess.check_output([root / "oracle"], text=True).splitlines()
            blood = [
                "namespace baport",
                "struct K1 {}",
                "impl BaConst_usize for K1 { fn value() -> u64 { 1 } }",
                "struct K4 {}",
                "impl BaConst_usize for K4 { fn value() -> u64 { 4 } }",
                'test "lockstep complete chunks" {',
            ]
            for case, ((fn, n, columns), result) in enumerate(zip(CASES, expected, strict=True)):
                dst = f"dst{case}"
                blood.append(f"    let {dst}: Vec<u8> = {list(range(100, 100 + n))}")
                inputs = []
                for i, values in enumerate(columns):
                    column = f"data{case}_{i}"
                    blood.append(f"    let {column}: Vec<u8> = {values}")
                    inputs.append(f"{column}[..]")
                blood.append(f"    {fn}(mut {dst}[..], [{', '.join(inputs)}])")
                blood.append(f"    assert {dst}.len() == {n}u64")
                for i, value in enumerate(json.loads(result)):
                    blood.append(f"    assert {dst}[{i}] == {value}u8")
            test = port / "chunk_stream_test.blood"
            test.write_text("\n".join([*blood, "}", ""]))
            for command in (
                ["blood", "check", "--json", "--all-errors", "."],
                ["blood", "test", test.name, "--engine", "native"],
            ):
                run = subprocess.run(command, cwd=port, capture_output=True, text=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, 0, output[:2400])
            self.assertIn("executed=1 passed=1", output)
