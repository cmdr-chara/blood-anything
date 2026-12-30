import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = """
pub enum Fault { Opaque(std::rc::Rc<u8>), Bad }
type R<T> = Result<T, Fault>;
pub fn yes() -> R<()> { Ok(()) }
pub fn number(i:i32) -> R<i32> { Ok(i + 1) }
pub fn update(i:&mut i32) -> R<bool> { Ok({ *i += 1; *i > 4 }) }
pub fn option() -> R<Option<bool>> { Ok(None) }
pub fn early(b:bool) -> R<i32> { Ok(if b { return Err(Fault::Bad) } else { 9 }) }
pub fn error() -> R<i32> { Err(Fault::Bad) }
pub fn propagate(r: R<i32>) -> R<i32> { Ok(r?) }
pub fn wrong() -> R<i32> { number(1) }
pub fn hidden_return(b: bool) -> R<()> { Ok({ if b { return Err(Fault::Bad) } }) }
pub fn via_try() -> R<i32> { Ok(error()?) }
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    println!("test \"direct successful results\" {{");
    println!("    assert match yes() {{ .Ok(_) => {}, _ => false }}", yes().is_ok());
    println!("    assert number(2).unwrap_or(0) == {}", number(2).ok().unwrap());
    println!("    assert match option() {{ .Ok(v) => v.is_none(), _ => false }}");
    assert_eq!(option().ok(), Some(None));
    let mut n = 3;
    println!("    let n = 3i32");
    for _ in 0..2 {
        let result = update(&mut n).ok().unwrap();
        println!("    assert match update(mut n) {{ .Ok(v) => v == {result}, _ => false }}");
        println!("    assert n == {n}");
    }
    println!("}}");
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class DirectResult(unittest.TestCase):
    def test_success_only_with_unrepresentable_error(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            source = root / "source.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            translated = {item["name"] for item in report["functions"] if not item["todo"]}
            self.assertEqual(translated, {"yes", "number", "update", "option"})
            runner = root / "runner.rs"
            runner.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            subprocess.run(["rustc", "+" + TOOLCHAIN, runner, "-o", binary], check=True)
            (port / "direct_test.blood").write_bytes(subprocess.check_output([binary]))
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, text=True,
            )
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)


if __name__ == "__main__":
    unittest.main()
