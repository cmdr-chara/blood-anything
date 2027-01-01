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
    "rav1e": [("0.8.1", "43b6dd56e85d9483277cde964fd1bdb0428de4fec5ebba7540995639a21cb32b", "src/token_cdfs.rs")],
    "png": [("0.18.1", "60769b8b31b2a9f263dae2776c37b1b28ae246943cf719eb6946a1db05128a61", "src/lib.rs")],
    "exr": [("1.74.3", "cb29d0be702adf92c645d9b2f93472906ba83d400e59f98adb3770ce5c18c2f6", "src/lib.rs")],
    "smallvec": [("1.16.8", "b6aa7f1a21ff270100763253ce249fb77ec7838eb9cf1607f9ce5c900478484e", "src/lib.rs")],
    "rayon": [("1.12.0", "fb39b166781f92d482534ef4b4b1b2568f42613b53e5b6c160e24cfbfa30926d", "src/lib.rs")],
    "ab_glyph": [("0.2.33", "b197ad61b81eb8cd7e6feaab2e6c3bbca6c3a6f0ab37555c193658a7ff2bffe9", "src/scale.rs")],
    "rand_core": [("0.10.1", "63b8176103e19a2643978565ca18b50549f6101881c443590420e4dc998a3c69", "src/seedable_rng.rs")],
    "chacha20": [("0.10.2", "65c35e4b699c7e15ccbe7ee35c005e4fc0a278d22238a2857e6ce2dadeda1b06", "src/lib.rs")],
    "rand_distr": [("0.6.0", "4d431c2703ccf129de4d45253c03f49ebb22b97d6ad79ee3ecfc7e3f4862c1d8", "src/normal.rs")],
    "num-traits": [("0.2.19", "071dfc062690e90b734c0b2273ce72ad0ffa95f0c74596bc250dcfd960262841", "src/lib.rs")],
    "anyhow": [
        ("1.0.87", "10f00e1f6e58a40e807377c75c6a7f97bf9044fab57816f2414e6f5f4499d7b8", "src/lib.rs"),
        ("1.0.91", "c042108f3ed77fd83760a5fd79b53be043192bb3b9dba91d8c574c0ada7850c8", "src/lib.rs"),
        ("1.0.98", "e16d2d3311acee920a9eb8d33b8cbc1787ce4a264e85f964c2404b969bdcd487", "src/lib.rs"),
    ],
    "byteorder-lite": [("0.1.0", "8f1fe948ff07f4bd06c30984e69f5b4899c516a3ef74f34df92a2df2ab535495", "src/io.rs")],
    "bytemuck": [("1.25.2", "95832e849adfb21180ccb6826a99da14e5d266ae5c2e668e1602cf234f153797", "src/lib.rs")],
    "memchr": [
        ("2.8.4", "4566d79b1fa17cb1520b5ec00f8d8865b2121b8e2e27a6ebbac504f45d86eb36", "src/memchr.rs"),
        ("2.8.3", "cf8baf1c55e62ffcace7a9f06f4bd9cd3f0c4beb022d3b367256b91b87513d98", "src/memchr.rs"),
    ],
    "image": [("0.25.9", "e6506c6c10786659413faa717ceebcb8f70731c0a60cbae39795fdf114519c1a", "src/images/dynimage.rs")],
    "itertools": [("0.15.0", "8b4baf93f58d4425749ca49a51c50ebab072c5df6994d08fed93541c331481dc", "src/lib.rs")],
    "itoa": [("1.0.19", "3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4", "src/lib.rs")],
    "zmij": [("1.0.23", "29666d0abbfad1e3dc4dcf6144730dd3a3ab225bbbdac83319345b1b44ccfc1b", "src/lib.rs")],
    "rustdct": [("0.7.1", "8b61555105d6a9bf98797c063c362a1d24ed8ab0431655e38f1cf51e52089551", "src/lib.rs")],
    "approx": [("0.5.1", "cab112f0a86d568ea0e627cc1d6be74a1e9cd55214684db5561995f6dad897c6", "src/lib.rs")],
    "nalgebra": [("0.35.0", "adc43a60c217b0c6ff46e47f26911015ad8d2e5a8be1af668c67e370d99a4346", "src/linalg/svd.rs")],
    "tiff": [("0.11.3", "b63feaf3343d35b6ca4d50483f94843803b0f51634937cc2ec519fc32232bc52", "src/encoder/mod.rs")],
    "gif": [("0.14.2", "ee8cfcc411d9adbbaba82fb72661cc1bcca13e8bba98b364e62b2dba8f960159", "src/reader/mod.rs")],
    "pic-scale-safe": [("0.1.13", "c1de1a006e728c2a1fd167eb7147d84b8d44ec9178d187d73d6875212489d1c0", "src/resize_nearest.rs")],
    "moxcms": [("0.8.2", "c43bc72de2af4ccf9054523f29f90a5d5358c7fa55b10cbed92de2208ba71191", "src/profile.rs")],
    "jpeg-encoder": [("0.7.1", "a0370574b86f7eca156b9f298392b5e69a23f8c86f3f865add60bbc2e79467a6", "src/encoder.rs")],
    "image-webp": [("0.2.5", "7c8d2831f3eb9706eeac62164959a288f12c047a3c53b353c6c00d5d60eb5c7f", "src/encoder.rs")],
    "ravif": [("0.13.0", "e52310197d971b0f5be7fe6b57530dcd27beb35c1b013f29d66c1ad73fbbcc45", "src/av1encoder.rs")],
    "qoi": [("0.4.1", "7f6d64c71eb498fe9eae14ce4ec935c555749aef511cca85b5568910d6e48001", "src/decode.rs")],
    "ndarray": [("0.17.2", "520080814a7a6b4a6e9070823bb24b4531daac8c4627e08ba5de8c5ef2f2752d", "src/lib.rs")],
    "num-bigint": [("0.4.8", "c89e69e7e0f03bea5ef08013795c25018e101932225a656383bd384495ecc367", "src/lib.rs")],
}

RAND_0_10_5 = ("0.10.5", "c3c39e495a89562f371647a166266ac5e2e5e1734a9961edbf41222eab2697d7", "src/lib.rs")


def verified_source(units, name, version, checksum, definition):
    targets = {(unit["pkg_id"], unit["target"]["src_path"]) for unit in units
               if unit["target"]["name"] == name.replace("-", "_")}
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


def verify_rand_config(units, env):
    matches = [unit for unit in units if unit["target"]["name"] == "rand"]
    if len(matches) != 1:
        return
    features = set(matches[0].get("features", []))
    # `thread_rng` proves the canonical handle exists. `unbiased` selects a
    # different integer sampler and therefore a different consumption order;
    # the lowering is only proven for the default biased sampler.
    if "thread_rng" not in features or "unbiased" in features:
        return
    try:
        verified = verified_source(units, "rand", *RAND_0_10_5)
    except (OSError, ValueError, KeyError, IndexError, tarfile.TarError):
        return
    if verified:
        env["BA_RAND_0_10_5_BIASED"] = "1"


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
    for name, releases in INTRINSICS.items():
        if name in {"rav1e", "png", "exr", "smallvec", "rayon", "gif", "tiff", "pic-scale-safe"} and "BA_MIR_FALLBACK" not in env:
            continue
        for release in releases:
            try:
                candidates = units
                # BlockRng's drop hook has observable zeroization semantics
                # in this configuration. The Blood state has no such hook.
                if name == "chacha20" and any(
                    "zeroize" in u["features"] for u in units if u["target"]["name"] == name
                ):
                    continue
                if name == "num-traits":
                    traits = [u for u in units if u["target"]["name"] == "num_traits"]
                    if len(traits) != 1 or "std" not in traits[0]["features"]:
                        continue
                if name == "ndarray":
                    # BLAS may choose a different dot product reduction order.
                    arrays = [u for u in units if u["target"]["name"] == "ndarray"]
                    if len(arrays) != 1 or "blas" in arrays[0]["features"]:
                        continue
                if name == "itertools":
                    # imageproc also depends indirectly on itertools 0.14.
                    # The driver checks the defining file of each call.
                    candidates = [u for u in units if u["pkg_id"].endswith(f"#{name}@{release[0]}")]
                verified = verified_source(candidates, name, *release)
            except (OSError, ValueError, KeyError, IndexError, tarfile.TarError):
                continue
            if verified:
                env["BA_VERIFIED_" + name.upper().replace("-", "_")] = verified
                if name == "image-webp":
                    env["BA_VERIFIED_IMAGE_WEBP_DECODER"] = str(Path(verified).with_name("decoder.rs"))
                    env["BA_VERIFIED_IMAGE_WEBP_PARAMS"] = str(Path(verified).parent / "lossless/encoder/mod.rs")
                if name == "qoi":
                    env["BA_VERIFIED_QOI_ENCODE"] = str(Path(verified).with_name("encode.rs"))
                if name == "bytemuck":
                    env["BA_VERIFIED_BYTEMUCK_ALLOCATION"] = str(Path(verified).with_name("allocation.rs"))
                if name == "image":
                    env["BA_VERIFIED_IMAGE_BUFFER"] = str(Path(verified).with_name("buffer.rs"))
                    env["BA_VERIFIED_IMAGE_VIEW"] = str(Path(verified).with_name("generic_image.rs"))
                    env["BA_VERIFIED_IMAGE_BUFFER_PAR"] = str(Path(verified).with_name("buffer_par.rs"))
                    env["BA_VERIFIED_IMAGE_TRAITS"] = str(Path(verified).parents[1] / "traits.rs")
                break
    verify_rand_config(units, env)


def analyze(source, stage, edition, workspace=False, mir_fallback=False):
    rustup = ["rustup", "run", TOOLCHAIN]
    sysroot = subprocess.check_output(
        [*rustup, "rustc", "--print", "sysroot"], cwd=DRIVER, text=True, timeout=30
    ).strip()
    target = DRIVER / "target"
    # Build the host wrapper independently of the crate being translated.
    # Target flags can otherwise rebuild and replace the shared executable
    # between Cargo invocations for different input crates.
    driver_env = os.environ.copy()
    driver_env.pop("RUSTFLAGS", None)
    driver_env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    subprocess.run(
        [*rustup, "cargo", "build", "--locked", "--quiet", "--target-dir", target],
        cwd=DRIVER, env=driver_env, check=True, timeout=180,
    )
    driver = target / "debug" / ("ba-rustc.exe" if os.name == "nt" else "ba-rustc")
    report = stage / "hir.json"
    env = dict(os.environ, BA_SYSROOT=sysroot, BA_REPORT=str(report))
    env.pop("BA_CARGO", None)
    env.pop("BA_WORKSPACE", None)
    env.pop("BA_MIR_FALLBACK", None)
    if mir_fallback:
        env["BA_MIR_FALLBACK"] = "1"
    env.pop("BA_VERIFIED_IMAGE_WEBP_DECODER", None)
    env.pop("BA_VERIFIED_IMAGE_WEBP_PARAMS", None)
    env.pop("BA_VERIFIED_QOI_ENCODE", None)
    env.pop("BA_VERIFIED_BYTEMUCK_ALLOCATION", None)
    for name in INTRINSICS:
        env.pop("BA_VERIFIED_" + name.upper().replace("-", "_"), None)
    env.pop("BA_VERIFIED_IMAGE_BUFFER", None)
    env.pop("BA_VERIFIED_IMAGE_VIEW", None)
    env.pop("BA_VERIFIED_IMAGE_BUFFER_PAR", None)
    env.pop("BA_VERIFIED_IMAGE_TRAITS", None)
    env.pop("BA_RAND_0_10_5_BIASED", None)
    loader = {"darwin": "DYLD_LIBRARY_PATH", "win32": "PATH"}.get(sys.platform, "LD_LIBRARY_PATH")
    lib = Path(sysroot) / ("bin" if os.name == "nt" else "lib")
    env[loader] = os.pathsep.join(filter(None, [str(lib), env.get(loader)]))
    if source.name == "Cargo.toml":
        # A unique extra argument invalidates Cargo's cached target even on repeated runs.
        marker = "--cfg=ba_translate_" + secrets.token_hex(8)
        # Dependency bodies are inspected as MIR, not machine code. Preserve
        # calls to formatting and other recognized operations: inlined MIR
        # can expose their private raw-pointer representations and make an
        # otherwise proven operation untranslatable. This changes analysis
        # only; Rust oracle execution keeps the caller's original flags.
        analysis_flags = ["-Zalways-encode-mir", "-Zinline-mir=no"]
        config = []
        if "CARGO_ENCODED_RUSTFLAGS" in env:
            encoded = env["CARGO_ENCODED_RUSTFLAGS"]
            env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(filter(None, [encoded, *analysis_flags]))
        elif "RUSTFLAGS" in env:
            env["RUSTFLAGS"] = " ".join(filter(None, [env["RUSTFLAGS"], *analysis_flags]))
        else:
            config = ["--config", "build.rustflags=" + json.dumps(analysis_flags)]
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
        result = analyze(source, stage, args.edition, args.workspace, args.mir_fallback)
        require(digest == hashlib.sha256(source.read_bytes()).hexdigest(), "source changed")
        items = result["functions"]
        # Derived implementations are emitted so callers can use them, but
        # they are not inventory and never count as translated or blocked.
        derived = result.pop("derived", [])
        if not args.workspace:
            result["tokens"] = cargo_workspace.token_estimate({**result, "derived": derived})
        translated = [item for item in items if not item["todo"]]
        if args.mir_fallback:
            arena = [item for item in translated if "mir" in item]
            result["mir_translated"] = len(arena)
            result["mir_requires_host"] = sum(bool(item["needs"]) for item in arena)
            result["mir_host_free"] = len(arena) - result["mir_requires_host"]
            result["mir_specialized"] = sum(
                not item["needs"] and bool(item["mir"]["layout"]) for item in arena
            )
            result["direct_translated"] = len(translated) - result["mir_translated"]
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
            externs = sorted(set(re.findall(r'fn \w+\([^)]*\) -> (?:f(?:32|64)|BaAppleSinCos(?:32|64)) = "([^"]+)"', module_text + public_text)))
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
                            or result.get("skipped_packages") or result.get("mir_requires_host")),
            verified_symbols=list(exports), verified_samples=args.count * len(exports),
            seed=args.seed, edges=args.edges, edition=args.edition if source.suffix == ".rs" else None,
        )
        (pkg / "translation.json").write_text(json.dumps(result, indent=2) + "\n")
        require(not args.target.exists() and not args.target.is_symlink(), "target exists")
        pkg.rename(args.target)
        print(json.dumps({key: value for key, value in result.items() if key not in ("functions", "mir_helpers")}))
