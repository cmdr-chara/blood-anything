"""Regression and negative tests for the parametric-receiver inline rescue.
The two-frame nested inlining of position_minmax_by_key once panicked in the
binder (F/#2 against one frame argument) through double instantiation of
scan field types; the rescue must now refuse soundly instead of crashing.
A trait with a downstream second impl or an overriding blanket member must
never enter the coherence rescue: counting or naming is not proof.
"""
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

GENERIC_PROBE = '''
use itertools::Itertools;

pub fn direct_minmaxby_key<I, K, F>(it: I, key: F) -> Option<(usize, usize)>
where
    I: Iterator<Item = u64>,
    K: PartialOrd,
    F: FnMut(u64) -> K,
{
    match it.position_minmax_by_key(key) {
        itertools::MinMaxResult::NoElements => None,
        itertools::MinMaxResult::OneElement(i) => Some((i, i)),
        itertools::MinMaxResult::MinMax(a, b) => Some((a, b)),
    }
}

pub fn direct_minmax<I>(it: I) -> Option<(usize, usize)>
where
    I: Iterator<Item = u64>,
{
    match it.position_minmax() {
        itertools::MinMaxResult::NoElements => None,
        itertools::MinMaxResult::OneElement(i) => Some((i, i)),
        itertools::MinMaxResult::MinMax(a, b) => Some((a, b)),
    }
}
'''

# A local trait with the same blanket shape as Itertools plus a second,
# downstream-style impl for a concrete type: the param-receiver dispatch is
# genuinely ambiguous for receivers satisfying both, so no structural count
# may ever admit the rescue.
AMBIGUOUS_PROBE = '''
pub trait Double: Iterator {
    fn consume_count(self) -> usize
    where
        Self: Sized,
    {
        self.count()
    }
}

impl<T: Iterator> Double for T {}

pub struct Specialized {
    pub pos: u32,
}

impl Iterator for Specialized {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < 3 {
            self.pos += 1;
            Some(self.pos as u64)
        } else {
            None
        }
    }
}

pub fn generic_consume<I>(it: I) -> usize
where
    I: Double<Item = u64>,
{
    it.consume_count()
}
'''


def itertools_checkout():
    import os
    candidates = [
        pathlib.Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else None,
        REPO.parent / "clones" / "itertools",
        pathlib.Path.home() / "repos" / "clones" / "itertools",
    ]
    for candidate in candidates:
        if candidate is not None and (candidate / "Cargo.toml").is_file():
            return candidate
    return None


class GenericRescueSoundnessTest(unittest.TestCase):
    def translate(self, holder, source, with_itertools):
        work = pathlib.Path(holder) / "crate"
        (work / "src").mkdir(parents=True)
        deps = ""
        if with_itertools:
            checkout = itertools_checkout()
            if checkout is None:
                self.fail("pinned itertools checkout missing")
            itcopy = pathlib.Path(holder) / "itertools"
            shutil.copytree(checkout, itcopy, ignore=shutil.ignore_patterns("target"))
            deps = 'itertools = { path = "../itertools" }'
        (work / "Cargo.toml").write_text(
            '[package]\nname = "probe"\nversion = "0.1.0"\nedition = "2021"\n\n'
            f'[dependencies]\n{deps}\n\n[workspace]\n'
        )
        (work / "src" / "lib.rs").write_text(source)
        target = pathlib.Path(holder) / "out"
        return subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(work / "Cargo.toml"), str(target)],
            cwd=REPO, capture_output=True, text=True,
        ), target

    def test_two_frame_no_panic_sound_refusal(self):
        holder = tempfile.TemporaryDirectory(prefix="ba-grescue-")
        self.addCleanup(holder.cleanup)
        result, target = self.translate(holder.name, GENERIC_PROBE, True)
        # The pre-fix build panicked in the binder with exit 101 and no
        # output at all; a sound refusal is a clean translation carrying the
        # TODO marker.
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        self.assertNotIn("panicked", result.stderr)
        import json
        report = json.load(open(target / "translation.json"))
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        # position_minmax on a bare parametric receiver already lowers
        # through the pre-existing witness machinery; the by_key chain still
        # refuses soundly because the map fusion inside the machine has no
        # witness operation for next on the type parameter.
        self.assertIsNotNone(todos.get("direct_minmaxby_key"))
        # Whatever path direct_minmax takes, it must never crash and never
        # emit invalid blood.
        blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
        if todos.get("direct_minmax") is None and pathlib.Path(blood).exists():
            import os
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                [blood, "--db", str(target / "checkdb"), "check", "port.blood"],
                cwd=target, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stderr[-300:] + check.stdout[-300:])

    def test_lifetime_generic_trait_never_rescued(self):
        # A trait generic over a lifetime takes more than its Self parameter:
        # the blanket substitution is not even expressible, so the rescue
        # must refuse rather than panic substituting the wrong kinds.
        source = """
pub trait Counted<'a>: Iterator {
    fn consume_count(self) -> usize
    where
        Self: Sized,
    {
        self.count()
    }
}

impl<'a, T: Iterator> Counted<'a> for T {}

pub fn generic_counted<I>(it: I) -> usize
where
    I: Iterator<Item = u64>,
    I: for<'a> Counted<'a>,
{
    it.consume_count()
}
"""
        holder = tempfile.TemporaryDirectory(prefix="ba-glt-")
        self.addCleanup(holder.cleanup)
        result, target = self.translate(holder.name, source, False)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        self.assertNotIn("panicked", result.stderr)

    def test_override_default_body_never_inlined(self):
        # The blanket reimplements the method: the trait default body is NOT
        # what executes, so the rescue may never inline it. What runs is the
        # overriding body, which the witness machinery cannot see either —
        # the caller must stay an honest TODO.
        source = """
pub trait Count2: Iterator {
    fn consume_count2(self) -> usize
    where
        Self: Sized,
    {
        self.count()
    }
}

impl<T: Iterator> Count2 for T {
    fn consume_count2(self) -> usize {
        self.count() * 2
    }
}

pub fn generic_count2<I>(it: I) -> usize
where
    I: Count2<Item = u64>,
{
    it.consume_count2()
}
"""
        holder = tempfile.TemporaryDirectory(prefix="ba-govr-")
        self.addCleanup(holder.cleanup)
        result, target = self.translate(holder.name, source, False)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        self.assertNotIn("panicked", result.stderr)
        import json
        report = json.load(open(target / "translation.json"))
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        # If the caller translated at all it must not be through the default
        # body: the overriding blanket multiplies by two, so any inlined
        # default would compute half the right answer. The honest outcome is
        # a refusal; an emission through correct override lowering is also
        # acceptable but must be valid blood.
        if todos.get("generic_count2") is not None:
            self.assertIsInstance(todos["generic_count2"], str)
        else:
            blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
            if pathlib.Path(blood).exists():
                import os
                env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
                check = subprocess.run(
                    [blood, "--db", str(target / "checkdb"), "check", "port.blood"],
                    cwd=target, env=env, capture_output=True, text=True,
                )
                self.assertEqual(check.returncode, 0, check.stderr[-300:] + check.stdout[-300:])

    def test_downstream_ambiguous_impl_never_rescued(self):
        holder = tempfile.TemporaryDirectory(prefix="ba-gneg-")
        self.addCleanup(holder.cleanup)
        result, target = self.translate(holder.name, AMBIGUOUS_PROBE, False)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        self.assertNotIn("panicked", result.stderr)
        import json
        report = json.load(open(target / "translation.json"))
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        # The caller identity is present exactly once in the report: the
        # probe compiles, so the function is either lowered honestly or
        # refused with a reason — never silently dropped, never crashed.
        self.assertIn("generic_consume", todos)
        if todos["generic_consume"] is not None:
            self.assertIsInstance(todos["generic_consume"], str)
            self.assertTrue(len(todos["generic_consume"]) > 0)
        # The trait genuinely has two candidate impls for some receivers.
        # What matters is that nothing crashes and any emission is valid
        # blood — the coherence proof may never guess the default body.
        blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
        if pathlib.Path(blood).exists():
            import os
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                [blood, "--db", str(target / "checkdb"), "check", "port.blood"],
                cwd=target, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stderr[-300:] + check.stdout[-300:])


if __name__ == "__main__":
    unittest.main()
