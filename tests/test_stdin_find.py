"""Replay interactive input and compare the interleaved stdout and read events."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, TOOLCHAIN, installed


EXAMPLE = """
use std::io;
pub fn run<T: Copy>(_marker: T) -> (String, usize, u32, usize, usize) {
    let mut buf = String::from("Éx:");
    let n = io::stdin().read_line(&mut buf).expect("read failure");
    buf.make_ascii_lowercase();
    print!("{}", buf);
    let values = [11u32, 12, 13, 14, 15, 16];
    let mut it = values.iter();
    let mut calls = 0;
    let found = it.find(|&&x| { calls += 1; x >= n as u32 + 11 }).copied().unwrap_or(0);
    (buf, n, found, calls, it.len())
}
pub fn wrapper() -> (String, usize, u32, usize, usize) { run(1u32) }
pub fn computed(p: &mut [String], i: usize) -> usize {
    io::stdin().read_line(&mut p[i]).expect("read failure")
}
pub fn error(p: &mut String) -> io::Result<usize> { io::stdin().read_line(p) }
pub fn dynamic(msg: &str) -> usize {
    let mut buf = String::new();
    io::stdin().read_line(&mut buf).expect(msg)
}
pub fn reborrow(p: &mut String) -> usize { io::stdin().read_line(p).expect("read failure") }
pub fn alias(it: &mut std::slice::Iter<'_, u8>) -> bool { it.find(|&&x| x == 0).is_some() }
pub fn cell(items: &[std::cell::Cell<u8>]) -> bool {
    let mut it = items.iter();
    it.find(|x| { x.set(1); true }).is_some()
}
pub fn calculated(p: &mut [String], i: usize) { p[i].make_ascii_lowercase(); }
fn reader() -> io::Stdin { println!("called"); io::stdin() }
pub fn side_effect() -> usize {
    let mut buf = String::new();
    reader().read_line(&mut buf).expect("reader")
}
pub fn from_handle() -> usize {
    let handle = io::stdin();
    let mut buf = String::new();
    handle.read_line(&mut buf).expect("reader")
}
fn main() {
    let (_, n, found, calls, remaining) = wrapper();
    eprintln!("[{n},{found},{calls},{remaining}]");
}
"""


GAMES = [
    ["bad\n", "  A1 \r\n", "a1\n", "b2\n", "a2\n", "a3\n", "b1\n"],
    [v + "\n" for v in "a2 b2 b1 a1 b3 c2 c1 a3 c3".split()],
]
PROMPT = "Type in coordinate for X mark to be played. ie. a1 etc.\n"


def rust_program(root, code):
    exe = root / "oracle"
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings", "-", "-o", exe],
                   input=code, text=True, check=True)
    return exe


def replay(index, lines, expected, call):
    layer = f"Replay{index}"
    verify = f"Inspect{index}"
    events = "\n".join(
        f"if i == {i}u64 {{ return .Some({json.dumps(line, ensure_ascii=False)}) }}"
        for i, line in enumerate(lines)
    )
    return f"""
service {verify} {{ fn verify(); }}
layer {layer}: BaStdin, BaStdout, {verify} {{
    let count: std.sync.Mutex<u64> = std.sync.Mutex.new<u64>(0u64)
    let log: std.sync.Mutex<Vec<str>> = std.sync.Mutex.new<Vec<str>>([])
    fn write(text: str) {{ log.with(|mut parts| parts.push(text.clone())) }}
    fn read_line() -> Option<str> {{
        log.with(|mut parts| parts.push("<read>"))
        let i = count.with(|mut n| {{ let old = n
            n += 1u64
            old }})
        {events}
        .None
    }}
    fn verify() {{
        count.with(|mut n| {{ assert n == {len(lines)}u64 }})
        log.with(|mut parts| {{
            let buf = "".clone()
            for i in 0u64..parts.len() {{ buf.push(parts[i]) }}
            assert buf == {json.dumps(expected, ensure_ascii=False)}
        }})
    }}
}}
test "lines {index}" {{
    provide {{ {layer} }} {{
        {call}
        {verify}.verify()
    }}
}}"""


def games(root, code, name):
    exe = rust_program(root, code)
    for index, lines in enumerate(GAMES):
        output = subprocess.check_output([exe], input="".join(lines), text=True, timeout=5)
        assert output.count(PROMPT) == len(lines)
        assert output.endswith(("Player O Wins!\n", "Draw game.\n")[index])
        (root / f"game{index}.txt").write_text(output)
        yield replay(index, lines, output.replace(PROMPT, PROMPT + "<read>"), name + "()")


@unittest.skipUnless(installed(), "requires the pinned compiler and Blood")
class StdinFind(unittest.TestCase):
    def test_boundary(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "input.rs"
            source.write_text(EXAMPLE.split("fn main()")[0])
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            meta = json.loads((port / "translation.json").read_text())
            self.assertEqual({r["rust"] for r in meta["functions"] if r["todo"]},
                             {"computed", "error", "dynamic", "reborrow", "alias", "cell",
                              "calculated", "from_handle", "reader", "side_effect"})
            exe = rust_program(root, EXAMPLE)
            cases = []
            for line in ["", "\n", "A", "ÉZ\n", "ABCDE\r\n"]:
                run = subprocess.run([exe], input=line.encode(), capture_output=True, check=True)
                output = run.stdout.decode()
                n, found, calls, remaining = json.loads(run.stderr)
                for function in ("run<u32>(1u32)", "run__u32(1u32)", "wrapper()"):
                    call = f"""let got = {function}
        assert got.0 == {json.dumps(output, ensure_ascii=False)}
        assert got.1 == {n}u64
        assert got.2 == {found}u32
        assert got.3 == {calls}u64
        assert got.4 == {remaining}u64"""
                    cases.append(replay(len(cases), [line], "<read>" + output, call))
            native(root, port, cases)

            # An invalid UTF-8 line fails read_line before the print.
            failed = subprocess.run([exe], input=b"\xff\n", capture_output=True)
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn(b"read failure", failed.stderr)
            self.assertEqual(failed.stdout, b"")
            with (port / "port.blood").open("a") as module:
                module.write("""
layer Failure: BaStdin, BaStdout {
    fn read_line() -> Option<str> { .None }
    fn write(text: str) { }
}
test "decode failure" { provide { Failure } { let _ = wrapper() } }
""")
            run = subprocess.run(
                ["blood", "test", "baport.decode failure", "--engine", "native", "--db", root / "failure"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            result = run.stdout + run.stderr
            self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", result)
            self.assertIn("blood trap:", result)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").exists(), "requires pinned graph")
    def test_pinned(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = CHECKOUT / "src/graph/depth_first_search_tic_tac_toe.rs"
            port = root / "port"
            subprocess.run([*CLI, source, port, "--edition", "2021"], check=True, stdout=subprocess.DEVNULL)
            meta = json.loads((port / "translation.json").read_text())
            main, = [r for r in meta["functions"] if r["rust"] == "main"]
            self.assertIsNone(main["todo"])
            self.assertEqual(main["needs"], ["BaStdin", "BaStdout"])
            native(root, port, list(games(root, source.read_text(), main["name"])))


if __name__ == "__main__":
    unittest.main()
