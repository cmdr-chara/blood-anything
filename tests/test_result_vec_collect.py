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


SOURCE = r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure {
    BadDigits,
    TooBig(u32),
}

pub fn collect_hex(parts: &[&str]) -> Result<u32, Failure> {
    let hex_string: String = parts
        .iter()
        .map(|part| {
            let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
            if num > 255 {
                return Err(Failure::TooBig(num));
            }
            Ok(format!("{num:02x}"))
        })
        .collect::<Result<Vec<String>, Failure>>()?
        .join("");
    u32::from_str_radix(&hex_string, 16).map_err(|_| Failure::BadDigits)
}

pub fn first_error_stops(parts: &[&str], calls: &mut u32) -> Result<Vec<String>, Failure> {
    parts.iter().map(|part| {
        *calls += 1;
        if *calls == 2 {
            return Err(Failure::BadDigits);
        }
        Ok((*part).to_owned())
    }).collect()
}

pub fn generic_copy<T: Copy>(parts: &[T]) -> Result<Vec<T>, Failure> {
    parts.iter().map(|part| Ok(*part)).collect()
}

pub fn plain_guard(parts: &[u64]) -> Vec<u64> {
    parts.iter().map(|part| {
        if *part == 0 {
            return 0;
        }
        *part + 1
    }).collect()
}

pub fn copy_u64_caller(parts: &[u64]) -> Result<Vec<u64>, Failure> {
    generic_copy(parts)
}

pub fn skip_before_map(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let collected = parts.iter().skip(1).map(|part| {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    }).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn upstream_local_filter(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let keep = |part: &&&str| !part.is_empty();
    let parse = |part: &&str| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let collected = parts.iter().filter(keep).map(parse).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn alias_direct_local(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parse = |part: &&str| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let parsed = parts.iter().map(parse);
    let collected = parsed.collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn direct_inline_alias(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parsed = parts.iter().map(|part| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    });
    let collected = parsed.collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn manual_collect(parts: &[&str]) -> u32 {
    let result = parts.iter().map(|part| {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    }).collect::<Result<Vec<u32>, Failure>>();
    match result {
        Ok(values) => values.len() as u32,
        Err(_) => 99,
    }
}
'''

NEGATIVES = {
    "borrowed_items": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { Bad }
pub fn borrowed_items<'a>(parts: &'a [&'a str]) -> Result<Vec<&'a str>, Failure> {
    parts.iter().map(|part| Ok(*part)).collect()
}
''',
    "borrowed_error": r'''
pub fn borrowed_error<'a>(parts: &[u64], error: &'a str) -> Result<Vec<u64>, &'a str> {
    parts.iter().map(|part| if *part == 0 { Err(error) } else { Ok(*part) }).collect()
}
''',
    "skip_can_drop_error": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { BadDigits }
pub fn skip_can_drop_error(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let collected = parts.iter().map(|part| {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    }).skip(1).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}
''',
    "filter_can_drop_error": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { BadDigits }
pub fn filter_can_drop_error(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let collected = parts.iter().map(|part| {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    }).filter(Result::is_ok).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}
''',
    "mutable_local_parse_capture": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { BadDigits }
pub fn mutable_local_parse_capture(parts: &[&str], calls: &mut u32) -> Result<Vec<u32>, Failure> {
    let parse = |part: &&str| -> Result<u32, Failure> {
        *calls += 1;
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let collected = parts.iter().map(parse).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}
''',
    "mutable_internal_adapter_capture": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { BadDigits }
pub fn mutable_internal_adapter_capture(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let mut seen = 0u32;
    let keep = |part: &&&str| {
        seen += 1;
        !part.is_empty()
    };
    let parse = |part: &&str| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let collected = parts.iter().filter(keep).map(parse).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}
''',
    "nested_closure_can_catch_error": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { BadDigits }
pub fn nested_closure_can_catch_error(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let collected = parts.iter().map(|part| {
        let parsed: Result<u32, Failure> = (|| {
            let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
            Ok(num)
        })();
        match parsed {
            Ok(num) => Ok(num),
            Err(_) => Ok(0),
        }
    }).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}
''',
    "mutable_try_capture": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { BadDigits }
pub fn mutable_try_capture(parts: &[&str], calls: &mut u32) -> Result<Vec<u32>, Failure> {
    let collected = parts.iter().map(|part| {
        *calls += 1;
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    }).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}
''',
    "mutable_alias_capture": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { BadDigits }
pub fn mutable_alias_capture(parts: &[&str], calls: &mut u32) -> Result<Vec<u32>, Failure> {
    let parsed = parts.iter().map(|part| {
        *calls += 1;
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    });
    let collected = parsed.collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}
''',
    "custom_clone_piece": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { Bad }
#[derive(Debug, PartialEq)]
pub struct CustomClone(u32);
impl Clone for CustomClone {
    fn clone(&self) -> Self { CustomClone(self.0 + 1) }
}
pub fn custom_clone_piece() -> Result<Vec<CustomClone>, Failure> {
    [CustomClone(1), CustomClone(2)].iter().map(|part| {
        if part.0 == 2 { Err(Failure::Bad) } else { Ok(CustomClone(part.0)) }
    }).collect()
}
''',
    "drop_piece": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { Bad }
#[derive(Debug, PartialEq)]
pub struct DropPiece(u32);
impl Drop for DropPiece {
    fn drop(&mut self) {}
}
pub fn drop_piece() -> Result<Vec<DropPiece>, Failure> {
    [DropPiece(1), DropPiece(2)].iter().map(|part| {
        if part.0 == 2 { Err(Failure::Bad) } else { Ok(DropPiece(part.0)) }
    }).collect()
}
''',
    "complex_guard": r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { Bad }
pub fn complex_guard(parts: &[u64]) -> Result<Vec<u64>, Failure> {
    parts.iter().map(|part| {
        if *part == 1 {
            let adjusted = *part + 1;
            return Err(Failure::Bad);
        }
        Ok(*part)
    }).collect()
}
''',
}

LOCAL_CLOSURE_SOURCE = r'''
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure { BadDigits }

pub fn local_skip_can_drop_error(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parse = |part: &&str| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let collected = parts.iter().map(parse).skip(1).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn local_filter_can_drop_error(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parse = |part: &&str| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let collected = parts.iter().map(parse).filter(Result::is_ok).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn local_map_can_rewrite_error(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parse = |part: &&str| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let collected = parts.iter().map(parse).map(|item| match item {
        Ok(num) => Ok(num),
        Err(_) => Ok(0),
    }).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn alias_local_skip(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parse = |part: &&str| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let parsed = parts.iter().map(parse);
    let collected = parsed.skip(1).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn alias_local_filter(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parse = |part: &&str| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let parsed = parts.iter().map(parse);
    let collected = parsed.filter(Result::is_ok).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn alias_local_rewrite(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parse = |part: &&str| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    };
    let parsed = parts.iter().map(parse);
    let collected = parsed.map(|item| match item {
        Ok(num) => Ok(num),
        Err(_) => Ok(0),
    }).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn alias_inline_skip(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parsed = parts.iter().map(|part| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    });
    let collected = parsed.skip(1).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn alias_inline_filter(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parsed = parts.iter().map(|part| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    });
    let collected = parsed.filter(Result::is_ok).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn alias_inline_rewrite(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parsed = parts.iter().map(|part| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    });
    let collected = parsed.map(|item| match item {
        Ok(num) => Ok(num),
        Err(_) => Ok(0),
    }).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}

pub fn consecutive_adapters(parts: &[&str]) -> Result<Vec<u32>, Failure> {
    let parsed = parts.iter().map(|part| -> Result<u32, Failure> {
        let num: u32 = part.parse().map_err(|_| Failure::BadDigits)?;
        Ok(num)
    }).skip(1);
    let collected = parsed.filter(Result::is_ok).collect::<Result<Vec<u32>, Failure>>()?;
    Ok(collected)
}
'''

LOCAL_CLOSURE_ORACLE = LOCAL_CLOSURE_SOURCE + r'''
fn main() {
    assert_eq!(local_skip_can_drop_error(&["bad", "12"]), Ok(vec![12]));
    assert_eq!(local_filter_can_drop_error(&["bad", "12"]), Ok(vec![12]));
    assert_eq!(local_map_can_rewrite_error(&["bad", "12"]), Ok(vec![0, 12]));
    assert_eq!(alias_local_skip(&["bad", "12"]), Ok(vec![12]));
    assert_eq!(alias_local_filter(&["bad", "12"]), Ok(vec![12]));
    assert_eq!(alias_local_rewrite(&["bad", "12"]), Ok(vec![0, 12]));
    assert_eq!(alias_inline_skip(&["bad", "12"]), Ok(vec![12]));
    assert_eq!(alias_inline_filter(&["bad", "12"]), Ok(vec![12]));
    assert_eq!(alias_inline_rewrite(&["bad", "12"]), Ok(vec![0, 12]));
    assert_eq!(consecutive_adapters(&["bad", "12", "13"]), Ok(vec![12, 13]));
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(collect_hex(&["10", "255", "16"]), Ok(720656));
    assert_eq!(collect_hex(&["01", "256", "ff"]), Err(Failure::TooBig(256)));
    assert_eq!(collect_hex(&["01", "zz", "ff"]), Err(Failure::BadDigits));
    let mut calls = 0;
    assert_eq!(
        first_error_stops(&["a", "b", "c"], &mut calls),
        Err(Failure::BadDigits)
    );
    assert_eq!(calls, 2);
    calls = 0;
    assert_eq!(
        first_error_stops(&["only"], &mut calls).as_deref(),
        Ok(["only".to_owned()].as_slice())
    );
    assert_eq!(calls, 1);
    assert_eq!(skip_before_map(&["bad", "2", "3"]), Ok(vec![2, 3]));
    assert_eq!(upstream_local_filter(&["", "12"]), Ok(vec![12]));
    assert_eq!(upstream_local_filter(&["", "bad"]), Err(Failure::BadDigits));
    assert_eq!(alias_direct_local(&["1", "2"]), Ok(vec![1, 2]));
    assert_eq!(alias_direct_local(&["bad", "2"]), Err(Failure::BadDigits));
    assert_eq!(direct_inline_alias(&["3", "4"]), Ok(vec![3, 4]));
    assert_eq!(direct_inline_alias(&["bad", "4"]), Err(Failure::BadDigits));
    assert_eq!(plain_guard(&[0, 2]), vec![0, 3]);
    assert_eq!(copy_u64_caller(&[3, 4]), Ok(vec![3, 4]));
    assert_eq!(generic_copy::<u64>(&[1, 2]), Ok(vec![1, 2]));
    assert_eq!(generic_copy::<bool>(&[true, false]), Ok(vec![true, false]));
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ResultVecCollect(unittest.TestCase):
    def translate(self, root: Path, source: str, name: str) -> Path:
        input_rs = root / f"{name}.rs"
        input_rs.write_text(source)
        port = root / f"{name}-port"
        translated = subprocess.run([*CLI, input_rs, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        return port

    def test_vec_result_collect_and_closure_guards(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            port = self.translate(root, SOURCE, "input")
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["collect_hex", "first_error_stops", "generic_copy", "plain_guard", "copy_u64_caller", "skip_before_map", "upstream_local_filter", "alias_direct_local", "direct_inline_alias"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["manual_collect"]["todo"])

            (port / "result_vec_collect_test.blood").write_text('''namespace baport
test "result vec collect" {
    assert match (try collect_hex(["10", "255", "16"])) { .Ok(v) => v == 720656u32, .Err(_) => false }
    assert match (try collect_hex(["01", "256", "ff"])) {
        .Ok(_) => false,
        .Err(e) => match e.value { .TooBig { field0: n } => n == 256u32, _ => false },
    }
    assert match (try collect_hex(["01", "zz", "ff"])) {
        .Ok(_) => false,
        .Err(e) => match e.value { .BadDigits => true, _ => false },
    }
    let calls: u32 = 0
    assert match (try first_error_stops(["a", "b", "c"], mut calls)) {
        .Ok(_) => false,
        .Err(e) => match e.value { .BadDigits => true, _ => false },
    }
    assert calls == 2u32
    calls = 0
    assert match (try first_error_stops(["only"], mut calls)) {
        .Ok(values) => values.len() == 1 && values[0] == "only",
        .Err(_) => false,
    }
    assert calls == 1u32
    assert match (try skip_before_map(["bad", "2", "3"])) {
        .Ok(values) => values.len() == 2 && values[0] == 2u32 && values[1] == 3u32,
        .Err(_) => false,
    }
    assert match (try upstream_local_filter(["", "12"])) {
        .Ok(values) => values.len() == 1 && values[0] == 12u32,
        .Err(_) => false,
    }
    assert match (try upstream_local_filter(["", "bad"])) {
        .Ok(_) => false,
        .Err(e) => match e.value { .BadDigits => true, _ => false },
    }
    assert match (try alias_direct_local(["1", "2"])) {
        .Ok(values) => values.len() == 2 && values[0] == 1u32 && values[1] == 2u32,
        .Err(_) => false,
    }
    assert match (try alias_direct_local(["bad", "2"])) {
        .Ok(_) => false,
        .Err(e) => match e.value { .BadDigits => true, _ => false },
    }
    assert match (try direct_inline_alias(["3", "4"])) {
        .Ok(values) => values.len() == 2 && values[0] == 3u32 && values[1] == 4u32,
        .Err(_) => false,
    }
    assert match (try direct_inline_alias(["bad", "4"])) {
        .Ok(_) => false,
        .Err(e) => match e.value { .BadDigits => true, _ => false },
    }
    let plain = plain_guard([0u64, 2u64])
    assert plain.len() == 2 && plain[0] == 0u64 && plain[1] == 3u64
    let direct_u64 = try generic_copy<u64>([1u64, 2u64])
    assert match direct_u64 { .Ok(values) => values.len() == 2 && values[0] == 1u64 && values[1] == 2u64, .Err(_) => false }
    let direct_bool = try generic_copy<bool>([true, false])
    assert match direct_bool { .Ok(values) => values.len() == 2 && values[0] && !values[1], .Err(_) => false }
    let specialized = try generic_copy__u64([5u64, 6u64])
    assert match specialized { .Ok(values) => values.len() == 2 && values[0] == 5u64 && values[1] == 6u64, .Err(_) => false }
    assert match (try copy_u64_caller([3u64, 4u64])) {
        .Ok(values) => values.len() == 2 && values[0] == 3u64 && values[1] == 4u64,
        .Err(_) => false,
    }
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "result_vec_collect_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_unsupported_vec_result_shapes_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "local-closure-oracle.rs"
            oracle.write_text(LOCAL_CLOSURE_ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "local-closure-oracle"],
                check=True,
            )
            subprocess.run([root / "local-closure-oracle"], check=True)
            local_port = self.translate(root, LOCAL_CLOSURE_SOURCE, "local_closures")
            local_report = json.loads((local_port / "translation.json").read_text())
            local_items = {item["name"]: item for item in local_report["functions"]}
            for name in [
                "local_skip_can_drop_error",
                "local_filter_can_drop_error",
                "local_map_can_rewrite_error",
                "alias_local_skip",
                "alias_local_filter",
                "alias_local_rewrite",
                "alias_inline_skip",
                "alias_inline_filter",
                "alias_inline_rewrite",
                "consecutive_adapters",
            ]:
                self.assertEqual(local_items[name]["todo"], "collect result closure propagation", name)
            for name, source in NEGATIVES.items():
                port = self.translate(root, source, name)
                report = json.loads((port / "translation.json").read_text())
                item = report["functions"][-1]
                self.assertIsNotNone(item["todo"], (name, item))


if __name__ == "__main__":
    unittest.main()
