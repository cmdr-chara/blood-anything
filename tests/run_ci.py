"""Run every discovered unittest across deterministic matrix shards."""

import argparse
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))


def flatten(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from flatten(item)
        else:
            yield item


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--shard", type=int, required=True)
    cli.add_argument("--shards", type=int, required=True)
    cli.add_argument("--list", action="store_true", help="print the selected test IDs without running")
    args = cli.parse_args()
    if not 0 <= args.shard < args.shards:
        cli.error("require 0 <= shard < shards")
    tests = list(flatten(unittest.defaultTestLoader.discover(str(ROOT / "tests"))))
    selected = tests[args.shard::args.shards]
    if not selected:
        cli.error("empty test shard")
    print(f"Shard {args.shard + 1}/{args.shards}: {len(selected)} of {len(tests)} tests", flush=True)
    if args.list:
        for test in selected:
            print(test.id())
        return 0
    result = unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(selected))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    sys.exit(main())
