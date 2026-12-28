import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
pub fn masked(buffer: &[u8], signature: &[u8], mask: &[u8]) -> bool {
    buffer
        .iter()
        .zip(signature.iter())
        .zip(mask.iter().chain(std::iter::repeat(&0xFF)))
        .all(|((&byte, &sig), &mask)| byte & mask == sig)
}

pub fn cases() -> u64 {
    let mut out = 0u64;
    for (i, ok) in [
        masked(&[0x12, 0x34], &[0x12, 0x34], &[0xFF, 0xFF]),
        masked(&[0x12, 0x34], &[0x12, 0x34], &[0xFF]),
        masked(&[0x12, 0x34], &[0x12, 0x34], &[]),
        masked(&[0x12, 0x34], &[0x12], &[0xFF]),
        masked(&[0x12, 0x34], &[0x12, 0x35], &[0xFF]),
    ].into_iter().enumerate() {
        if ok { out |= 1u64 << i }
    }
    out
}

fn prefix<'a>(mask: &'a [u8], log: &mut Vec<u8>) -> &'a [u8] {
    log.push(1);
    mask
}
fn pick<'a>(x: &'a u8, log: &mut Vec<u8>) -> &'a u8 {
    log.push(2);
    x
}
pub fn order(buffer: &[u8], signature: &[u8], mask: &[u8], x: &u8, log: &mut Vec<u8>) -> bool {
    log.push(0);
    let result = buffer
        .iter()
        .zip(signature.iter())
        .zip(prefix(mask, log).iter().chain(std::iter::repeat(pick(x, log))))
        .all(|((&byte, &sig), &mask)| byte & mask == sig);
    log.push(3);
    result
}


pub struct Payload(u8);
impl Clone for Payload {
    fn clone(&self) -> Self {
        Payload(self.0 + 1)
    }
}

pub fn non_inert(buffer: &[u8], mask: &[Payload], payload: &Payload) -> bool {
    buffer
        .iter()
        .zip(mask.iter().chain(std::iter::repeat(payload)))
        .all(|(&byte, _)| byte == 0)
}

pub fn filtered_prefix(buffer: &[u8], signature: &[u8], mask: &[u8]) -> bool {
    buffer
        .iter()
        .zip(signature.iter())
        .zip(mask.iter().filter(|_| true).chain(std::iter::repeat(&0xFF)))
        .all(|((&byte, &sig), &mask)| byte & mask == sig)
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc")
class ChainRepeatZip(unittest.TestCase):
    def test_nested_zip_with_infinite_repeat_tail_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "fixture.rs"
            fixture.write_text(SOURCE)
            port = root / "port"
            result = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["masked", "cases"]:
                self.assertIsNone(items[name]["todo"], items[name]["todo"])
            self.assertEqual(items["order"]["todo"], "chain source")
            self.assertEqual(items["filtered_prefix"]["todo"], "chain source")
            self.assertEqual(items["non_inert"]["todo"], "chain source")

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + '\nfn main() { println!("{}", cases()); }\n')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.check_output([binary], text=True).strip()
            self.assertEqual(rust, "15")

            (port / "chain_test.blood").write_text(f'''namespace baport
test "chain repeat zip" {{
    assert masked([18u8, 52u8], [18u8, 52u8], [255u8, 255u8])
    assert masked([18u8, 52u8], [18u8, 52u8], [255u8])
    assert masked([18u8, 52u8], [18u8, 52u8], [])
    assert masked([18u8, 52u8], [18u8], [255u8])
    assert !masked([18u8, 52u8], [18u8, 53u8], [255u8])
    assert cases() == {rust}u64
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "chain_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-1600:])
            self.assertIn("executed=1 passed=1", output)


if __name__ == "__main__":
    unittest.main()
