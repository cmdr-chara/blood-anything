"""Exercise the builder boundary and local result conversion on the pinned regex crate."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_regex_builder_port import PATTERNS
from test_typed import CLI, TOOLCHAIN, installed


ORACLE = '''
fn main() {
    macro_rules! probe {
        ($module:path) => {{
            use $module as re;
            for p in ["é", "("] {
                for result in [
                    re::Regex::new(p),
                    p.parse(),
                    re::Regex::try_from(p),
                    re::Regex::try_from(p.to_owned()),
                    re::RegexBuilder::new(p).build(),
                ] {
                    match result {
                        Ok(r) => println!("ok {:?}", r.as_str()),
                        Err(e) => println!("err {:?}", e.to_string()),
                    }
                }
            }
            let mut builder = re::RegexBuilder::new("é+");
            builder.case_insensitive(true).size_limit(1);
            let Err(regex::Error::CompiledTooBig(limit)) = builder.build() else { panic!() };
            println!("limit {limit}");
            for pats in [&["é", "b", "é"][..], &["é", "("], &[]] {
                for result in [re::RegexSet::new(pats), re::RegexSetBuilder::new(pats).build()] {
                    match result {
                        Ok(r) => println!("many {:?}", r.patterns()),
                        Err(e) => println!("err {:?}", e.to_string()),
                    }
                }
            }
            for set in [re::RegexSet::empty(), re::RegexSet::default()] {
                println!("many {:?}", set.patterns());
            }
        }};
    }
    probe!(regex);
    probe!(regex::bytes);
}
'''


def cases(module):
    single = f"regex__{module}__Regex"
    builder = f"builders__{module}__RegexBuilder"
    sets = f"regexset__{module}__RegexSet"
    set_builder = f"builders__{module}__RegexSetBuilder"
    for pattern in ("é", "("):
        for method in ("new", "from_str", "try_from", "try_from_2"):
            yield "One", "", f'{single}_{method}("{pattern}")'
        yield "One", "", f'{builder}_build({builder}_new("{pattern}"))'
    yield "One", f"""let b = {builder}_new("é+")
    let insensitive = {builder}_case_insensitive(mut b, true)
    let tiny = {builder}_size_limit(mut b, 1)""", f"{builder}_build(b)"
    for values in ('["é", "b", "é"]', '["é", "("]', "[]"):
        args = f"<PatternStream, Patterns, str>(Patterns {{ values: {values} }})"
        yield "Many", "", f"{sets}_new{args}"
        yield "Many", "", f"{set_builder}_build({set_builder}_new{args})"
    for method in ("empty", "default"):
        yield "Many", "", f"{sets}_{method}()"


def render(module, rows):
    utf8 = str(module == "string").lower()
    for index, ((layer, setup, call), row) in enumerate(zip(cases(module), rows, strict=True)):
        tag, value = row.split(" ", 1)
        if tag in ("ok", "many"):
            count = 1 if tag == "ok" else len(json.loads(value))
            checks = [f"r.meta.imp.info.field0.config.utf8_empty == Option<bool>.Some({utf8})",
                      f"r.meta.imp.info.field0.props.len() == {count}"]
            if tag == "ok":
                checks.append(f"r.pattern == {value}")
            else:
                checks.append(f"r.patterns.len() == {count}")
                for i, pattern in enumerate(json.loads(value)):
                    checks.append(f'r.patterns[{i}] == "{pattern}"')
            check = " && ".join(checks)
            if call.endswith("()"):
                check = check.replace("r.", "answer.")
            else:
                check = f"match answer {{ .Ok(r) => {check}, _ => false }}"
        else:
            variant = {"err": "Syntax", "limit": "CompiledTooBig"}[tag]
            check = f"""match answer {{
                .Err(e) => match e.value {{ .{variant} {{ field0: x }} => x == {value}, _ => false }},
                _ => false
            }}"""
        action = call if call.endswith("()") else f"try {call}"
        yield f"""
test "build {module} {index}" {{
    {setup}
    let answer = provide {{ {layer}, SyntaxDisplay, MetaDisplay }} {{ {action} }}
    assert {check}
}}
"""


def program(rows):
    assert len(rows) == 38
    yield "namespace baport"
    yield PATTERNS
    for name in ("regex_error.blood", "regex_build.blood"):
        yield Path(__file__).with_name(name).read_text()
    yield from render("string", rows[:19])
    yield from render("bytes", rows[19:])


@unittest.skipUnless(installed() and os.environ.get("BA_REGEX_SOURCE"), "requires pinned regex")
class RegexBuild(unittest.TestCase):
    def test_constructors(self):
        source = Path(os.environ["BA_REGEX_SOURCE"]).resolve()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text(
                '[package]\nname="build_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nregex={{path={json.dumps(str(source))}}}\n'
            )
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            rows = subprocess.check_output(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True
            ).splitlines()
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            (port / "build_test.blood").write_text("\n".join(program(rows)))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native", "build_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=39 passed=39 failed=0 skipped=0 refused=0", result.stdout)
