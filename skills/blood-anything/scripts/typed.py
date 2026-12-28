"""Run the pinned compiler in a subprocess. Cargo inputs are trusted code."""

import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import tarfile
import tempfile

import bridge
import cargo_workspace
from ba import require

DRIVER = Path(__file__).resolve().parent.parent / "rustc"
TOOLCHAIN = re.search(r'channel = "([^"]+)"', (DRIVER / "rust-toolchain.toml").read_text())[1]


# Audited releases and archive checksums from the pinned Cargo lockfiles.
INTRINSICS = {
    "bytemuck": ("1.25.2", "95832e849adfb21180ccb6826a99da14e5d266ae5c2e668e1602cf234f153797", "src/lib.rs"),
    "memchr": ("2.8.4", "4566d79b1fa17cb1520b5ec00f8d8865b2121b8e2e27a6ebbac504f45d86eb36", "src/memchr.rs"),
    "itoa": ("1.0.19", "3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4", "src/lib.rs"),
    "zmij": ("1.0.23", "29666d0abbfad1e3dc4dcf6144730dd3a3ab225bbbdac83319345b1b44ccfc1b", "src/lib.rs"),
}


def verified_source(units, name, version, checksum, definition):
    targets = {(unit["pkg_id"], unit["target"]["src_path"]) for unit in units
               if unit["target"]["name"] == name}
    if len(targets) != 1:
        return None
    package, entry = targets.pop()
    if package != f"registry+https://github.com/rust-lang/crates.io-index#{name}@{version}":
        return None
    root = Path(entry).parent.parent
    if Path(entry) != root / "src/lib.rs" or root.name != f"{name}-{version}":
        return None
    # Cargo can reuse a modified registry tree. Verify both the archive
    # and the extracted modules called by the public entry points.
    archive = root.parents[2] / "cache" / root.parent.name / (root.name + ".crate")
    with archive.open("rb") as stream:
        if hashlib.sha256(stream.read()).hexdigest() != checksum:
            return None
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r:gz") as crate:
            for item in crate:
                if item.isfile() and (root.parent / item.name).read_bytes() != crate.extractfile(item).read():
                    return None
    return str(root / definition)


def verify_intrinsics(command, cwd, env):
    # Use the same root, features and Cargo config as the translation. A
    # path patch can keep both the crate name and the package version.
    try:
        units = json.loads(subprocess.check_output(
            [*command, "-Zunstable-options", "--unit-graph"], cwd=cwd, env=env,
            stderr=subprocess.DEVNULL, timeout=120,
        ))["units"]
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        return
    for name, release in INTRINSICS.items():
        try:
            verified = verified_source(units, name, *release)
        except (OSError, ValueError, KeyError, IndexError, tarfile.TarError):
            continue
        if verified:
            env["BA_VERIFIED_" + name.upper()] = verified


def analyze(source, stage, edition, workspace=False):
    rustup = ["rustup", "run", TOOLCHAIN]
    sysroot = subprocess.check_output(
        [*rustup, "rustc", "--print", "sysroot"], cwd=DRIVER, text=True, timeout=30
    ).strip()
    target = DRIVER / "target"
    subprocess.run(
        [*rustup, "cargo", "build", "--locked", "--quiet", "--target-dir", target],
        cwd=DRIVER, check=True, timeout=180,
    )
    driver = target / "debug" / ("ba-rustc.exe" if os.name == "nt" else "ba-rustc")
    report = stage / "hir.json"
    env = dict(os.environ, BA_SYSROOT=sysroot, BA_REPORT=str(report))
    env.pop("BA_CARGO", None)
    env.pop("BA_WORKSPACE", None)
    for name in INTRINSICS:
        env.pop("BA_VERIFIED_" + name.upper(), None)
    loader = {"darwin": "DYLD_LIBRARY_PATH", "win32": "PATH"}.get(sys.platform, "LD_LIBRARY_PATH")
    lib = Path(sysroot) / ("bin" if os.name == "nt" else "lib")
    env[loader] = os.pathsep.join(filter(None, [str(lib), env.get(loader)]))
    if source.name == "Cargo.toml":
        # A unique extra argument invalidates Cargo's cached target even on repeated runs.
        marker = "--cfg=ba_translate_" + secrets.token_hex(8)
        # Small dependency bodies are read from MIR. The variable would replace
        # the flags in the crate's Cargo configuration, so only extend it.
        config = []
        if "RUSTFLAGS" in env:
            env["RUSTFLAGS"] += " -Zalways-encode-mir"
        elif "CARGO_ENCODED_RUSTFLAGS" not in env:
            config = ["--config", 'build.rustflags=["-Zalways-encode-mir"]']
        cargo = [*rustup, "cargo", *config]
        action = ["check", "--workspace"] if workspace else ["rustc", "--lib", "--profile", "check"]
        command = [*cargo, *action, "--manifest-path", source]
        verify_intrinsics(command, source.parent, env)
        env.update(RUSTC_WORKSPACE_WRAPPER=str(driver), BA_CARGO=marker)
        if workspace:
            return cargo_workspace.analyze_workspace(source, stage, rustup, config, env)
        cmd = [*command, "--quiet", "--", marker]
    else:
        cmd = [driver, source, "--crate-type=lib", "--crate-name=ba_input",
               "--edition=" + edition, "--emit=metadata", "--out-dir", stage]
    subprocess.run(cmd, cwd=source.parent, env=env, check=True, timeout=600)
    require(report.is_file(), "rustc did not analyze a library target")
    return json.loads(report.read_text())


def validate_port(pkg, definitions, items):
    """Blood-check the emitted port and invalidate unchecked bodies.

    Only bodies the Blood checker accepts may count as translated: a body
    whose dispatch references a witness method or row that emission never
    produced is refused here, transitively with its callers, exactly like
    the workspace linker does for multi-crate packages. Returns the final
    definitions list. `items` is the parallel list of item dicts (or None)
    for each definition that carries one.
    """
    import re as _re
    def build(defs):
        text = "namespace baport\n\n" + "\n\n".join(defs) + "\n"
        ranges = {}
        line = 3
        for index, block in enumerate(defs):
            end = line + block.count("\n")
            ranges[index] = (line, end)
            line = end + 2
        return text, ranges

    for _round in range(20):
        defs = [item_or_code if isinstance(item_or_code, str) else item_or_code
                for item_or_code in definitions]
        text, ranges = build(defs)
        (pkg / "port.blood").write_text(text)
        db = pkg / "validatedb"
        import shutil
        shutil.rmtree(db, ignore_errors=True)
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", str(db), "port.blood"],
            cwd=pkg, capture_output=True, timeout=600,
            env={"PATH": os.environ.get("PATH", ""), "BLOOD_NO_VERDICT_CACHE": "1"},
        )
        out = check.stdout.decode(errors="replace").strip()
        if not out:
            raise ValueError("blood check produced no output: " + check.stderr.decode(errors="replace")[-200:])
        report = json.loads(out)
        if check.returncode == 0 and report.get("ok"):
            return definitions
        # Map diagnostics to definitions: prefer the definition name in the
        # header, fall back to the line range.
        invalid = set()
        dropped = set()
        unrecognized = []
        changed = False
        for diagnostic in report.get("diagnostics", []):
            header = diagnostic.splitlines()[0]
            match = _re.search(r"\(baport\.([A-Za-z0-9_]+)\)", header)
            target = None
            if match:
                for index, block in enumerate(defs):
                    name = items[index] and items[index].get("name")
                    if name and name == match.group(1):
                        target = index
                        break
            if target is None:
                line_match = _re.search(r"port[.]blood:([0-9]+):[0-9]+", header)
                if line_match:
                    lineno = int(line_match.group(1))
                    for index, (start, end) in ranges.items():
                        if start <= lineno <= end:
                            target = index
                            break
            if target is not None and items[target] is not None:
                invalid.add(target)
            elif target is not None:
                # A witness row or declaration that does not even load is
                # removed itself: every body relying on it then fails the
                # next round and is refused transitively, which is exactly
                # the honest accounting of what Blood cannot execute.
                dropped.add(target)
            else:
                unrecognized.append(header)
        for index in sorted(dropped, reverse=True):
            item = items[index] if index < len(items) else None
            del definitions[index]
            del items[index]
            changed = True
        if dropped and not invalid:
            # Rows and declarations carry no inventory entry; nothing else
            # to invalidate this round beyond the deletion itself.
            pass
        if not invalid and not dropped:
            raise ValueError("blood check errors outside translatable bodies: "
                             + (unrecognized[0] if unrecognized else "unknown")[:200])
        todo_names = set()
        for index in sorted(invalid):
            item = items[index]
            if item is None or item.get("todo"):
                continue
            name = item["name"]
            item["todo"] = "blood check refusal"
            item["verifiable"] = False
            definitions[index] = f"// TODO {name}: blood check refusal"
            todo_names.add(name)
            changed = True
        # Transitive invalidation across one hop per round; the fixpoint
        # comes from the outer loop re-checking.
        by_name = {it.get("name"): it for it in items if it}
        queue = list(todo_names)
        while queue:
            blocked = queue.pop()
            for index, it in enumerate(items):
                if it is None or it.get("todo"):
                    continue
                if blocked in (it.get("calls") or []):
                    it["todo"] = f"blocked by {blocked}"
                    it["verifiable"] = False
                    definitions[index] = f"// TODO {it['name']}: blocked by {blocked}"
                    queue.append(it["name"])
                    changed = True
        if not changed:
            return definitions
    raise ValueError("blood check validation did not converge")


def translate(args, verify):
    source = args.source.resolve()
    require(
        source.is_file() and (source.suffix == ".rs" or source.name == "Cargo.toml"),
        "expected a Rust crate root or Cargo.toml",
    )
    require(not args.implementation and not args.ast, "--rustc is a separate translation mode")
    require(not args.workspace or source.name == "Cargo.toml", "--workspace requires Cargo.toml")
    require(not args.batch or args.verify, "--rustc --batch requires --verify")
    require(not args.verify or source.suffix == ".rs", "verification requires a standalone .rs file")
    with tempfile.TemporaryDirectory(dir=args.target.parent) as tmp:
        stage = Path(tmp).resolve()
        pkg = stage / "port"
        original = source.read_bytes()
        digest = hashlib.sha256(original).hexdigest()
        result = analyze(source, stage, args.edition, args.workspace)
        require(digest == hashlib.sha256(source.read_bytes()).hexdigest(), "source changed")
        items = result["functions"]
        # Derived implementations are emitted so callers can use them, but
        # they are not inventory and never count as translated or blocked.
        derived = result.pop("derived", [])
        translated = [item for item in items if not item["todo"]]
        header = "namespace baport\n\n"
        definitions = result.pop("definitions")
        exports = {}
        public = []
        standalone = [] if args.workspace else items + derived
        for item in standalone:
            code = item.pop("code")
            if args.verify and item["verifiable"]:
                try:
                    interface = bridge.signatures(code, False)
                except ValueError as error:
                    # Rust and Blood identifiers can exceed the host ABI grammar.
                    item.update(verifiable=False, verification_skip=str(error))
                else:
                    exports.update(interface)
                    public.append(code)
                    continue
            definitions.append(code)
        if args.verify:
            require(exports, "no public root functions with a numeric verification ABI")
            require(
                1 <= args.count <= 1000 and args.count * len(exports) <= 5000,
                "invalid verification size",
            )
            bridge.generate(source, pkg, interface=exports, batch=args.batch or args.bench)
            module_text = header + "\n\n".join(definitions) + "\n"
            public_text = header + "\n\n".join(public) + "\n"
            (pkg / "module.blood").write_text(module_text)
            (pkg / "port.blood").write_text(public_text)
            # Extern service symbols bind the system libm, the same library
            # Rust std calls: they join the manifest so the link resolves.
            externs = sorted(set(re.findall(r'fn \w+\([^)]*\) -> f(?:32|64) = "([^"]+)"', module_text + public_text)))
            if externs:
                manifest_path = pkg / "package.blood"
                manifest = manifest_path.read_text()
                match = re.search(r"symbols: (\[[^\]]*\])", manifest)
                if match:
                    existing = json.loads(match.group(1))
                    merged = sorted(set(existing) | set(externs))
                    manifest = manifest[:match.start()] + "symbols: " + json.dumps(merged) + manifest[match.end():]
                    manifest_path.write_text(manifest)
            # Compile the same crate root used for HIR analysis. Nesting it in
            # the harness changes crate:: paths and macro visibility.
            compiler = ("rustup", "run", TOOLCHAIN, "rustc")
            library = stage / "libba_input.rlib"
            subprocess.run(
                [*compiler, "--edition", args.edition, "--crate-name", "ba_input",
                 "--crate-type", "rlib", "-C", "overflow-checks=yes",
                 # Keep cfg(debug_assertions) aligned with standalone HIR analysis under -O.
                 *(["-O", "-C", "debug-assertions=yes"] if args.bench else []),
                 "-", "-o", library],
                input=original, cwd=source.parent, check=True, timeout=120,
            )
            verify(
                pkg, "pub use ba_input::*;", exports, args.count, args.seed,
                bench=args.bench, edges=args.edges, edition=args.edition,
                compiler=(*compiler, "--extern", f"ba_input={library}"),
            )
        elif not args.workspace:
            # Only bodies the Blood checker accepts may count as translated:
            # refuse malformed dispatches and their callers right here, so
            # the published port passes blood check in full.
            cargo_workspace.write_package(pkg, {"port.blood": header + "\n\n".join(definitions) + "\n"})
            parallel = [None] * (len(definitions) - len(standalone)) + list(standalone)
            definitions = validate_port(pkg, list(definitions), parallel)
            translated = [item for item in items if not item["todo"]]
        result["derived"] = [
            {key: value for key, value in item.items() if key != "code"} for item in derived
        ]
        result.update(
            parser="rustc_driver", toolchain=TOOLCHAIN, source_sha256=digest, origin=source.name,
            directory=str(args.target), symbols=[item["name"] for item in translated],
            translated=len(translated), blocked=len(items) - len(translated),
            needs_port=bool(len(items) != len(translated) or result["diagnostics"]
                            or result.get("skipped_packages")),
            verified_symbols=list(exports), verified_samples=args.count * len(exports),
            seed=args.seed, edges=args.edges, edition=args.edition if source.suffix == ".rs" else None,
        )
        (pkg / "translation.json").write_text(json.dumps(result, indent=2) + "\n")
        require(not args.target.exists() and not args.target.is_symlink(), "target exists")
        pkg.rename(args.target)
        print(json.dumps({key: value for key, value in result.items() if key != "functions"}))
