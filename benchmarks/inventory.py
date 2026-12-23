"""Time Rust syntax inventory over pinned source trees without running their code."""

import argparse
import collections
import json
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import time
from importlib.metadata import version

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts"))
from syntax_tree import parser, field, text
from rust_ast import Module


def measure(files):
    counts = collections.Counter()
    grammar = parser("rust")
    for data in files:
        root = grammar.parse(data).root_node
        counts["syntax_errors"] += int(root.has_error)
        todo = [root]
        while todo:
            node = todo.pop()
            if node.type == "function_item":
                counts["functions"] += 1
                params = field(node, "parameters")
                if params and field(node, "return_type") and not field(node, "type_parameters"):
                    counts["returning"] += 1
            todo.extend(node.named_children)
    return dict(counts)


def candidates(files):
    result = []
    grammar = parser("rust")
    for path, data in files.items():
        for n in grammar.parse(data).root_node.named_children:
            if n.type != "function_item" or not text(n).startswith("pub fn "):
                continue
            try:
                mod = Module(text(n))
            except (ValueError, RecursionError, AttributeError):
                continue
            result.append([path, *mod.exports])
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("clones", type=Path)
    p.add_argument("output", type=Path)
    a = p.parse_args()
    projects = json.loads(Path(__file__).with_name("sources.json").read_text())
    out = dict(
        arch=platform.machine(),
        os=platform.system(),
        python=platform.python_version(),
        grammar=version("tree-sitter-rust"),
        projects=[],
    )
    for repo, sha in projects.items():

        def git(*args):
            return subprocess.check_output(
                ["git", "-C", str(a.clones / repo.split("/")[-1]), *args]
            )

        listing = git("ls-tree", "-rlz", sha).split(b"\0")
        entries = []
        for entry in listing:
            if not entry.endswith(b".rs"):
                continue
            meta, path = entry.split(b"\t", 1)
            mode, kind, oid, size = meta.split()
            if mode.startswith(b"100") and int(size) <= 1024**2:
                entries.append((oid, path.decode()))
        raw = subprocess.check_output(
            ["git", "-C", str(a.clones / repo.split("/")[-1]), "cat-file", "--batch"],
            input=b"".join(k + b"\n" for k, _ in entries),
        )
        files = {}
        pos = 0
        for oid, path in entries:
            end = raw.index(b"\n", pos)
            key, kind, size = raw[pos:end].split()
            if key != oid or kind != b"blob":
                raise ValueError("unexpected git object")
            files[path] = raw[end + 1 : end + 1 + int(size)]
            pos = end + 2 + int(size)
        counts = measure(files.values())
        times = []
        for _ in range(3):
            start = time.perf_counter_ns()
            if counts != measure(files.values()):
                raise ValueError("unstable inventory")
            times.append(round((time.perf_counter_ns() - start) / 1e6, 3))
        possible = candidates(files)
        print(repo, len(files), counts, len(possible), flush=True)
        out["projects"].append(
            dict(
                repo=repo,
                sha=sha,
                files=len(files),
                **counts,
                times_ms=times,
                median_ms=statistics.median(times),
                isolated_ast_candidates=possible,
            )
        )
    with a.output.open("x") as f:
        json.dump(out, f, indent=2)
        f.write("\n")


if __name__ == "__main__":
    main()
