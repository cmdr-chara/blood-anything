import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
use std::path::{Path, PathBuf};

pub struct Cache { dir: PathBuf }
impl Cache {
    pub fn set(&mut self, dir: impl Into<PathBuf>) { self.dir = dir.into(); }
    pub fn path(&self) -> &Path { &self.dir }
}

pub fn replace(c: &mut Cache, dir: PathBuf) -> PathBuf {
    std::mem::replace(&mut c.dir, dir)
}
pub fn view(dir: &PathBuf) -> &Path { dir }
pub fn explicit(dir: &PathBuf) -> &Path { dir.as_path() }
pub fn duplicate(dir: &Path) -> PathBuf { Path::to_path_buf(dir) }
pub fn empty(calls: &mut u32) -> PathBuf { ({ *calls += 1; PathBuf::new })() }
#[cfg(unix)]
pub fn rooted<T>(dir: &Path, _: T) -> bool { dir.is_absolute() }
#[cfg(unix)]
pub fn rooted_wrapper(dir: &PathBuf) -> bool { rooted(dir, 0u8) }
#[cfg(unix)]
pub fn relative_path(dir: &PathBuf, calls: &mut u32) -> bool {
    ({ *calls += 1; Path::is_relative })({ *calls *= 2; dir })
}
pub fn optional(dir: &Option<PathBuf>) -> Option<&Path> { dir.as_deref() }
pub fn selected(dir: &PathBuf, calls: &mut u32) -> PathBuf {
    ({ *calls += 1; Path::to_path_buf })({ *calls *= 2; dir })
}
pub fn mutable(dir: &mut PathBuf) -> &mut Path { dir }
#[cfg(unix)]
pub fn lossy(dir: &Path) -> std::borrow::Cow<'_, str> { dir.to_string_lossy() }
#[cfg(unix)]
pub fn text(dir: &PathBuf) -> String { Path::to_string_lossy(dir).into_owned() }
#[cfg(unix)]
pub fn debug_path<T>(dir: &Path, _: T) -> String { format!("{dir:?}") }
#[cfg(unix)]
pub fn debug_buf(dir: &PathBuf) -> String {
    format!("{dir:?} {}", debug_path(dir, 0u8))
}
#[cfg(unix)]
pub fn debug_outer(dir: &PathBuf) -> String { debug_buf(dir) }
#[cfg(unix)]
use std::ffi::{OsStr, OsString};
#[cfg(unix)]
pub fn parse<S: AsRef<OsStr>>(s: S) -> Option<String> {
    Some(s.as_ref().to_str()?.to_ascii_lowercase())
}
#[cfg(unix)]
pub fn parse_text(s: &str) -> Option<String> { parse(s) }
#[cfg(unix)]
pub enum Source { Extension(OsString), Empty }
#[cfg(unix)]
pub fn read_source(source: &Source) -> Option<String> {
    match source {
        Source::Extension(ext) => parse(ext),
        Source::Empty => None,
    }
}
#[cfg(unix)]
pub fn read_outer(source: &Source) -> Option<String> { read_source(source) }
#[cfg(unix)]
pub fn parse_file(p: &Path) -> Option<String> { p.extension().and_then(parse) }
#[cfg(unix)]
pub fn owned_extension(p: &Path) -> Option<OsString> {
    p.extension().filter(|s| !s.is_empty()).map(|s| s.to_owned())
}
#[cfg(unix)]
pub struct WrappedOs(OsString);
#[cfg(unix)]
impl std::ops::Deref for WrappedOs {
    type Target = OsStr;
    fn deref(&self) -> &OsStr { panic!() }
}
#[cfg(unix)]
pub fn custom_empty(p: &WrappedOs) -> bool { p.is_empty() }
#[cfg(unix)]
pub fn parse_outer(p: &PathBuf) -> Option<String> { parse_file(p) }
#[cfg(unix)]
pub fn extension_bytes(p: &PathBuf) -> Option<PathBuf> {
    match p.extension() { Some(s) => Some(s.into()), None => None }
}
#[cfg(unix)]
impl AsRef<OsStr> for Custom { fn as_ref(&self) -> &OsStr { panic!() } }
#[cfg(unix)]
pub fn custom_os(s: &Custom) -> Option<String> { parse(s) }
pub fn join(dir: &Path) -> PathBuf { dir.join("x") }
pub fn joined(dir: &PathBuf, part: &Path) -> PathBuf { dir.join(part) }
pub fn relative(dir: &Path, part: &str) -> PathBuf { Path::join(dir, part) }
pub fn chain(dir: &Path, part: i32) -> PathBuf {
    dir.join("map").join(part.to_string()).join(format!("chunk_{part}.bin"))
}
pub struct Custom;
impl AsRef<Path> for Custom { fn as_ref(&self) -> &Path { panic!() } }
pub fn unproven(dir: &Path) -> PathBuf { dir.join(Custom) }
pub struct Wrapped(PathBuf);
impl std::ops::Deref for Wrapped {
    type Target = Path;
    fn deref(&self) -> &Path { self.0.as_path() }
}
pub fn custom(p: &Wrapped) -> &Path { p }
pub fn custom_copy(p: &Wrapped) -> PathBuf { p.to_path_buf() }
pub fn custom_root(p: &Wrapped) -> bool { p.is_absolute() }
"""

ORACLE = r"""
fn main() {
    let mut inputs: Vec<PathBuf> = vec!["".into(), "/".into(), "a//../b/".into(), "λ/猫".into(), "a\0b".into()];
    #[cfg(unix)] {
        use std::os::unix::ffi::OsStringExt;
        inputs.push(PathBuf::from(std::ffi::OsString::from_vec(vec![255, 47, 128])));
        inputs.push(PathBuf::from(std::ffi::OsString::from_vec(
            vec![0xf0, 0x9f, 0x80, 0x80, 0xed, 0xa0, 0x80, 0x61, 0xe2, 0x82]
        )));
        inputs.push("'\u{301}\"\\\t\n\r\u{7f}".into());
        for path in [".png", "file.", "a.b.c//./", "/a.JPG/..", ".x.ÉλA", "...", "a.b//."] {
            inputs.push(path.into());
        }
        for bytes in [vec![255, 46, 65], vec![65, 46, 255], vec![46, 46, 226, 130]] {
            inputs.push(PathBuf::from(std::ffi::OsString::from_vec(bytes)));
        }
    }
    inputs.push("�".into());
    for (i, p) in inputs.into_iter().enumerate() {
        let mut c = Cache { dir: "old".into() };
        println!("test \"snapshot {i}\" {{");
        println!("    let c = Cache {{ dir: Ext_std__path__PathBuf {{ encoded: [111, 108, 100] }} }}");
        println!("    let p = Ext_std__path__PathBuf {{ encoded: {:?} }}", p.as_os_str().as_encoded_bytes());
        c.set(p);
        println!("    Cache_set<Ext_std__path__PathBuf>(mut c, move p)");
        println!("    let before = Cache_path(c)");
        let before = c.path().to_owned();
        println!("    let calls: u32 = 0");
        println!("    let picked = selected(c.dir, mut calls)");
        let mut calls = 0;
        let picked = selected(&c.dir, &mut calls);
        println!("    assert calls == {calls}");
        let blank = empty(&mut calls);
        println!("    assert empty(mut calls).encoded.len() == {}",blank.as_os_str().len());
        println!("    assert calls == {calls}");
        println!("    let owned = duplicate(before)");
        let owned = duplicate(&before);
        println!("    let present: Option<Ext_std__path__PathBuf> = .Some(c.dir.clone())");
        println!("    let absent: Option<Ext_std__path__PathBuf> = .None");
        println!("    let shown = match optional(present) {{ .Some(v) => v, .None => {{ assert false }} }}");
        println!("    assert optional(absent).is_none() == {}", optional(&None).is_none());
        let present = Some(before.clone());
        let shown = optional(&present).unwrap();
        #[cfg(unix)]
        for (n, part) in ["", "foo//../bar", "/root", "a\\b", "λ/猫", "a\0b"].iter().enumerate() {
            let value = relative(&before, part);
            println!("    let result{n} = relative(before, {:?})", part);
            println!("    assert result{n}.encoded.len() == {}", value.as_os_str().len());
            for (j, byte) in value.as_os_str().as_encoded_bytes().iter().enumerate() {
                println!("    assert result{n}.encoded[{j}] == {byte}");
            }
        }
        #[cfg(unix)] {
            let decoded = lossy(&before);
            let escaped = debug_path(&before, 0u8);
            println!("    assert debug_path<u8>(before, 0u8) == \"{}\"", escaped.escape_unicode());
            println!("    assert debug_path__u8(before, 0u8) == \"{}\"", escaped.escape_unicode());
            println!("    assert debug_buf(c.dir) == \"{}\"", debug_buf(&before).escape_unicode());
            println!("    assert debug_outer(c.dir) == \"{}\"", debug_outer(&before).escape_unicode());
            let check = |call: &str, value: Option<String>| {
                match value {
                    Some(s) => println!("    assert match {call} {{ .Some(v) => v == \"{}\", .None => false }}", s.escape_unicode()),
                    None => println!("    assert {call}.is_none()"),
                }
            };
            check("parse_file(before)", parse_file(&before));
            check("parse_outer(c.dir)", parse_outer(&before));
            if let Some(ext) = owned_extension(&before) {
                let bytes = ext.as_encoded_bytes();
                println!("    let name = match owned_extension(before) {{ .Some(v) => v, .None => {{ assert false }} }}");
                println!("    assert name.encoded == {bytes:?}");
            } else {
                println!("    assert owned_extension(before).is_none()");
            }
            if let Some(ext) = before.extension() {
                let bytes = ext.as_encoded_bytes();
                println!("    let os = Ext_std__ffi__OsStr {{ encoded: {bytes:?} }}");
                check("parse___std__ffi__OsStr(os)", parse(ext));
                check("parse<Ext_std__ffi__OsStr>(move os)", parse(ext));
                let owned = ext.to_os_string();
                let source = Source::Extension(owned.clone());
                println!("    let raw = Ext_std__ffi__OsString {{ encoded: {bytes:?} }}");
                println!("    let source = Source.Extension {{ field0: raw.clone() }}");
                check("read_source(source)", read_source(&source));
                check("read_outer(source)", read_outer(&source));
                check("parse___std__ffi__OsString(raw)", parse(&owned));
                check("parse<Ext_std__ffi__OsString>(move raw)", parse(&owned));
                if let Some(text) = ext.to_str() {
                    for f in ["parse_text", "parse___str"] {
                        check(&format!("{f}(\"{}\")", text.escape_unicode()), parse_text(text));
                    }
                }
                println!("    let leaf = match extension_bytes(c.dir) {{ .Some(v) => v, .None => {{ assert false }} }}");
                println!("    assert leaf.encoded.len() == {}", bytes.len());
                for (j, byte) in bytes.iter().enumerate() {
                    println!("    assert leaf.encoded[{j}] == {byte}");
                }
            } else {
                println!("    assert extension_bytes(c.dir).is_none()");
            }
            let absolute = rooted_wrapper(&before);
            println!("    assert rooted<u8>(before, 0u8) == {absolute}");
            println!("    assert rooted__u8(before, 0u8) == {absolute}");
            println!("    assert rooted_wrapper(c.dir) == {absolute}");
            println!("    assert relative_path(c.dir, mut calls) == {}",relative_path(&before,&mut calls));
            println!("    assert calls == {calls}");
            let borrowed = matches!(decoded, std::borrow::Cow::Borrowed(_));
            println!("    let decoded = lossy(before)");
            println!("    assert baCowStrIsBorrowed(decoded) == {borrowed}");
            println!("    assert baCowStrRead(decoded) == \"{}\"", decoded.escape_unicode());
            println!("    assert text(c.dir) == \"{}\"", text(&before).escape_unicode());
            let path = chain(&before, -17);
            println!("    let chained = chain(before, -17)");
            println!("    assert chained.encoded.len() == {}", path.as_os_str().len());
            for (j, byte) in path.as_os_str().as_encoded_bytes().iter().enumerate() {
                println!("    assert chained.encoded[{j}] == {byte}");
            }
            let value = joined(&before, &before);
            println!("    let result = joined(c.dir, before)");
            println!("    assert result.encoded.len() == {}", value.as_os_str().len());
            for (j, byte) in value.as_os_str().as_encoded_bytes().iter().enumerate() {
                println!("    assert result.encoded[{j}] == {byte}");
            }
        }
        let old = replace(&mut c, "new".into());
        println!("    let old = replace(mut c, Ext_std__path__PathBuf {{ encoded: [110, 101, 119] }})");
        println!("    let after = Cache_path(c)");
        for (var, path) in [("before", before.as_path()), ("view(old)", view(&old)),
                            ("explicit(old)", explicit(&old)), ("owned", &owned), ("shown", shown),
                            ("picked", &picked), ("after", c.path())] {
            let bytes = path.as_os_str().as_encoded_bytes();
            println!("    assert {var}.encoded.len() == {}", bytes.len());
            for (j, byte) in bytes.iter().enumerate() {
                println!("    assert {var}.encoded[{j}] == {byte}");
            }
        }
        println!("}}");
    }
}
"""

IMPL = """namespace baport
impl BaTrait_std_convert_Into<Ext_std__path__PathBuf> for Ext_std__path__PathBuf {
    fn into_T(move arg0: Self) -> Ext_std__path__PathBuf { move arg0 }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PathSnapshots(unittest.TestCase):
    def test_generic_setter_and_shared_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "paths.rs"
            source.write_text(SOURCE)
            port = Path(tmp) / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("mutable", "unproven", "custom", "custom_copy", "custom_root"):
                self.assertTrue(todos[name], name)
            for name in ("join", "joined", "relative"):
                self.assertEqual(todos[name], None if os.name == "posix" else "join receiver", name)
            self.assertEqual(todos["custom"], "custom Path coercion")
            if os.name == "posix":
                self.assertTrue(todos["custom_os"])
                self.assertTrue(todos["custom_empty"])
                self.assertIsNone(todos["owned_extension"])
            source.write_text(SOURCE + ORACLE)
            exe = Path(tmp) / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                            source, "-o", exe], check=True)
            cases = subprocess.check_output([exe], text=True)
            witness = """
impl BaTrait_std_convert_AsRef for Ext_std__ffi__OsStr {
    fn as_ref_std__ffi__OsStr(arg0: Self) -> Ext_std__ffi__OsStr {
        Ext_std__ffi__OsStr { encoded: arg0.encoded.clone() }
    }
}
impl BaTrait_std_convert_AsRef for Ext_std__ffi__OsString {
    fn as_ref_std__ffi__OsStr(arg0: Self) -> Ext_std__ffi__OsStr {
        Ext_std__ffi__OsStr { encoded: arg0.encoded.clone() }
    }
}
""" if os.name == "posix" else ""
            (port / "paths_test.blood").write_text(IMPL + witness + cases)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)
