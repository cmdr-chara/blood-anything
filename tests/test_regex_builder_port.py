"""Set BA_REGEX_SOURCE to the pinned rust-lang/regex checkout for this integration test."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed


ORACLE = r'''
fn main() {
    macro_rules! check {
        ($builder:expr) => {{
            let mut builder = $builder;
            builder.line_terminator(59).size_limit(145623).dfa_size_limit(94015);
            let st = format!("{:?}", builder);
            assert!(st.contains("line_terminator: Some(59)"));
            assert!(st.contains("line_terminator: 59"));
            assert!(st.contains("nfa_size_limit: Some(Some(145623))"));
            assert!(st.contains("hybrid_cache_capacity: Some(94015)"));
            assert!(st.contains("pre: None"));
            builder.size_limit(234567);
            let st = format!("{:?}", builder);
            assert!(st.contains("nfa_size_limit: Some(Some(234567))"));
            assert!(st.contains("hybrid_cache_capacity: Some(94015)"));
            assert!(st.contains("pats: [\"a\"]"));
        }};
    }
    check!(regex::RegexBuilder::new("a"));
    check!(regex::RegexSetBuilder::new(["a"]));
    check!(regex::bytes::RegexBuilder::new("a"));
    check!(regex::bytes::RegexSetBuilder::new(["a"]));
}
'''


def builder_tests():
    for module, suffix in (("string", ""), ("bytes", "_2")):
        for name in ("RegexBuilder", "RegexSetBuilder"):
            prefix = f"builders__{module}__{name}"
            yield f'''
test "{prefix}" {{
    let holder = {name}{suffix}View {{ builder: builders__Builder_default() }}
    holder.builder.pats.push("a")
    let b = {prefix}_line_terminator(mut holder, 59)
    let s = {prefix}_size_limit(mut holder, 145623)
    let d = {prefix}_dfa_size_limit(mut holder, 94015)
    assert b[0].builder.syntaxc.line_terminator == 59
    assert s[0].builder.metac.nfa_size_limit == Option<Option<u64> >.Some(Option<u64>.Some(145623))
    assert d[0].builder.metac.hybrid_cache_capacity == Option<u64>.Some(94015)
    assert holder.builder.metac.line_terminator == Option<u8>.Some(59)
    assert holder.builder.metac.nfa_size_limit == Option<Option<u64> >.Some(Option<u64>.Some(145623))
    assert holder.builder.metac.hybrid_cache_capacity == Option<u64>.Some(94015)
    let second = {prefix}_size_limit(mut holder, 234567)
    assert holder.builder.metac.nfa_size_limit == Option<Option<u64> >.Some(Option<u64>.Some(234567))
    assert holder.builder.metac.hybrid_cache_capacity == Option<u64>.Some(94015)
    assert holder.builder.pats[0] == "a"
}}
'''


@unittest.skipUnless(os.getenv("BA_REGEX_SOURCE") and installed(), "requires pinned regex and Blood")
class RegexBuilderPort(unittest.TestCase):
    def test_builders(self):
        source = Path(os.environ["BA_REGEX_SOURCE"]).resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())["rust-lang/regex"]
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pinned)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text(
                '[package]\nname="builder_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nregex={{path={json.dumps(str(source))}}}\n'
            )
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            subprocess.run(["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, check=True)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            with (port / "port.blood").open("a") as output:
                output.writelines(builder_tests())
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors"], cwd=port, env=env, text=True,
            )
            self.assertTrue(json.loads(check)["ok"])
            result = subprocess.check_output(
                ["blood", "test", "--engine", "native", "port.blood"], cwd=port, env=env, text=True,
            )
            self.assertIn("executed=4 passed=4", result)
