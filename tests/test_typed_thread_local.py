import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]


SOURCE = r'''
use std::cell::Cell;
const SALT: u32 = 3;
thread_local! {
    static MASK: u32 = const { 0x805a + SALT };
    static WORD: Cell<u32> = const { Cell::new(u32::MAX - SALT) };
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static DELTA: Cell<i32> = const { Cell::new(-321) };
    static NEG: i32 = const { -41 };
    static FLAG: bool = const { true };
    static DELIMITER: char = const { '界' };
}
pub fn read_word() -> u32 { WORD.get() }
pub fn read_again(x: u32) -> u32 { WORD.get().wrapping_add(x) }
pub fn enabled() -> bool { ENABLED.get() }
pub fn delta() -> i32 { DELTA.get() }
pub fn inner() -> u32 {
    thread_local! { static LOCAL: Cell<u32> = const { Cell::new(777) }; }
    LOCAL.get()
}
pub fn mask(x: u32) -> u32 { MASK.with(move |m| x ^ *m) }
pub fn signed(x:i32) -> i32 { NEG.with(|&n| n.wrapping_add(x)) }
pub fn choose(x:bool) -> bool {FLAG.with(|b| if *b { !x } else { x })}
pub fn delim(c:char) -> bool { DELIMITER.with(|sep| *sep == c) }
pub fn next(x:u32) -> u32 { MASK.with(|m| m.wrapping_add(x)) }
pub fn inside() -> u32 { thread_local!{static LOCAL: u32 = const { 123 };} LOCAL.with(|x| *x) }
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    for (i, x) in [0u32, 1, 32768, 0x80000000, u32::MAX].into_iter().enumerate() {
        let (m, n) = std::thread::spawn(move || (mask(x), next(x))).join().unwrap();
        assert_eq!((m, n), (mask(x), next(x)));
        println!("test \"scalar key {i}\" {{");
        println!("    assert mask({x}u32) == {m}u32");
        println!("    assert next({x}u32) == {n}u32");
        println!("    assert signed({i}) == ({})", signed(i as i32));
        println!("    assert choose({}) == {}", i == 1, choose(i == 1));
        let word = std::thread::spawn(read_word).join().unwrap();
        assert_eq!(word, read_word());
        println!("    assert read_word() == {word}u32");
        println!("    assert read_again({x}u32) == {}u32", read_again(x));
        println!("    assert enabled() == {}", enabled());
        println!("    assert delta() == ({})", delta());
        println!("    assert inner() == {}", inner());
        println!("    assert inside() == {}", inside());
        for c in ['界', 'x'] {
            println!("    assert delim({}) == {}", c as u32, delim(c));
        }
        println!("}}");
    }
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in
                     subprocess.check_output(["rustup", "toolchain", "list"], text=True),
                     "requires Blood and the pinned rustc-dev nightly")
class ThreadLocal(unittest.TestCase):
    def translate(self, code):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        source = self.root / "sample.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_rust_oracle(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        source = self.root / "oracle.rs"
        source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", source,
                        "-o", exe], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([exe]))
        result = subprocess.check_output(["blood", "test"], cwd=self.port, text=True)
        self.assertIn("passed=5 failed=0 skipped=0 refused=0", result)

    def test_reject_mutation_observation_and_indirection(self):
        report = self.translate(r'''
use std::cell::Cell;
thread_local! {
    static MASK: u32 = const { 42 };
    static STATE: Cell<usize> = const { Cell::new(9) };
    static LAZY: u32 = std::process::id();
}
pub fn address() -> usize { MASK.with(|m| m as *const u32 as usize) }
pub fn writes() -> usize { STATE.with(|s| s.replace(0)) }
pub fn lazy() -> u32 { LAZY.with(|n| *n) }
pub fn capture(mut x: u32) -> u32 { MASK.with(|m| { x += *m; x }) }
pub fn escape() -> *const u32 { MASK.with(|m| m as *const u32) }
pub fn indirect() -> u32 { let key = &MASK; key.with(|x| *x) }
pub fn observable() -> u32 { MASK.with(|_| std::process::id()) }
pub fn writer() { STATE.set(123) }
''')
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertTrue({"address", "writes", "lazy", "capture", "escape", "indirect",
                         "observable", "writer"} <= blocked, blocked)

    def test_reject_cells_with_other_uses(self):
        report = self.translate(r'''
use std::cell::Cell;
use std::thread::LocalKey;
thread_local! {
    static WRITTEN: Cell<i32> = const { Cell::new(1) };
    static ESCAPES: Cell<i32> = const { Cell::new(2) };
    static ALIASED: Cell<i32> = const { Cell::new(3) };
    static NESTED: Cell<i32> = const { Cell::new(4) };
    static LAZY: Cell<i32> = Cell::new(5);
    pub static EXPORTED: Cell<i32> = const { Cell::new(6) };
    static CALLBACK: Cell<i32> = const { Cell::new(7) };
}
pub fn written() -> i32 { WRITTEN.get() }
mod other {
    pub fn set() { super::WRITTEN.set(9); }
}
pub fn escaped() -> i32 { ESCAPES.get() }
pub fn expose() -> &'static LocalKey<Cell<i32>> { &ESCAPES }
pub fn aliased() -> i32 { ALIASED.get() }
const ALIAS: &LocalKey<Cell<i32>> = &ALIASED;
pub fn nested() -> i32 { NESTED.get() }
pub fn writer() { let f = || NESTED.replace(9); f(); }
pub fn lazy() -> i32 { LAZY.get() }
pub fn external() -> i32 { EXPORTED.get() }
pub fn callback() -> i32 { CALLBACK.get() }
pub fn update() { CALLBACK.with(|v| v.set(8)) }
''')
        blocked = {f["name"] for f in report["functions"] if f["todo"]}
        self.assertTrue({"written", "escaped", "aliased", "nested", "lazy",
                         "external", "callback"} <= blocked, blocked)
