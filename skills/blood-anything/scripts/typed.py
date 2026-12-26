"""Run the pinned compiler in a subprocess. Cargo inputs are trusted code."""

import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import tempfile

import bridge
import cargo_workspace
from ba import require

DRIVER = Path(__file__).resolve().parent.parent / "rustc"
TOOLCHAIN = re.search(r'channel = "([^"]+)"', (DRIVER / "rust-toolchain.toml").read_text())[1]


def analyze(source, stage, edition, workspace=False, overflow_checks=None):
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
        env.update(RUSTC_WORKSPACE_WRAPPER=str(driver), BA_CARGO=marker)
        if workspace:
            return cargo_workspace.analyze_workspace(source, stage, rustup, config, env)
        cmd = [*rustup, "cargo", *config, "rustc", "--quiet", "--lib", "--manifest-path",
               source, "--profile", "check", "--", marker]
    else:
        cmd = [driver, source, "--crate-type=lib", "--crate-name=ba_input",
               "--edition=" + edition, "--emit=metadata", "--out-dir", stage]
        if overflow_checks:
            cmd.extend(["-C", f"overflow-checks={overflow_checks}"])
    subprocess.run(cmd, cwd=source.parent, env=env, check=True, timeout=600)
    require(report.is_file(), "rustc did not analyze a library target")
    return json.loads(report.read_text())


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
        result = analyze(source, stage, args.edition, args.workspace, args.overflow_checks)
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
            cargo_workspace.write_package(pkg, {"port.blood": header + "\n\n".join(definitions) + "\n"})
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
