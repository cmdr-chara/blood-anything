"""Plan and migrate flat Rust module trees with separate verified artifacts."""

import concurrent.futures
import json
from pathlib import Path
import platform
import re
import secrets
import subprocess
import sys
import tempfile
from ba import digest, require, write
from syntax_tree import parser, field, text
from rust_ast import kids, name, public, Module
import bridge
import translate

HERE = Path(__file__).parent


def tree(root):
    require(root.is_dir(), "expected a Rust source directory")
    files = sorted(root.glob("*.rs"))
    require(
        0 < len(files) <= 128
        and all(not p.is_symlink() and p.is_file() and p.stat().st_size <= 1024**2 for p in files),
        "expected 1..128 regular Rust files up to 1 MiB",
    )
    return {p.stem: p.read_bytes() for p in files}


def nodes(n):
    todo = [n]
    while todo:
        n = todo.pop()
        yield n
        todo.extend(reversed(kids(n)))


def scan(data):
    graph = {}
    exports = {}
    edits = {}
    reasons = {}
    modules = set()
    for key, raw in data.items():
        graph[key] = set()
        exports[key] = []
        edits[key] = []
        try:
            require(
                re.fullmatch(bridge.ID, key) and key not in {"bindings", "original"},
                "unsupported module name",
            )
            root = parser("rust").parse(raw).root_node
            require(not root.has_error, "invalid syntax")
            for item in kids(root):
                if item.type == "mod_item":
                    require(
                        key == "lib" and public(item) and not field(item, "body"),
                        "only pub mod file; in lib.rs",
                    )
                    modules.add(name(item))
                    edits[key].append((item.start_byte, item.end_byte, b""))
                    continue
                require(
                    item.type in {"function_item", "struct_item", "enum_item"},
                    "unsupported " + item.type,
                )
                if item.type == "function_item" and public(item):
                    exports[key].append(name(item))
                for n in nodes(item):
                    if n.type != "call_expression":
                        continue
                    f = field(n, "function")
                    m = re.fullmatch(
                        r"(?:crate::|super::)?([a-z][a-z0-9_]*)::([a-z][a-z0-9_]*)",
                        text(f),
                    )
                    if m and m[1] not in ("self", "std"):
                        dep, fn = m.groups()
                        require(dep != "lib", "lib is the crate root")
                        graph[key].add(dep)
                        edits[key].append((f.start_byte, f.end_byte, fn.encode()))
        except ValueError as e:
            reasons[key] = str(e)
    for k in graph:
        if "lib" in graph and k != "lib" and k not in modules:
            reasons[k] = "not declared as a public module in lib.rs"
        missing = graph[k] - data.keys()
        if k == "lib":
            missing |= modules - data.keys()
        if missing:
            reasons[k] = "missing modules " + str(sorted(missing))
    if "lib" in reasons:
        for k in graph:
            reasons.setdefault(k, "invalid crate root")
    return graph, exports, edits, reasons


def closure(graph, key):
    result = []
    active = set()

    def visit(k):
        require(k not in active, "cyclic dependency at " + k)
        if k in result:
            return
        active.add(k)
        for dep in sorted(graph[k]):
            visit(dep)
        active.remove(k)
        result.append(k)

    visit(key)
    return result


def sources(key, order, data, edits):
    flat = []
    original = []
    for k in order:
        raw = data[k]
        local = raw
        for start, end, value in reversed(sorted(edits[k])):
            local = local[:start] + value + local[end:]
            if not value:
                raw = raw[:start] + raw[end:]
        flat.append(local.decode())
        original.append(
            raw.decode() if k == "lib" else "pub mod " + k + " {\n" + raw.decode() + "\n}"
        )
    return "\n".join(flat), "\n".join(original)


def fingerprint(path):
    files = sorted(path.rglob("*"))
    require(not any(f.is_symlink() for f in files), "linked artifact")
    return digest(
        json.dumps(
            [(str(f.relative_to(path)), digest(f.read_bytes())) for f in files if f.is_file()]
        ).encode()
    )


def migrate(data, root, target, row, flat, original, count, bench, edges, version):
    key = row["unit"]
    inputs = [(k, digest(data[k])) for k in row["closure"]]
    config = json.dumps([version, inputs, count, bench, edges])
    stamp = digest(config.encode())
    folder = target / stamp
    require(not folder.is_symlink(), "linked artifact directory")
    if folder.exists():
        receipt = folder / "receipt.json"
        require(
            not receipt.is_symlink() and not (folder / "package").is_symlink(),
            "linked cache",
        )
        meta = json.loads(receipt.read_text())
        require(
            meta["key"] == stamp and meta["hash"] == fingerprint(folder / "package"),
            "modified cache, use a fresh target",
        )
        return dict(status="cached", artifact=stamp, samples=meta["samples"])
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        stage = Path(tmp) / "artifact"
        stage.mkdir()
        src = stage / "flat.rs"
        src.write_text(flat, encoding="utf-8")
        pkg = stage / "package"
        # Parsing is done in the planning thread. Only independent builds run concurrently.
        functions = row.pop("_functions")
        port = row.pop("_port")
        seed = secrets.randbits(63)
        require(len(functions) * count <= 5000, "too many verification cases")
        bridge.generate(src, pkg, interface=functions, batch=True)
        (pkg / "port.blood").write_text(port, encoding="utf-8")
        prefix = "" if key == "lib" else key + "::"
        public = {k: functions[k] for k in row["exports"]}
        translate.verify(pkg, original, public, count, seed, prefix, bench, edges, True)
        require(tree(root) == data, "source changed")
        samples = len(public) * count
        write(
            stage / "receipt.json",
            dict(
                key=stamp,
                hash=fingerprint(pkg),
                seed=seed,
                samples=samples,
                inputs=inputs,
                toolchain=version,
            ),
        )
        stage.rename(folder)
    return dict(status="verified", artifact=stamp, samples=samples)


def workspace(a):
    root = a.root.resolve()
    data = tree(root)
    graph, exports, edits, reasons = scan(data)
    work = []
    rows = []
    target = a.output
    require(1 <= a.jobs <= 8 and 1 <= a.count <= 1000, "invalid limits")
    if target:
        require(
            target.resolve() != root and not root.is_relative_to(target.resolve()),
            "use a dedicated output directory",
        )
        require(
            not target.is_symlink() and not (target / "report.json").is_symlink(),
            "linked output",
        )
        target.mkdir(parents=True, exist_ok=True)
        marker = target / ".ba-cache"
        require(not marker.is_symlink(), "invalid cache marker")
        if not marker.exists():
            require(not any(target.iterdir()), "use an empty output directory")
            marker.write_text("workspace-1")
        require(marker.read_text() == "workspace-1", "unknown cache format")
        version = [
            platform.platform(),
            platform.machine(),
            sys.version,
            digest(b"".join(p.read_bytes() for p in sorted(HERE.glob("*.py")))),
        ]
        for cmd in (["rustc", "-vV"], ["blood", "--version"]):
            version.append(subprocess.check_output(cmd, text=True, timeout=10).strip())
    for k in data:
        row = dict(unit=k, depends=sorted(graph[k]), exports=exports[k])
        rows.append(row)
        try:
            if k in reasons:
                raise ValueError(reasons[k])
            order = closure(graph, k)
            row["closure"] = order
            for dep in order:
                require(dep not in reasons, "blocked dependency " + dep)
            if not exports[k]:
                require(
                    k == "lib" and not sources(k, [k], data, edits)[0].strip(),
                    "no public function",
                )
                row.update(status="index")
                continue
            flat, original = sources(k, order, data, edits)
            mod = Module(flat)
            row.update(status="planned")
            if target:
                row.update(_functions=mod.exports, _port=mod.code())
                work.append((row, flat, original))
        except (ValueError, KeyError, RecursionError) as e:
            row.update(status="blocked", reason=str(e))

    def build(task):
        row, flat, orig = task
        try:
            row.update(
                migrate(
                    data,
                    root,
                    target,
                    row,
                    flat,
                    orig,
                    a.count,
                    a.bench,
                    a.edges,
                    version,
                )
            )
        except (
            OSError,
            ValueError,
            KeyError,
            TypeError,
            subprocess.SubprocessError,
        ) as e:
            row.update(status="failed", reason=str(e)[-500:])
        finally:
            row.pop("_functions", None)
            row.pop("_port", None)

    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        list(pool.map(build, work))
    require(data == tree(root), "inputs changed during run")
    total = sum(r["status"] != "index" for r in rows)
    passed = sum(r["status"] in ("cached", "verified") for r in rows)
    report = dict(
        files=rows,
        verified_units=passed,
        total_units=total,
        verified_percent=round(100 * passed / total, 2) if total else None,
        scope="top-level Rust units, not behavioral coverage",
    )
    if target:
        write(target / "report.json", report)
    print(json.dumps(report))
    if target and (not total or passed != total):
        sys.exit(1)
