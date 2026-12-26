import json
import os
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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ResultChannelCombinators(unittest.TestCase):
    def test_map_over_fallible_call_preserves_effects(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""fn make<T>(x: T, fail: bool) -> Result<T, u32> {
    if fail { Err(9) } else { Ok(x) }
}
pub fn channel_identity<T>(x: T, fail: bool) -> Result<T, u32> {
    make(x, fail).map(Into::into)
}
fn tagged_state(state: &mut Vec<u64>, n: u64, fail: bool) -> Result<u64, u32> {
    state.push(1);
    if fail { state.push(2); Err(9) } else { Ok(n) }
}
pub fn channel_effect(state: &mut Vec<u64>, n: u64, fail: bool) -> Result<u64, u32> {
    tagged_state(state, n, fail).map(|x| {
        state.push(3);
        x + 10
    })
}
pub fn chain_effect(state: &mut Vec<u64>, n: u64, mode: u64) -> Result<u64, u32> {
    tagged_state(state, n, mode == 0)
        .map_err({ state.push(3); |error| { state.push(4); error + 20 } })
        .and_then({ state.push(5); |x| {
            state.push(6);
            if mode == 1 { Err(30) } else { Ok(x + 10) }
        }})
        .map({ state.push(7); |x| { state.push(8); x + 1 }})
}
pub fn chain_payload(mode: u64) -> Result<Vec<u64>, u32> {
    make(vec![1], mode == 0)
        .map_err(|error| error + 20)
        .and_then(|mut value| {
            value.push(2);
            if mode == 1 { Err(30) } else { Ok(value) }
        })
        .map(|mut value| {
            value.push(3);
            value
        })
}
pub struct Payload { pub n: u64 }
impl Clone for Payload {
    fn clone(&self) -> Self { panic!("unexpected clone") }
}
pub fn chain_affine(mode: u64) -> Result<Payload, u32> {
    make(Payload { n: 1 }, mode == 0)
        .map_err(|error| error + 20)
        .and_then(|mut value| {
            value.n += 2;
            if mode == 1 { Err(30) } else { Ok(value) }
        })
        .map(|mut value| {
            value.n += 3;
            value
        })
}
pub fn construction_binding(state: &mut Vec<u64>, fail: bool) -> Result<u64, u32> {
    make(1u64, fail).map_err({ let tag = 3u32; state.push((tag).into()); move |error| error + tag })
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["channel_identity"]["todo"])
            self.assertIsNone(items["channel_effect"]["todo"])
            self.assertIsNone(items["chain_effect"]["todo"])
            self.assertIsNone(items["chain_payload"]["todo"])
            self.assertIsNone(items["chain_affine"]["todo"])
            self.assertEqual(items["construction_binding"]["todo"], "callback construction binding")

            (port / "direct_test.blood").write_text("""namespace baport

test "result chains" {
    assert match (try channel_identity<u64>(7u64, false)) { .Ok(value) => value == 7, _ => false }
    assert match (try channel_identity<u64>(7u64, true)) { .Err(error) => error.value == 9, _ => false }

    let bad_log: Vec<u64> = []
    assert match (try channel_effect(mut bad_log, 5u64, true)) { .Err(error) => error.value == 9, _ => false }
    assert bad_log.len() == 2
    assert bad_log[0] == 1
    assert bad_log[1] == 2
    let good_log: Vec<u64> = []
    assert match (try channel_effect(mut good_log, 5u64, false)) { .Ok(value) => value == 15, _ => false }
    assert good_log.len() == 2
    assert good_log[0] == 1
    assert good_log[1] == 3

    let log0: Vec<u64> = []
    assert match (try chain_effect(mut log0, 5u64, 0u64)) { .Err(error) => error.value == 29, _ => false }
    assert log0.len() == 6
    assert log0[0] == 1
    assert log0[1] == 2
    assert log0[2] == 3
    assert log0[3] == 4
    assert log0[4] == 5
    assert log0[5] == 7

    let log1: Vec<u64> = []
    assert match (try chain_effect(mut log1, 5u64, 1u64)) { .Err(error) => error.value == 30, _ => false }
    assert log1.len() == 5
    assert log1[0] == 1
    assert log1[1] == 3
    assert log1[2] == 5
    assert log1[3] == 6
    assert log1[4] == 7

    let log2: Vec<u64> = []
    assert match (try chain_effect(mut log2, 5u64, 2u64)) { .Ok(value) => value == 16, _ => false }
    assert log2.len() == 6
    assert log2[0] == 1
    assert log2[1] == 3
    assert log2[2] == 5
    assert log2[3] == 6
    assert log2[4] == 7
    assert log2[5] == 8

    assert match (try chain_payload(0u64)) { .Err(error) => error.value == 29, _ => false }
    assert match (try chain_payload(1u64)) { .Err(error) => error.value == 30, _ => false }
    assert match (try chain_payload(2u64)) { .Ok(value) => value.len() == 3 && value[0] == 1 && value[1] == 2 && value[2] == 3, _ => false }

    assert match (try chain_affine(0u64)) { .Err(error) => error.value == 29, _ => false }
    assert match (try chain_affine(1u64)) { .Err(error) => error.value == 30, _ => false }
    assert match (try chain_affine(2u64)) { .Ok(value) => value.n == 6, _ => false }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    let mut bad = Vec::new();
    let bad_error = channel_effect(&mut bad, 5, true).unwrap_err();
    let mut good = Vec::new();
    let good_value = channel_effect(&mut good, 5, false).unwrap();
    println!("{} {:?} {} {:?}", bad_error, bad, good_value, good);
    println!("{} {}", channel_identity(7u64, false).unwrap(), channel_identity(7u64, true).unwrap_err());
    for mode in [0u64, 1, 2] {
        let mut log = Vec::new();
        let outcome = match chain_effect(&mut log, 5, mode) {
            Ok(value) => format!("ok{value}"),
            Err(error) => format!("err{error}"),
        };
        print!("{mode}:{outcome}:{log:?} ");
    }
    println!();
    for mode in [0u64, 1, 2] {
        let outcome = match chain_payload(mode) {
            Ok(value) => format!("ok{value:?}"),
            Err(error) => format!("err{error}"),
        };
        print!("{mode}:{outcome} ");
    }
    println!();
    for mode in [0u64, 1, 2] {
        let outcome = match chain_affine(mode) {
            Ok(value) => format!("ok{}", value.n),
            Err(error) => format!("err{error}"),
        };
        print!("{mode}:{outcome} ");
    }
    println!();
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            output = subprocess.check_output([binary], text=True)
            self.assertEqual(
                output,
                "9 [1, 2] 15 [1, 3]\n7 9\n"
                "0:err29:[1, 2, 3, 4, 5, 7] 1:err30:[1, 3, 5, 6, 7] 2:ok16:[1, 3, 5, 6, 7, 8] \n"
                "0:err29 1:err30 2:ok[1, 2, 3] \n"
                "0:err29 1:err30 2:ok6 \n",
            )


if __name__ == "__main__":
    unittest.main()
