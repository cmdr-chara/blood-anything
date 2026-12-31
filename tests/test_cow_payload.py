"""A lazy Cow projection is valid only for a single verified borrowed use."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed_cow import CLI, installed


SOURCE = """
use std::borrow::Cow;
#[derive(Clone)]
pub struct Payload { data: Vec<u8> }
pub enum Input { Data(Payload), Other(Payload) }
impl Input {
    fn view(&self) -> Option<&Payload> {
        match *self { Input::Data(ref p) => Some(p), _ => None }
    }
    fn checked(&self) -> Option<&Payload> {
        match *self { Input::Data(ref p) if !p.data.is_empty() => Some(p), _ => None }
    }
    fn convert(&self) -> Payload { Payload { data: vec![42] } }
}
impl Payload {
    fn update(&mut self, rhs: &Payload) -> Result<(), u32> {
        self.data.push(rhs.data[0]);
        if self.data.len() > 5 { return Err(4); }
        Ok(())
    }
}
fn lazy(input: &Input, get: impl FnOnce(&Input) -> Option<&Payload>,
    make: impl FnOnce(&Input) -> Payload) -> Cow<'_, Payload> {
    get(input).map(Cow::Borrowed).unwrap_or_else(|| Cow::Owned(make(input)))
}
fn eager(input: &Input, get: impl FnOnce(&Input) -> Option<&Payload>,
    make: impl FnOnce(&Input) -> Payload) -> Cow<'_, Payload> {
    get(input).map(Cow::Borrowed).unwrap_or(Cow::Owned(make(input)))
}
"""

DISPATCH = """
pub fn apply(dst: &mut Input, input: &Input) -> Result<(), u32> {
    match dst {
        Input::Data(x) => {
            let y = lazy(input, Input::view, Input::convert);
            x.update(&y)
        }
        Input::Other(x) => {
            let y = lazy(input, Input::view, Input::convert);
            x.update(&y)
        }
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CowPayload(unittest.TestCase):
    def test_only_a_proven_selector_can_be_fused(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe, port = root / "probe.rs", root / "port"
            probe.write_text(SOURCE + DISPATCH
                             + DISPATCH.replace("apply", "guarded").replace("Input::view", "Input::checked")
                             + DISPATCH.replace("apply", "early").replace("lazy(", "eager(")
                             + DISPATCH.replace("apply", "twice").replace("x.update(&y)", "x.update(&y)?; x.update(&y)"))
            subprocess.run([*CLI, probe, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            reasons = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(reasons["apply"])
            for name in ("early", "guarded", "twice"):
                self.assertIsNotNone(reasons[name], name)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            (port / "payload_test.blood").write_text("""
namespace baport

test "a failing update still writes the borrowed payload" {
    let dst = Input.Data { field0: Payload { data: [1, 2, 3, 4, 5] } }
    let input = Input.Data { field0: Payload { data: [17] } }
    let result = try apply(mut dst, input)
    assert result.is_err()
    let expected: Vec<u8> = [1, 2, 3, 4, 5, 17]
    assert match dst { .Data { field0: p } => p.data == expected, _ => false }
}

test "only a missing view invokes the owned conversion" {
    let dst = Input.Other { field0: Payload { data: [] } }
    let input = Input.Other { field0: Payload { data: [17] } }
    let result = try apply(mut dst, input)
    assert result.is_ok()
    let expected: Vec<u8> = [42]
    assert match dst { .Other { field0: p } => p.data == expected, _ => false }
}
""")
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "payload_test.blood"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=2 passed=2 failed=0", run.stdout)
