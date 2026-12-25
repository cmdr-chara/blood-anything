#!/usr/bin/env python3
"""Check that selected translated bodies are exercised by generated Blood tests.

A body is covered when its Blood symbol occurs in the test file, or when a
covered caller reaches it through the translator's recorded call graph.
"""

import argparse
import json
import re
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("translation", type=Path)
    parser.add_argument("tests", type=Path)
    parser.add_argument("expected", type=Path)
    args = parser.parse_args()

    data = json.loads(args.translation.read_text())
    entries = [
        entry
        for section in ("functions", "instances", "derived")
        for entry in data.get(section, [])
    ]
    calls = {}
    for entry in entries:
        calls.setdefault(entry["name"], [])
        for callee in entry.get("calls", []):
            if callee not in calls[entry["name"]]:
                calls[entry["name"]].append(callee)
    test_text = args.tests.read_text()

    expected = []
    for line in args.expected.read_text().splitlines():
        if not line.strip():
            continue
        rust, name = line.split("\t", 1)
        expected.append((rust, name))

    identifiers = set(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", test_text))
    covered = {name for name in calls if name in identifiers}
    changed = True
    while changed:
        changed = False
        for name, callees in calls.items():
            if name not in covered:
                continue
            for callee in callees:
                if callee in calls and callee not in covered:
                    covered.add(callee)
                    changed = True

    missing = [(rust, name) for rust, name in expected if name not in covered]
    for rust, name in missing:
        print(f"not covered: {rust} ({name})")
    if missing:
        raise SystemExit(1)
    print(f"covered {len(expected)} bodies")


if __name__ == "__main__":
    main()
