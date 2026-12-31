"""Link Cargo targets and verify the complete generated workspace."""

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
    externs = r'fn \w+\([^)]*\) -> (?:f(?:32|64)|BaAppleSinCos(?:32|64)) = "([^"]+)"'
    joined = "\n".join(files.values())
    symbols = sorted(set(re.findall(externs, joined)))
    if symbols:
        ffi = "    ffi: Ffi { symbols: " + json.dumps(symbols) + " }\n"
    elif re.search(r"(?m)^(?:pub |priv )?fn .*? needs \{ [^}]*\bstd\.Unsafe\b", joined):
        ffi = "    ffi: Ffi {}\n"
    else:
        ffi = ""
    (pkg / "package.blood").write_text(package_manifest("baport", ffi))
    for filename, text in files.items():
        path = pkg / filename
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)


def assemble_workspace(crates, skipped, pkg):
    result = dict(functions=[], derived=[], instances=[], diagnostics=[], crates=[],
                  skipped_packages=sorted(skipped), definitions=[])
    groups = {}
    for namespace, crate in sorted(crates.items()):
        # A file per Rust module with a shared namespace so private items and
        # generated helpers remain visible to other modules in the same crate.
        directory = namespace[3:]
        modules = {(): [dict(code=code) for code in crate["definitions"]]}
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
        for module, blocks in modules.items():
            filename = "/".join((directory, *module, "mod.blood"))
            require(filename.casefold() not in groups, f"module path collision: {filename}")
            groups[filename.casefold()] = (filename, namespace, blocks)

    check_workspace(pkg, groups.values())
    for namespace, crate in sorted(crates.items()):
        functions = crate["functions"]
        count = sum(item["todo"] is None for item in functions)
        result["crates"].append(dict(package=crate["package"], namespace=namespace,
                                     translated=count, blocked=len(functions) - count))
    result["tokens"] = token_estimate(result)
    for kind in ("functions", "derived", "instances"):
        for item in result[kind]:
            del item["code"]
    return result


def tokens(text):
    # Counts words, numbers and runs of symbols; long identifiers split.
    return sum(1 + (len(part) - 1) // 6 if part[0].isalnum() else 1
               for part in re.findall(r"[A-Za-z]+|[0-9]{1,3}|[^\w\s]{1,3}\n*|_|\n+", text))


def token_estimate(result):
    # The model tokens a hand port of the same functions would read and write.
    # Blocked functions, generated helpers and specializations do not count.
    source = {}
    written = 0
    for item in result["functions"]:
        if not item["todo"]:
            source[item["location"]] = item["source"]
            written += tokens(item["code"])
    for kind in ("functions", "derived", "instances"):
        for item in result.get(kind, []):
            item.pop("source", None)
    read = sum(tokens(text) for text in source.values())
    return dict(estimated_saved=read + written, rust_read=read, blood_written=written,
                note="estimate: translated functions only, no retries")


def check_workspace(pkg, groups):
    # A refusal is a translator error. Only rustc analysis can classify a
    # function as unsupported and propagate that decision to its callers.
    files = {}
    for filename, namespace, blocks in groups:
        parts = [f"namespace {namespace}", *(block["code"] for block in blocks)]
        files[filename] = "\n\n".join(parts) + "\n"
    write_package(pkg, files)
    check = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", pkg.parent / "db"],
        cwd=pkg, capture_output=True, timeout=600,
    )
    require(check.stdout.strip(), check.stderr.decode(errors="replace").strip()
            or "blood check produced no JSON")
    report = json.loads(check.stdout)
    require(check.returncode == 0 and report["ok"] and not report["diagnostics"],
            f"workspace check failed: {report['diagnostics'][:3]}")
