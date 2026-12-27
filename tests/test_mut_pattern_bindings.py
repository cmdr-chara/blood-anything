import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
#[derive(Clone)]
pub struct Owned {
    pub value: u64,
    pub extra: Vec<u64>,
}

fn owned(input: Option<Owned>, delta: u64) -> Option<Owned> {
    if let Some(mut owned) = input {
        owned.value += delta;
        owned.extra.push(owned.value);
        Some(owned)
    } else {
        None
    }
}

pub fn iflet_mut_owned(input: Option<Owned>, delta: u64) -> Option<Owned> {
    owned(input, delta)
}

pub fn match_mut_owned(input: Option<Owned>, delta: u64) -> Option<Owned> {
    match input {
        Some(mut owned) => {
            owned.value += delta * 2;
            owned.extra.push(owned.value);
            Some(owned)
        }
        None => None,
    }
}

pub fn scalar_match(input: Option<u8>, add: u8) -> u8 {
    match input {
        Some(mut value) => {
            value += add;
            value * 2
        }
        None => 0,
    }
}

pub fn while_mut(mut input: Option<u8>) -> u8 {
    let mut total = 0u8;
    while let Some(mut value) = input {
        value += 1;
        total += value;
        input = if value >= 4 { None } else { Some(value) };
    }
    total
}

pub fn generic_mut<T: Copy + std::ops::Add<Output = T>>(input: Option<(T, T)>, one: T) -> Option<(T, T)> {
    if let Some((mut first, second)) = input {
        first = first + one;
        Some((first, second))
    } else {
        None
    }
}

pub fn caller(input: Option<(u8, u8)>) -> Option<(u8, u8)> {
    generic_mut::<u8>(input, 3)
}
'''

ORACLE_MAIN = r'''
fn show_owned(value: Option<Owned>) -> String {
    match value {
        Some(owned) => format!("{}:{}", owned.value, owned.extra.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")),
        None => "none".to_string(),
    }
}
fn make_owned(base: u64) -> Option<Owned> {
    Some(Owned { value: base, extra: vec![base + 40] })
}
fn show_pair(value: Option<(u8, u8)>) -> String {
    match value {
        Some((a, b)) => format!("{},{}", a, b),
        None => "none".to_string(),
    }
}
fn input_u8(value: Option<u8>) -> String {
    match value {
        Some(x) => format!("s{}", x),
        None => "n".to_string(),
    }
}
fn input_pair(value: Option<(u8, u8)>) -> String {
    match value {
        Some((a, b)) => format!("s{}_{}", a, b),
        None => "n".to_string(),
    }
}
fn main() {
    for base in [0u64, 7, 200] {
        for delta in [0u64, 5, 30] {
            println!("if {} {} {}", base, delta, show_owned(iflet_mut_owned(make_owned(base), delta)));
            println!("match {} {} {}", base, delta, show_owned(match_mut_owned(make_owned(base), delta)));
        }
    }
    println!("if none {}", show_owned(iflet_mut_owned(None, 9)));
    println!("match none {}", show_owned(match_mut_owned(None, 9)));
    for input in [None, Some(0u8), Some(20), Some(40)] {
        for add in [0u8, 3, 9] {
            println!("scalar {} {} {}", input_u8(input), add, scalar_match(input, add));
        }
    }
    for input in [None, Some(0u8), Some(2), Some(40)] {
        println!("while {} {}", input_u8(input), while_mut(input));
    }
    for input in [None, Some((1u8, 9)), Some((40, 2))] {
        println!("generic {} {}", input_pair(input), show_pair(generic_mut::<u8>(input, 3)));
        println!("caller {} {}", input_pair(input), show_pair(caller(input)));
    }
}
'''

NEGATIVE_SOURCE = r'''
pub fn mutable_guard(input: Option<u8>) -> u8 {
    match input {
        Some(mut value) if value > 3 => {
            value += 1;
            value
        }
        _ => 0,
    }
}

pub fn mutable_or(input: Option<(u8, u8)>) -> u8 {
    match input {
        Some((mut value, 0)) | Some((0, mut value)) => {
            value += 1;
            value
        }
        _ => 0,
    }
}

pub fn mutable_reference<'a>(input: Option<&'a mut u8>) -> u8 {
    if let Some(mut value) = input {
        *value += 1;
        *value
    } else {
        0
    }
}

pub struct MutInside<'a> {
    pub field: &'a mut u8,
}

pub fn nested_mutable_reference<'a>(input: Option<MutInside<'a>>) -> u8 {
    if let Some(mut value) = input {
        *value.field += 1;
        *value.field
    } else {
        0
    }
}
'''


def blood_owned_none():
    return "Option<Owned>.None"


def blood_owned_some(base):
    return f"Option<Owned>.Some(Owned {{ value: {base}u64, extra: [{base + 40}u64] }})"


def parse_owned(text):
    if text == "none":
        return blood_owned_none(), None
    value, extra = text.split(":", 1)
    return None, (int(value), [int(x) for x in extra.split(",") if x])


def owned_assert(function, base, delta, expected):
    _, parsed = parse_owned(expected)
    if parsed is None:
        return [f"    assert {function}({blood_owned_none()}, {delta}u64) == Option<Owned>.None"]
    value, extra = parsed
    extra_text = "[" + ",".join(f"{x}u64" for x in extra) + "]"
    local = f"out_{function}_{base}_{delta}"
    return [
        f"    let {local} = {function}({blood_owned_some(base)}, {delta}u64)",
        f"    let fields_{function}_{base}_{delta}: (u64, Vec<u64>) = match {local} {{ .Some(value) => (value.value, value.extra), .None => (0u64, []) }}",
        f"    assert fields_{function}_{base}_{delta}.0 == {value}u64",
        f"    assert fields_{function}_{base}_{delta}.1 == {extra_text}",
    ]


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class MutablePatternBindings(unittest.TestCase):
    def translate(self, source: Path, port: Path):
        translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        return json.loads((port / "translation.json").read_text())

    def test_by_value_mutable_pattern_bindings_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "patterns.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 42)

            port = root / "port"
            report = self.translate(source, port)
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ["iflet_mut_owned", "match_mut_owned", "scalar_match", "while_mut", "generic_mut", "caller"]:
                self.assertIsNone(todos[name], name)

            lines = ["namespace baport", "", 'test "mutable by-value pattern bindings" {']
            for row in rows:
                parts = row.split()
                tag = parts[0]
                if tag == "if" and len(parts) == 4:
                    base, delta, expected = int(parts[1]), int(parts[2]), parts[3]
                    lines.extend(owned_assert("iflet_mut_owned", base, delta, expected))
                elif tag == "match" and len(parts) == 4:
                    base, delta, expected = int(parts[1]), int(parts[2]), parts[3]
                    lines.extend(owned_assert("match_mut_owned", base, delta, expected))
                elif tag == "scalar":
                    input_text, add, expected = parts[1], int(parts[2]), int(parts[3])
                    argument = "Option<u8>.None" if input_text == "n" else f"Option<u8>.Some({input_text[1:]}u8)"
                    lines.append(f"    assert scalar_match({argument}, {add}u8) == {expected}u8")
                elif tag == "while":
                    input_text, expected = parts[1], int(parts[2])
                    argument = "Option<u8>.None" if input_text == "n" else f"Option<u8>.Some({input_text[1:]}u8)"
                    lines.append(f"    assert while_mut({argument}) == {expected}u8")
                elif tag in ("generic", "caller"):
                    input_text, expected = parts[1], parts[2]
                    if input_text == "n":
                        argument = "Option<(u8, u8)>.None"
                    else:
                        a, b = input_text[1:].split("_")
                        argument = f"Option<(u8, u8)>.Some(({a}u8, {b}u8))"
                    if expected == "none":
                        expectation = "Option<(u8, u8)>.None"
                    else:
                        a, b = expected.split(",")
                        expectation = f"Option<(u8, u8)>.Some(({a}u8, {b}u8))"
                    function = "generic_mut<u8>" if tag == "generic" else "caller"
                    arguments = f"{argument}, 3u8" if tag == "generic" else argument
                    lines.append(f"    assert {function}({arguments}) == {expectation}")
            lines.append("}")
            (port / "patterns_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "mutable by-value pattern bindings"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout + native.stderr)

    def test_unproven_mutable_pattern_contexts_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE_SOURCE)
            report = self.translate(source, root / "port")
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(todos["mutable_guard"], "mutable pattern guard")
            self.assertEqual(todos["mutable_or"], "mutable alternative pattern binding")
            self.assertEqual(todos["mutable_reference"], "mutable reference pattern")
            self.assertEqual(todos["nested_mutable_reference"], "mutable pattern data")


if __name__ == "__main__":
    unittest.main()
