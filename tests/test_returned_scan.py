"""Returned enumerate().scan() cursors keep their lazy, non-fused state."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
pub fn smooth(
    feed: impl Iterator<Item = f64>, span: usize,
) -> Result<impl Iterator<Item = f64>, &'static str> {
    if span == 0 { return Err("invalid span"); }
    let factor = 2.0 / (1.0 + span as f64);
    let cursor = feed.enumerate().scan(0.0, move |acc, (i, sample)| {
        *acc = if i <= span {
            if i == 0 { sample } else { f64::midpoint(*acc, sample) }
        } else {
            factor * sample + (1.0 - factor) * *acc
        };
        Some(*acc)
    });
    Ok(cursor)
}

pub fn gaps<I: Iterator<Item = f64>>(
    input: I, first: f64,
) -> Result<impl Iterator<Item = f64>, &'static str> {
    Ok(input.enumerate().scan(first, |sum, (index, item)| {
        *sum += item;
        if index == 1 { None } else { Some(*sum + index as f64) }
    }))
}

pub fn writes_capture(
    input: impl Iterator<Item = f64>, mut extra: f64,
) -> Result<impl Iterator<Item = f64>, &'static str> {
    Ok(input.enumerate().scan(0.0, move |sum, (_, item)| {
        extra += 1.0;
        *sum += item;
        Some(*sum + extra)
    }))
}

pub fn borrows<'a>(
    input: impl Iterator<Item = f64> + 'a, out: &'a mut f64,
) -> Result<impl Iterator<Item = f64> + 'a, &'static str> {
    Ok(input.enumerate().scan(0.0, move |sum, (_, item)| {
        *out = item;
        Some(*sum)
    }))
}

pub fn observes_cell(
    input: impl Iterator<Item = f64>, flag: std::rc::Rc<std::cell::Cell<f64>>,
) -> Result<impl Iterator<Item = f64>, &'static str> {
    Ok(input.enumerate().scan(0.0, move |_, (_, x)| Some(x + flag.get())))
}
"""


ORACLE = r"""
fn expected(name: &str, values: &[Option<f64>], mut cursor: impl Iterator<Item = f64>) {
    for index in 0..values.len() + 2 {
        let next = cursor.next();
        let poll = format!("baScanNext_{name}<Feed>(mut stream)");
        match next {
            Some(x) => println!("    assert match {poll} {{ .Some(x) => x.to_bits() == {}u64, .None => false }}", x.to_bits()),
            None => println!("    assert {poll} is .None"),
        }
        println!("    assert stream.cursor.iter.at == {}u64", index + 1);
    }
}
fn main() {
    println!("namespace baport");
    for (n, values) in [
        vec![],
        vec![Some(-0.0)],
        vec![Some(1.0), Some(2.0), Some(3.0), Some(9.0), Some(-7.0)],
        vec![Some(2.0), None, Some(5.0), Some(3.0), Some(8.2), Some(6.0), Some(9.0)],
        vec![Some(f64::from_bits(0x7fe0_0000_0000_0000)); 2],
        vec![Some(f64::MAX), Some(f64::MAX), Some(-f64::MAX), Some(0.0)],
    ].into_iter().enumerate() {
        let data = values.iter().map(|value| match value {
            Some(x) => format!(".Some(f64.from_bits({}u64))", x.to_bits()),
            None => ".None".to_owned(),
        }).collect::<Vec<_>>().join(", ");
        for span in [0, 1, 3, 10] {
            println!("test \"scan {n} span {span}\" {{");
            println!("    let source = Feed {{ data: [{data}], at: 0 }}");
            let input = values.iter().copied().flatten();
            let call = format!("try smooth<Feed>(move source, {span}u64)");
            if span == 0 {
                let err = smooth(input, span).err().unwrap();
                println!("    assert match ({call}) {{ .Err(e) => e.value == {err:?}, .Ok(_) => false }}");
            } else {
                println!("    let stream = match ({call}) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}");
                println!("    assert stream.cursor.iter.at == 0u64");
                let mut src = values.iter().copied();
                expected("smooth", &values, smooth(std::iter::from_fn(|| src.next().flatten()), span).unwrap());
            }
            println!("}}");
        }
        println!("test \"scan gaps {n}\" {{");
        println!("    let source = Feed {{ data: [{data}], at: 0 }}");
        println!("    let stream = match (try gaps<Feed>(move source, 5.0)) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}");
        let mut src = values.iter().copied();
        expected("gaps", &values, gaps(std::iter::from_fn(|| src.next().flatten()), 5.0).unwrap());
        println!("}}");
    }
}
"""


HOST = """
struct Feed { data: Vec<Option<f64>>, at: u64 }

impl BaTrait_std_iter_Iterator<f64> for Feed {}
impl BaScanInput<f64> for Feed {
    fn next(mut feed: Self) -> Option<f64> {
        let before = feed.at
        feed.at += 1
        if before < feed.data.len() { feed.data[before] } else { .None }
    }
    fn enumerate(move feed: Self) -> Ext_std__iter__Enumerate<Self> {
        Ext_std__iter__Enumerate<Self> { iter: move feed, count: 0u64 }
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ReturnedScan(unittest.TestCase):
    def test_returned_cursor(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            source = root / "scan.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            rows = json.loads((port / "translation.json").read_text())["functions"]
            self.assertEqual({row["name"] for row in rows if not row["todo"]}, {"smooth", "gaps"}, rows)
            runner = root / "runner.rs"
            runner.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", runner, "-o", binary], check=True)
            (port / "scan_test.blood").write_text(subprocess.check_output([binary], text=True) + HOST)
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, text=True,
            )
            self.assertIn("picked=30 executed=30 passed=30 failed=0 skipped=0 refused=0", result)
