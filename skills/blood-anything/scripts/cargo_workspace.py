"""Link Cargo targets and keep the Blood-checked subset of the workspace."""

from collections import defaultdict, deque
import json
from pathlib import Path
import re
import shutil
import subprocess

from ba import package_manifest, require


def analyze_workspace(source, stage, rustup, config, env):
    cargo = [*rustup, "cargo", *config]
    metadata = json.loads(subprocess.check_output(
        [*cargo, "metadata", "--format-version=1", "--no-deps", "--manifest-path", source],
        cwd=source.parent, timeout=120,
    ))
    targets = {}
    optional = set()
    skipped = []
    for package in metadata["packages"]:
        if package["id"] not in metadata["workspace_members"]:
            continue
        before = len(targets)
        for target in package["targets"]:
            name = target["name"].replace("-", "_")
            if "bin" in target["kind"]:
                namespace = f"ba_bin_{package['name'].replace('-', '_')}__{name}"
            elif set(target["kind"]) & {"lib", "rlib", "dylib", "cdylib", "staticlib"}:
                namespace = "ba_" + name
            else:
                continue
            require(namespace not in targets, f"duplicate workspace target: {namespace}")
            targets[namespace] = package
            if target.get("required-features"):
                optional.add(namespace)
        if len(targets) == before:
            skipped.append(package["name"])
    require(targets, "workspace has no Rust libraries or binaries")
    reports = stage / "reports"
    reports.mkdir()
    # A fresh target directory forces analysis even with a warm Cargo cache.
    # One check uses Cargo's dependency order and unified workspace features.
    env["BA_WORKSPACE"] = str(reports)
    # Every wrapper invocation must understand the same interface schema,
    # even when another translation rebuilds the driver during this check.
    wrapper = Path(env["RUSTC_WORKSPACE_WRAPPER"])
    env["RUSTC_WORKSPACE_WRAPPER"] = str(shutil.copy2(wrapper, stage / wrapper.name))
    subprocess.run(
        [*cargo, "check", "--workspace", "--quiet", "--manifest-path", source,
         "--target-dir", stage / "target"],
        cwd=source.parent, env=env, check=True, timeout=3600,
    )
    crates = {}
    for path in sorted(reports.glob("*.json")):
        report = json.loads(path.read_text())
        namespace = report["namespace"]
        package = targets.get(namespace)
        manifest = Path(report.pop("manifest")) / "Cargo.toml"
        require(package and manifest.samefile(package["manifest_path"]),
                f"unexpected workspace target: {manifest}")
        require(namespace not in crates, f"multiple build configurations for {namespace}")
        report["package"] = package["name"]
        crates[namespace] = report
    missing = sorted(targets.keys() - crates.keys() - optional)
    require(crates and not missing, f"missing workspace reports: {missing}")
    result = assemble_workspace(crates, skipped, stage / "port")
    result["disabled_targets"] = sorted(optional - crates.keys())
    return result


def write_package(pkg, files):
    pkg.mkdir(exist_ok=True)
    externs = r'fn \w+\([^)]*\) -> f(?:32|64) = "([^"]+)"'
    symbols = sorted(set(re.findall(externs, "\n".join(files.values()))))
    ffi = "    ffi: Ffi { symbols: " + json.dumps(symbols) + " }\n" if symbols else ""
    (pkg / "package.blood").write_text(package_manifest("baport", ffi))
    for filename, text in files.items():
        path = pkg / filename
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)


def assemble_workspace(crates, skipped, pkg):
    result = dict(functions=[], derived=[], instances=[], diagnostics=[], crates=[],
                  skipped_packages=sorted(skipped), definitions=[])
    groups = {}
    crate_modules = {}
    primitive_demands = []
    structural_demands = []
    for namespace, crate in sorted(crates.items()):
        # A file per Rust module with a shared namespace so private items and
        # generated helpers remain visible to other modules in the same crate.
        directory = namespace[3:]
        modules = {(): [dict(code=code) for code in crate["definitions"]]}
        for demand in crate.pop("demanded_primitive_eq", []):
            primitive_demands.append((namespace, *demand))
        for demand in crate.pop("demanded_structural_eq", []):
            structural_demands.append((namespace, *demand))
        result["diagnostics"].extend(f"{namespace}: {d}" for d in crate["diagnostics"])
        for kind in ("functions", "derived", "instances"):
            for item in crate[kind]:
                module = tuple(item.pop("module"))
                modules.setdefault(module, []).append(item)
                item["file"] = "/".join((directory, *module, "mod.blood"))
                item["crate"] = crate["package"]
                item["name"] = f"{namespace}.{item['name']}"
                item["calls"] = [name if "." in name else f"{namespace}.{name}"
                                 for name in item["calls"]]
                result[kind].append(item)
        crate_modules[namespace] = (directory, modules)

    primitives = {"u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f32", "f64", "bool", "str"}

    def normalize_impl(namespace, trait_name, implementor):
        trait_key = trait_name if "." in trait_name else f"{namespace}.{trait_name}"
        if "." in implementor or implementor in primitives:
            implementor_key = implementor
        else:
            implementor_key = f"{namespace}.{implementor}"
        return trait_key, implementor_key

    existing_impls = set()
    impl_pattern = re.compile(r"impl\s+([A-Za-z0-9_.]+)\s+for\s+([A-Za-z0-9_.]+)")
    for namespace, (_, modules) in crate_modules.items():
        for blocks in modules.values():
            for block in blocks:
                for trait_name, implementor in impl_pattern.findall(block["code"]):
                    existing_impls.add(normalize_impl(namespace, trait_name, implementor))

    injected = set()
    for requester, trait_namespace, trait, implementor in primitive_demands:
        key = normalize_impl(requester, f"{trait_namespace}.{trait}", implementor)
        if not trait_namespace or key in injected or key in existing_impls:
            continue
        injected.add(key)
        trait_text = "\n".join(
            block["code"]
            for _, blocks in crate_modules.get(trait_namespace, ("", {}))[1].items()
            for block in blocks
        )
        marker = f"pub trait {trait}"
        start = trait_text.find(marker)
        end = trait_text.find("\n}", start) if start >= 0 else -1
        declaration = trait_text[start:end] if start >= 0 and end >= 0 else ""
        methods = [
            f"fn eq(arg0: {implementor}, arg1: {implementor}) -> bool {{ arg0 == arg1 }}"
        ]
        if "fn ne(" in declaration:
            methods.append(
                f"fn ne(arg0: {implementor}, arg1: {implementor}) -> bool {{ arg0 != arg1 }}"
            )
        code = (
            f"impl {trait_namespace}.{trait} for {implementor} {{\n    "
            + "\n    ".join(methods)
            + "\n}"
        )
        crate_modules[requester][1].setdefault((), []).append(dict(code=code))

    injected_structural = set()
    for requester, trait_namespace, trait, implementor, equality in structural_demands:
        key = normalize_impl(requester, f"{trait_namespace}.{trait}", implementor)
        if not trait_namespace or key in injected_structural or key in existing_impls:
            continue
        injected_structural.add(key)
        trait_text = "\n".join(
            block["code"]
            for _, blocks in crate_modules.get(trait_namespace, ("", {}))[1].items()
            for block in blocks
        )
        marker = f"pub trait {trait}"
        start = trait_text.find(marker)
        end = trait_text.find("\n}", start) if start >= 0 else -1
        declaration = trait_text[start:end] if start >= 0 and end >= 0 else ""
        methods = [
            f"fn eq(arg0: {implementor}, arg1: {implementor}) -> bool {{ {equality} }}"
        ]
        if "fn ne(" in declaration:
            methods.append(
                f"fn ne(arg0: {implementor}, arg1: {implementor}) -> bool {{ !({equality}) }}"
            )
        code = (
            f"impl {trait_namespace}.{trait} for {implementor} {{\n    "
            + "\n    ".join(methods)
            + "\n}"
        )
        crate_modules[requester][1].setdefault((), []).append(dict(code=code))

    for namespace, (directory, modules) in sorted(crate_modules.items()):
        for module, blocks in modules.items():
            filename = "/".join((directory, *module, "mod.blood"))
            require(filename.casefold() not in groups, f"module path collision: {filename}")
            groups[filename.casefold()] = (filename, namespace, blocks)

    check_workspace(pkg, groups.values(), result["diagnostics"])
    for namespace, crate in sorted(crates.items()):
        functions = crate["functions"]
        count = sum(item["todo"] is None for item in functions)
        result["crates"].append(dict(package=crate["package"], namespace=namespace,
                                     translated=count, blocked=len(functions) - count))
    for kind in ("functions", "derived", "instances"):
        for item in result[kind]:
            del item["code"]
    return result


def render(groups):
    files = {}
    locations = {}
    for filename, namespace, blocks in groups:
        parts = [f"namespace {namespace}"]
        line = 3
        for block in blocks:
            code = block["code"]
            parts.append(code)
            end = line + code.count("\n")
            if not block.get("todo"):
                for number in range(line, end + 1):
                    locations[filename, number] = block
            line = end + 2
        files[filename] = "\n\n".join(parts) + "\n"
    return files, locations


def check_workspace(pkg, groups, diagnostics):
    # Blood can reject a declaration, a lowered body, or a cross-crate use
    # even when rustc accepted the source. Track exact source ranges, including
    # helpers, and invalidate callers across the whole graph before rechecking.
    callers = defaultdict(list)
    for _, _, blocks in groups:
        for block in blocks:
            for target in block.get("calls", []):
                callers[target].append(block)

    while True:
        files, locations = render(groups)
        write_package(pkg, files)
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", pkg.parent / "db"],
            cwd=pkg, capture_output=True, timeout=600,
        )
        require(check.stdout.strip(), check.stderr.decode(errors="replace").strip()
                or "blood check produced no JSON")
        report = json.loads(check.stdout)
        if check.returncode == 0 and report["ok"]:
            return
        rejected = deque()
        headers = [diagnostic.splitlines()[0] for diagnostic in report["diagnostics"]]
        # A parse failure hides every other item in its file. Retry before
        # treating the resulting name resolution errors as independent gaps.
        syntax = [header for header in headers if "rejected syntax_error:" in header]
        for header in syntax or headers:
            # A duplicate binding can mention the first declaration as
            # "at byte N (file.blood)" before the actual source location.
            match = re.search(r"(?: at |\(in )([\w./-]+\.blood):(\d+):\d+", header)
            if not match:
                continue
            filename, line = match.groups()
            block = locations.get((filename, int(line)))
            if block is not None and not block.get("todo"):
                diagnostics.append(header)
                rejected.append((block, "blood check " + header.split(":", 1)[0]))
        # Never publish a package on an unrecognized diagnostic or tool error.
        require(rejected, f"workspace check failed: {report['diagnostics'][:3]}")
        while rejected:
            block, reason = rejected.popleft()
            if block.get("todo"):
                continue
            name = block.get("name", "declaration")
            block.update(todo=reason, code=f"// TODO {name}: {reason}")
            if "name" in block:
                block["verifiable"] = False
                rejected.extend((caller, f"blocked by {name}") for caller in callers[name])
