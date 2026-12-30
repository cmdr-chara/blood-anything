"""Run original native Rust host witnesses on Unix and Windows.

Blood 0.0.28 has no MSVC static-library emitter. Windows links a real Blood
DLL to the test executable's exported callbacks. The original host witness
and its assertions still run in a single process, with identical pointer
and callback traffic; no emulation or disabling tests.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys


def _import_library(directory, dll, lib, symbols):
    definition = directory / (lib + ".def")
    definition.write_text("LIBRARY " + dll + "\nEXPORTS\n" +
                          "\n".join(symbols) + "\n", encoding="ascii")
    linker = shutil.which("lld-link")
    librarian = shutil.which("lib.exe")
    if linker:
        command = [linker, "/lib"]
    elif librarian:
        command = [librarian]
    else:
        raise RuntimeError("Windows FFI tests need lld-link or lib.exe")
    subprocess.run([*command, "/machine:x64", "/def:" + str(definition),
                    "/out:" + str(directory / lib)], check=True)


def run_host(port, root, name, host, command, executable, db, *, env=None,
             host_cwd=None, args=(), capture_output=False):
    """Compile and run the actual Rust witness, preserving requested output."""
    env = dict(os.environ if env is None else env)
    host_cwd = host_cwd or root
    build = ["blood", "build", "baport", "--db", db, "--release"]
    if sys.platform != "win32":
        subprocess.run([*build, "--emit", "staticlib", "-o", root / f"lib{name}.a"],
                       cwd=port, env=env, check=True)
        subprocess.run(command, cwd=host_cwd, env=env, check=True)
        return subprocess.run([executable, *args], env=env, check=not capture_output,
                              capture_output=capture_output, text=capture_output)

    # The executable exports its C callbacks. Construct an import library
    # for the Blood's declared ABI before linking the executable; then link
    # the real Blood DLL against the executable's emitted import library.
    original = host.read_text()
    link = re.compile(r'#\[link\(name\s*=\s*"' + re.escape(name) +
                      r'",\s*kind\s*=\s*"static"\)\]\s*unsafe extern "C"\s*\{(.*?)\}', re.S)
    blocks = list(link.finditer(original))
    if len(blocks) != 1:
        raise RuntimeError(f"expected exactly one native ABI block for {name}")
    imports = re.findall(r'\bfn\s+([A-Za-z_]\w*)\s*\(', blocks[0].group(1))
    callbacks = re.findall(r'#\[unsafe\(no_mangle\)\]\s*(?:pub\s+)?(?:unsafe\s+)?extern\s+"C(?:-unwind)?"\s+fn\s+([A-Za-z_]\w*)', original)
    if not imports:
        raise RuntimeError("missing native ABI imports")
    dll = name + ".dll"
    _import_library(root, dll, name + ".lib", imports)
    exe = executable.with_suffix(".exe") if not executable.suffix else executable
    command = list(command)
    if "-o" in command:
        command[command.index("-o") + 1] = exe
    env["PATH"] = str(root.resolve()) + os.pathsep + env.get("PATH", "")

    def invoke():
        # Windows resolves DLLs beside the executable before system libraries
        # and PATH. Cargo hosts live in target/debug rather than root; e.g.
        # query.dll can collide with a system DLL if it lives only on PATH.
        built = root / dll
        beside = exe.parent / dll
        if built.resolve() != beside.resolve():
            if beside.exists() and beside.read_bytes() != built.read_bytes():
                raise RuntimeError(f"refusing to overwrite unrelated host DLL {beside}")
            if not beside.exists():
                shutil.copy2(built, beside)
        return subprocess.run([exe, *args], env=env, check=not capture_output,
                              capture_output=capture_output, text=capture_output)
    host.write_text(original.replace(f'name = "{name}", kind = "static"',
                                    f'name = "{name}", kind = "dylib"'))
    try:
        if not callbacks:
            subprocess.run([*build, "--emit", "cdylib", "-o", root / dll],
                           cwd=port, env=env, check=True)
            subprocess.run(command, cwd=host_cwd, env=env, check=True)
            return invoke()
        vendor = port / "vendor" / "lib"
        vendor.mkdir(parents=True, exist_ok=True)
        callback_lib = vendor / "ba_test_host.lib"
        # Cargo receives these after its rustc -- separator, just as direct
        # rustc receives them. Export only the witness's actual C functions.
        flags = [part for symbol in callbacks for part in ("-C", "link-arg=/EXPORT:" + symbol)]
        flags += ["-C", "link-arg=/IMPLIB:" + str(callback_lib)]
        subprocess.run([*command, *flags], cwd=host_cwd, env=env, check=True)
        if not callback_lib.is_file():
            raise RuntimeError("MSVC did not produce the host callback import library")
        package = port / "package.blood"
        content = package.read_text()
        if "windows: Link" in content:
            raise RuntimeError("unexpected pre-existing Windows linker configuration")
        pattern = r'Ffi\s*\{\s*symbols:\s*\[[^\]]*\]'
        updated, count = re.subn(pattern, lambda m: m.group(0) +
            ', windows: Link { libs: ["ba_test_host"], lib_dirs: ["vendor/lib"] }',
            content, count=1)
        if count != 1:
            raise RuntimeError("could not wire host callback import library")
        package.write_text(updated)
        try:
            subprocess.run([*build, "--emit", "cdylib", "-o", root / dll],
                           cwd=port, env=env, check=True)
            return invoke()
        finally:
            package.write_text(content)
    finally:
        host.write_text(original)
