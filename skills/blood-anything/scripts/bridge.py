"""Generate one self-contained Blood C ABI package and typed host bindings."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from ba import package_manifest
from hosts import extra
from managed_hosts import managed

NUM = {
    f"{kind}{bits}": f"c_{sign}int{bits}"
    for kind, sign in (("i", ""), ("u", "u"))
    for bits in (8, 16, 32, 64)
}
NUM.update(f32="c_float", f64="c_double")
SLICES = {"[u8]": "&[u8]", "mut [u8]": "&mut [u8]"}
ID = r"[a-z][a-z0-9_]*"
# Match only a small, explicit public surface. Never infer ABI from function bodies.
HEAD = re.compile(r"(?m)^[ \t]*pub\s+fn\s+(" + ID + r")\s*\(([^()]*)\)\s*->\s*(" + ID + r")(?:\s+needs\s*\{[^}]*\})?\s*\{")


def signatures(text, rust):
    text = re.sub(r"//[^\n]*", "", text)
    if "/*" in text or re.search(
        r"(?m)^\s*(?:#\[|@export|@c_fn|pub\s+(?:async|unsafe|extern|const)\s+fn)", text
    ):
        raise ValueError(
            "use a plain interface file without attributes, block comments or special functions"
        )
    functions = {}
    for match in HEAD.finditer(text):
        name, params, result = match.groups()
        if result not in NUM or name in functions or name.startswith("ba_"):
            raise ValueError(f"{name}: unsupported return type, duplicate or reserved name")
        args = {}
        for param in params.strip().removesuffix(",").split(",") if params.strip() else ():
            field, sep, ty = param.strip().partition(":")
            field = field.strip()
            mutable = field.startswith("mut ")
            if mutable:
                field = field[4:].strip()
            ty = " ".join(ty.split())
            if not sep or not re.fullmatch(ID, field) or field in args:
                raise ValueError(f"{name}: invalid or repeated argument")
            if rust:
                ty = {v: k for k, v in SLICES.items()}.get(ty, ty if ty in NUM else "")
            elif mutable:
                ty = "mut " + ty
            if ty not in NUM and ty not in SLICES:
                raise ValueError(f"{name}.{field}: unsupported type")
            args[field] = ty
        head = match.string[match.start():match.end()]
        if re.search(r"needs\s*\{", head):
            # Keep the key absent when there is no needs clause so a reparsed
            # signature compares equal to interfaces built by other frontends.
            functions[name] = {"args": args, "result": result, "needs": True}
        else:
            functions[name] = {"args": args, "result": result}
    if not functions or len(functions) != len(re.findall(r"(?m)^\s*pub\s+fn\b", text)):
        raise ValueError("expected plain pub fn name(args) -> scalar { ... } definitions")
    return functions


def declaration(name, fn, export=False):
    args = []
    calls = []
    for i, (arg, ty) in enumerate(fn["args"].items()):
        v = f"x{i}" if export else arg
        prefix = "mut " if ty == "mut [u8]" else ""
        args.append(f"{prefix}{v}: {ty.removeprefix('mut ')}")
        calls.append(prefix + v)
    symbol = "ba_" + name if export else name
    body = f"{name}({', '.join(calls)})" if export else "TODO_IMPLEMENT_PORT"
    if export and fn.get("needs"):
        # Extern services are capability tokens: a needs-free export wires
        # them at its own boundary, exactly like a local-ffi main.
        body = "provide { BaFfi } {\n        " + body + "\n    }"
    attr = f'@export("{symbol}")\n' if export else ""
    return f"{attr}pub fn {symbol}({', '.join(args)}) -> {fn['result']} {{\n    {body}\n}}\n"


RUST = """// Generated for a single Blood runtime linked into this process.
#[cfg_attr(not(windows), link(name = "ba_bridge", kind = "static"))]
#[cfg_attr(windows, link(name = "ba_bridge", kind = "dylib"))]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
"""
PYTHON = '''"""Generated bindings. Pass an absolute path to the matching Blood shared library."""
import ctypes as c
from pathlib import Path


def _scalar(typ, value):
    if typ not in (c.c_float, c.c_double):
        if not isinstance(value, int) or typ(value).value != value:
            raise ValueError("integer outside ABI range")
    return typ(value)


def _bytes(value, mutable):
    if not isinstance(value, (bytes, bytearray)) or (mutable and not isinstance(value, bytearray)):
        raise TypeError("expected bytearray for mutable buffers, bytes or bytearray otherwise")
    array = c.c_uint8 * len(value)
    return (array.from_buffer(value) if mutable else array.from_buffer_copy(value), len(value))


class Bridge:
    def __init__(self, path):
        self.lib = c.CDLL(str(Path(path).resolve(strict=True)))
        self.lib.blood_thread_enter.argtypes = []
        self.lib.blood_thread_enter.restype = c.c_int32
        self.lib.blood_thread_leave.argtypes = []
        self.lib.blood_thread_leave.restype = None
        self.lib.blood_last_trap_code.argtypes = []
        self.lib.blood_last_trap_code.restype = c.c_int32
'''


def batches(functions):
    return {
        k: (next(iter(f["args"].values())), f["result"])
        for k, f in functions.items()
        if len(f["args"]) == 1
        and next(iter(f["args"].values())) in NUM
        and k + "_batch" not in functions
    }


def batch_export(k, t, r):
    return f"""
@export("ba_{k}_batch")
pub fn ba_{k}_batch(src: [{t}], mut dst: [{r}]) -> u64 {{
    if src.len != dst.len {{ return 0u64 }}
    for i in 0u64..src.len {{ dst[i] = {k}(src[i]) }}
    src.len
}}
"""


def bindings(functions, batch=False):
    rs, py = RUST, PYTHON
    wrappers = []
    methods = []
    if batch:
        for k, (t, r) in batches(functions).items():
            rs += (
                f"    fn ba_{k}_batch(src: *const {t}, n: usize, dst: *mut {r}, m: usize) -> u64;\n"
            )
            wrappers.append(f"""
pub fn {k}_batch(src: &[{t}], dst: &mut [{r}]) -> Result<(), i32> {{
    if src.len()!=dst.len() {{ return Err(-1); }}
    if src.is_empty() {{ return Ok(()); }}
    // SAFETY: slices are disjoint, aligned and borrowed through this call.
    unsafe {{
        let status=blood_thread_enter();
        if status!=0 {{ return Err(status); }}
        let n=ba_{k}_batch(src.as_ptr(),src.len(),dst.as_mut_ptr(),dst.len());
        let trap=blood_last_trap_code();
        blood_thread_leave();
        if trap!=0 {{ Err(trap) }} else if n!=src.len() as u64 {{ Err(-1) }} else {{ Ok(()) }}
    }}
}}
""")
    for name, fn in functions.items():
        ret = fn["result"]
        raw, public, call, ptypes, pargs, pcall, mutable = ([] for _ in range(7))
        for i, ty in enumerate(fn["args"].values()):
            v = f"x{i}"
            public.append(f"{v}: {SLICES.get(ty, ty)}")
            pargs.append(v)
            if ty in SLICES:
                mut = ty.startswith("mut")
                if mut:
                    mutable.append(v)
                raw.extend([f"{v}: *{'mut' if mut else 'const'} u8", f"{v}_len: usize"])
                call.extend([v + (".as_mut_ptr()" if mut else ".as_ptr()"), v + ".len()"])
                ptypes.extend(["c.POINTER(c.c_uint8)", "c.c_size_t"])
                pcall.append(f"*_bytes({v}, {mut})")
            else:
                raw.append(f"{v}: {ty}")
                call.append(v)
                ptypes.append("c." + NUM[ty])
                pcall.append(f"_scalar(c.{NUM[ty]}, {v})")
        rs += f"    fn ba_{name}({', '.join(raw)}) -> {ret};\n"
        wrappers.append(f"""
pub fn {name}({", ".join(public)}) -> Result<{ret}, i32> {{
    // SAFETY: slices live through the synchronous call. The Blood export
    // borrows them only for this call and accepts disjoint mutable regions.
    unsafe {{
        let status = blood_thread_enter();
        if status != 0 {{ return Err(status); }}
        let value = ba_{name}({", ".join(call)});
        let trap = blood_last_trap_code();
        blood_thread_leave();
        if trap == 0 {{ Ok(value) }} else {{ Err(trap) }}
    }}
}}
""")
        py += f"        self.lib.ba_{name}.argtypes = [{', '.join(ptypes)}]\n"
        py += f"        self.lib.ba_{name}.restype = c.{NUM[ret]}\n"
        check = ""
        if len(mutable) > 1:
            check = f"""        if len({{{", ".join("id(" + v + ")" for v in mutable)}}}) != {len(mutable)}:
            raise ValueError("mutable buffers must be distinct")
"""
        methods.append(f"""
    def {name}({", ".join(["self"] + pargs)}):
{check}        if self.lib.blood_thread_enter() != 0:
            raise RuntimeError("Blood thread entry failed")
        try:
            value = self.lib.ba_{name}({", ".join(pcall)})
            trap = self.lib.blood_last_trap_code()
            if trap:
                raise RuntimeError(f"Blood trap {{trap}}")
            return value
        finally:
            self.lib.blood_thread_leave()
""")
    return rs + "}\n" + "".join(wrappers), py + "".join(methods)


def host_files(functions, batch, include_managed):
    rs, py = bindings(functions, batch)
    files = {"bindings.rs": rs, "bindings.py": py, **extra(functions)}
    if include_managed:
        files.update(managed(functions))
    return files


def generate(source, target, *, interface=None, batch=False):
    if source.suffix not in (".rs", ".blood"):
        raise ValueError("expected a .rs or .blood source")
    rust = source.suffix == ".rs"
    text = source.read_text(encoding="utf-8")
    functions = interface if interface is not None else signatures(text, rust)
    if set(functions) & {
        "lib",
        "blood_thread_enter",
        "blood_thread_leave",
        "blood_last_trap_code",
    }:
        raise ValueError("reserved host binding name")
    if rust:
        implementation = "namespace baport\n\n" + "\n".join(
            declaration(k, v) for k, v in functions.items()
        )
    else:
        namespaces = re.findall(r"(?m)^\s*namespace\s+([a-zA-Z0-9_.]+)\s*$", text)
        if len(namespaces) != 1 or not re.fullmatch(ID, namespaces[0]):
            raise ValueError("expected one simple Blood namespace")
        implementation = text
    namespace = "baport" if rust else namespaces[0]
    bulk = batches(functions) if batch else {}
    symbols = json.dumps(["ba_" + k for k in functions] + ["ba_" + k + "_batch" for k in bulk])
    manifest = package_manifest(namespace, f"    ffi: .Some {{ value: Ffi {{ symbols: {symbols} }} }}\n")
    exports = f"namespace {namespace}\n\n" + "\n".join(
        declaration(k, v, True) for k, v in functions.items()
    )
    exports += "".join(batch_export(k, *types) for k, types in bulk.items())
    info = {
        "namespace": namespace,
        "batch": list(bulk),
        "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
        "functions": functions,
        "origin": source.name,
        "managed": True,
    }
    files = {
        "package.blood": manifest,
        "port.blood": implementation,
        "exports.blood": exports,
        "bridge.json": json.dumps(info, indent=2) + "\n",
    }
    files.update(host_files(functions, batch, True))
    target.mkdir()
    for path, data in files.items():
        (target / path).parent.mkdir(exist_ok=True)
        (target / path).write_text(data, encoding="utf-8")
    return {"symbols": list(functions), "needs_port": rust, "directory": str(target)}


def check_header(header, functions, batch=False):
    """Check the ABI emitted by the compiler, including slice lengths."""

    def ctype(t):
        if t in ("f32", "f64"):
            return {"f32": "float", "f64": "double"}[t]
        return ("u" if t.startswith("u") else "") + "int" + t[1:] + "_t"

    actual = {"".join(line.split()) for line in header.splitlines() if line.startswith("extern ")}
    required = [
        "extern int32_t blood_thread_enter(void);",
        "extern void blood_thread_leave(void);",
        "extern int32_t blood_last_trap_code(void);",
    ]
    for name, fn in functions.items():
        fields = []
        for i, t in enumerate(fn["args"].values()):
            if t in SLICES:
                prefix = "const " if t == "[u8]" else ""
                fields.extend([f"{prefix}uint8_t *x{i}_ptr", f"size_t x{i}_len"])
            else:
                fields.append(f"{ctype(t)} x{i}")
        params = ", ".join(fields) or "void"
        required.append(f"extern {ctype(fn['result'])} ba_{name}({params});")
    if batch:
        for k, (t, r) in batches(functions).items():
            required.append(
                f"extern uint64_t ba_{k}_batch(const {ctype(t)} *src_ptr, size_t src_len, {ctype(r)} *dst_ptr, size_t dst_len);"
            )
    for decl in required:
        if "".join(decl.split()) not in actual:
            raise ValueError(f"ABI mismatch in compiler header: expected {decl}")


def checked_interface(target):
    info = json.loads((target / "bridge.json").read_text())
    namespace = info["namespace"]
    if not re.fullmatch(ID, namespace):
        raise ValueError("invalid namespace")
    text = (target / "port.blood").read_text()
    if "TODO_IMPLEMENT_PORT" in text:
        raise ValueError("implement the Blood functions in port.blood first")
    current = signatures(text, False)
    if current != info["functions"] or any(
        list(fn["args"]) != list(info["functions"][name]["args"]) for name, fn in current.items()
    ):
        raise ValueError("signature drift; generate a new bridge")
    return info


def regenerate(target, *, update_signatures=False):
    """Rebuild generated files together, rolling back partial replacements."""
    stale = []
    if update_signatures:
        if (target / "translation.json").exists():
            raise ValueError("retranslate the Rust source to update a verified interface")
        info = json.loads((target / "bridge.json").read_text())
        source = target / "port.blood"
        if source.is_symlink() or "TODO_IMPLEMENT_PORT" in source.read_text():
            raise ValueError("expected an implemented port.blood")
        with tempfile.TemporaryDirectory() as tmp:
            fresh = Path(tmp) / "bridge"
            generate(source, fresh, batch=bool(info.get("batch")))
            files = {
                str(path.relative_to(fresh)): path.read_text(encoding="utf-8")
                for path in fresh.rglob("*") if path.is_file() and path.name != "port.blood"
            }
        stale = ["bridge.h", "libba_bridge.a", "libba_bridge.so", "libba_bridge_shared.dylib",
                 "ba_bridge.lib", "ba_bridge_shared.dll"]
    else:
        info = checked_interface(target)
        files = host_files(info["functions"], info.get("batch"), True)
        if not info.get("managed"):
            info["managed"] = True
            files["bridge.json"] = json.dumps(info, indent=2) + "\n"
    with tempfile.TemporaryDirectory(dir=target) as temp:
        stage = Path(temp)
        for name in [*files, *stale]:
            path = target / name
            if path.parent.is_symlink() or path.is_symlink() or (path.exists() and not path.is_file()):
                raise ValueError(f"invalid host file: {name}")
            if name in stale:
                continue
            path.parent.mkdir(exist_ok=True)
            (stage / name).parent.mkdir(exist_ok=True)
            (stage / name).write_text(files[name], encoding="utf-8")
        replaced = []
        try:
            for name in [*stale, *files]:
                path = target / name
                backup = stage / (name + ".previous")
                if path.exists():
                    path.replace(backup)
                replaced.append((path, backup))
                if name in files:
                    (stage / name).replace(path)
        except OSError:
            for path, backup in reversed(replaced):
                if backup.exists():
                    backup.replace(path)
                else:
                    path.unlink(missing_ok=True)
            raise
    return {"regenerated": list(files)}


def native_library_names(platform):
    # On Windows the first name is the COFF import library, not a static
    # Blood runtime. macOS prefers a same-name dynamic library when linking.
    names = {
        "linux": ("libba_bridge.a", "libba_bridge.so"),
        "darwin": ("libba_bridge.a", "libba_bridge_shared.dylib"),
        "win32": ("ba_bridge.lib", "ba_bridge_shared.dll"),
    }
    if platform not in names:
        raise ValueError("native build helper supports Linux, macOS and Windows")
    return names[platform]


def windows_import_library(stage, dll, lib, functions, batch=False):
    """Build a COFF import library for the verified DLL, never a fake static archive."""
    symbols = ["blood_thread_enter", "blood_thread_leave", "blood_last_trap_code"]
    symbols.extend("ba_" + name for name in functions)
    if batch:
        symbols.extend("ba_" + name + "_batch" for name in batches(functions))
    # Confirm the library loads and all the required symbols really exist.
    subprocess.run([sys.executable, "-c",
                    "import ctypes, sys; dll = ctypes.CDLL(sys.argv[1]); "
                    "[getattr(dll, name) for name in sys.argv[2:]]",
                    str(stage / dll), *symbols], check=True, timeout=30)
    definition = stage / "bridge.def"
    definition.write_text("LIBRARY " + dll + "\nEXPORTS\n"
                          + "\n".join(symbols) + "\n", encoding="ascii")
    linker = shutil.which("lld-link")
    librarian = shutil.which("lib.exe")
    if linker:
        command = [linker, "/lib"]
    elif librarian:
        command = [librarian]
    else:
        raise ValueError("Windows bridge requires lld-link or the MSVC librarian")
    subprocess.run([*command, "/machine:x64", "/def:" + str(definition),
                    "/out:" + str(stage / lib)], check=True, timeout=30)


def native_host_env(target):
    env = os.environ.copy()
    if sys.platform == "win32":
        env["PATH"] = str(target.resolve()) + os.pathsep + env.get("PATH", "")
    return env


def build(target):
    info = checked_interface(target)
    namespace = info["namespace"]
    for filename, code in host_files(info["functions"], info.get("batch"), info.get("managed")).items():
        if (target / filename).read_text() != code:
            raise ValueError(f"{filename} changed; regenerate instead of linking stale bindings")
    static, shared = native_library_names(sys.platform)
    if sys.platform == "darwin" and (target / "libba_bridge.dylib").exists():
        raise ValueError("use a fresh directory without the old same-name dylib")
    with tempfile.TemporaryDirectory(dir=target.parent) as temp:
        stage = Path(temp).resolve()
        # Blood 0.0.28 has no MSVC staticlib emitter, but its DLL uses
        # the same exported C ABI. Preserve static linking on Unix.
        builds = (("cdylib", shared),) if sys.platform == "win32" else (
            ("staticlib", static), ("cdylib", shared))
        for kind, filename in builds:
            subprocess.run(
                [
                    "blood",
                    "build",
                    namespace,
                    "--db",
                    stage / "db",
                    "--release",
                    "--emit",
                    kind,
                    "--emit-header",
                    str(stage / "bridge.h"),
                    "-o",
                    str(stage / filename),
                ],
                cwd=target,
                timeout=120,
                check=True,
            )
            check_header((stage / "bridge.h").read_text(), info["functions"], info.get("batch"))
        if sys.platform == "win32":
            windows_import_library(stage, shared, static, info["functions"], info.get("batch"))
        for filename in ("bridge.h", static, shared):
            (stage / filename).replace(target / filename)
    return {
        "header": "bridge.h",
        "libraries": [static, shared],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "source",
        type=Path,
        help="Blood or Rust file, or generated directory with --build",
    )
    parser.add_argument("target", nargs="?", type=Path)
    parser.add_argument("--batch", action="store_true")
    parser.add_argument("--build", action="store_true")
    parser.add_argument("--regenerate", action="store_true", help="restore host bindings from the checked interface")
    parser.add_argument("--update-signatures", action="store_true",
                        help="use the current standalone port's signatures and discard stale libraries")
    args = parser.parse_args()
    if args.update_signatures and not args.regenerate:
        parser.error("--update-signatures requires --regenerate")
    if args.regenerate:
        if args.target or args.batch:
            parser.error("use --regenerate with an existing directory")
        print(json.dumps(regenerate(args.source, update_signatures=args.update_signatures)))
    elif args.target:
        print(json.dumps(generate(args.source, args.target, batch=args.batch)))
    elif not args.build:
        parser.error("supply a new output directory")
    if args.build:
        print(json.dumps(build(args.target or args.source)))


if __name__ == "__main__":
    try:
        main()
    except (
        OSError,
        ValueError,
        KeyError,
        TypeError,
        subprocess.CalledProcessError,
    ) as e:
        sys.exit(f"FAIL: {e}")
