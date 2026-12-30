"""Prepare immutable public source checkouts used by the integration tests."""

import argparse
import json
from pathlib import Path
import subprocess
import re
import tempfile

ROOT = Path(__file__).resolve().parents[1]
# Alias names are retained for existing regression tests. All revisions come
# from the same benchmark inventory that documents their expected behavior.
ALIASES = {
    "TheAlgorithms/Rust": ("BA_ALGORITHMS_CHECKOUT", "BA_ALGORITHMS_SOURCE", "THEALGORITHMS_CHECKOUT"),
    "rust-itertools/itertools": ("BA_ITERTOOLS_CHECKOUT", "ITERTOOLS_CHECKOUT", "ITERTOOLS_REPO"),
    "image-rs/image": ("BA_IMAGE_CHECKOUT",),
    "image-rs/imageproc": ("BA_IMAGEPROC_CHECKOUT",),
    "dtolnay/itoa": ("ITOA_CHECKOUT",),
    "dtolnay/ryu": ("RYU_CHECKOUT", "BLOOD_ANYTHING_RYU"),
    "rust-lang/regex": ("BA_REGEX_SOURCE",),
    "rust-lang/log": ("BLOOD_ANYTHING_LOG",),
    "serde-rs/json": ("BLOOD_ANYTHING_SERDE_JSON",),
}
MANIFEST_ALIASES = {"BLOOD_ANYTHING_RYU", "BLOOD_ANYTHING_LOG"}
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (ROOT / "skills/blood-anything/rustc/rust-toolchain.toml").read_text()
)[1]
# Standalone oracle crates explicitly request these versions before their
# first online translation. They cannot rely on another shard's Cargo cache.
ORACLE_DEPENDENCIES = {
    "anyhow": "=1.0.91",
    "rand": "=0.10.5",
    "memchr": "=2.8.4",
    "num-bigint": "=0.4.8",
    "num-traits": "=0.2.19",
}


def fetch(manifest, host):
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "cargo", "fetch", "--manifest-path", str(manifest),
         "--target", host], check=True,
    )


def fetch_oracles(host):
    with tempfile.TemporaryDirectory() as tmp:
        crate = Path(tmp)
        (crate / "src").mkdir()
        (crate / "src/lib.rs").write_text("")
        manifest = crate / "Cargo.toml"
        dependencies = "".join(f'{name} = "{version}"\n' for name, version in ORACLE_DEPENDENCIES.items())
        manifest.write_text('[package]\nname="ba-ci-oracles"\nversion="0.0.0"\nedition="2024"\n'
                            '[dependencies]\n' + dependencies, encoding="utf-8")
        fetch(manifest, host)


def git(path, *args):
    return subprocess.check_output(["git", "-C", str(path), *args], text=True).strip()


def prepare(root):
    revisions = json.loads((ROOT / "benchmarks/sources.json").read_text())
    root.mkdir(parents=True, exist_ok=True)
    version = subprocess.check_output(["rustup", "run", TOOLCHAIN, "rustc", "-vV"], text=True)
    host = next(line.split(": ", 1)[1] for line in version.splitlines() if line.startswith("host: "))
    env = {}
    for repo, names in ALIASES.items():
        revision = revisions[repo]
        dest = root / repo.split("/")[-1]
        if not dest.exists():
            dest.mkdir()
            git(dest, "init", "--quiet")
            git(dest, "config", "core.autocrlf", "false")
            git(dest, "remote", "add", "origin", f"https://github.com/{repo}.git")
            git(dest, "fetch", "--quiet", "--depth", "1", "origin", revision)
            git(dest, "checkout", "--quiet", "--detach", "FETCH_HEAD")
        if git(dest, "rev-parse", "HEAD") != revision:
            raise RuntimeError(f"{repo}: expected {revision}")
        print(f"{repo}: {revision}", flush=True)
        # Populate the registry for offline Rust oracles and create any
        # untracked fixture Cargo.lock files needed by their copied projects.
        fetch(dest / "Cargo.toml", host)
        for name in names:
            path = dest / "Cargo.toml" if name in MANIFEST_ALIASES else dest
            env[name] = path.resolve().as_posix()
    fetch_oracles(host)
    return env


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("root", type=Path)
    cli.add_argument("env_file", type=Path)
    args = cli.parse_args()
    env = prepare(args.root)
    with args.env_file.open("a", encoding="utf-8") as stream:
        for name, value in env.items():
            print(f"{name}={value}", file=stream)


if __name__ == "__main__":
    main()
