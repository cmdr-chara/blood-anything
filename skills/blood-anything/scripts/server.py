"""Blood Anything MCP server. One local project per stdio session."""

import argparse
import asyncio
import json
import os
from pathlib import Path
import signal
import sys
from typing import Literal

HERE = Path(__file__).resolve().parent
SKILL = HERE.parent


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("project", type=Path)
    p.add_argument("--allow-write", action="store_true", help="enable init and FFI generation")
    p.add_argument(
        "--allow-run",
        action="store_true",
        help="trust the project to run arbitrary local code",
    )
    args = p.parse_args()
    root = args.project.resolve(strict=True)
    if not root.is_dir():
        p.error("project must be a directory")
    try:
        from mcp.server.fastmcp import FastMCP
    except ImportError:
        p.error("install the optional MCP dependency from requirements-mcp.txt")
    server = FastMCP(
        "blood-anything",
        instructions="Use scan and plan first. Inspect source and commands before execution.",
    )
    lock = asyncio.Lock()

    def local(value, *, new=False):
        rel = Path(value)
        if rel.is_absolute() or ".." in rel.parts or not rel.parts:
            raise ValueError("use project-relative paths")
        path = root
        for part in rel.parts:
            path = path / part
            if path.is_symlink() or part == ".git":
                raise ValueError("symlink and .git paths are not supported")
        if not path.resolve().is_relative_to(root):
            raise ValueError("outside project")
        if new and path.exists():
            raise ValueError("target exists")
        return path

    async def invoke(action, *params):
        async with lock:
            proc = await asyncio.create_subprocess_exec(
                sys.executable,
                "-I",
                str(HERE / "ba.py"),
                action,
                *map(str, params),
                cwd=root,
                stdin=asyncio.subprocess.DEVNULL,
                stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.PIPE,
                start_new_session=os.name == "posix",
            )
            try:
                out, err = await asyncio.wait_for(proc.communicate(), timeout=600)
            except (asyncio.CancelledError, asyncio.TimeoutError):
                if proc.returncode is None:
                    try:
                        if os.name == "posix":
                            os.killpg(proc.pid, signal.SIGKILL)
                        else:
                            proc.kill()
                    except ProcessLookupError:
                        pass
                await proc.wait()
                raise
            if proc.returncode:
                raise ValueError((err or out)[-4096:].decode(errors="replace"))
            if len(out) > 1024 * 1024:
                raise ValueError("result exceeds 1 MiB, use local CLI")
            return out.decode(errors="replace")

    @server.resource("skill://blood-anything/SKILL.md", mime_type="text/markdown")
    def guide() -> str:
        """Migration workflow."""
        return (SKILL / "SKILL.md").read_text(encoding="utf-8")

    def add_reference(path):
        @server.resource(
            "skill://blood-anything/" + path.relative_to(SKILL).as_posix(),
            name=path.stem,
            mime_type="text/markdown",
        )
        def reference() -> str:
            return path.read_text(encoding="utf-8")

    for path in sorted((SKILL / "references").rglob("*.md")):
        add_reference(path)

    @server.prompt()
    def migrate(unit: str) -> str:
        """Plan a reversible migration of one unit."""
        return (
            f"Inspect {unit} in the configured project. Read skill://blood-anything/SKILL.md. "
            "Consult skill://blood-anything/references/idioms.md for view state, validation "
            "and parsing patterns. "
            "Identify the original behavior, design cases and port the smallest testable unit. "
            "Report coverage and differences. Do not silently replace baselines."
        )

    @server.tool()
    async def scan() -> dict[str, object]:
        """Count source files in this project without running its code."""
        return json.loads(await invoke("scan", root))

    @server.tool()
    def plan() -> dict[str, object]:
        """Summarize declared units and case counts without returning inputs or commands."""
        data = json.loads(local(".blood-anything/plan.json").read_text(encoding="utf-8"))
        return {"units": {name: len(unit["cases"]) for name, unit in data["units"].items()}}

    def options(unit):
        return ["--unit=" + unit] if unit is not None else []

    def inspect_tool(action, description):
        async def inspect_project() -> dict[str, object]:
            return json.loads(await invoke(action, root))

        server.tool(name=action, description=description)(inspect_project)

    for action, description in {
        "analyze": "Rank source files by static risk and size. No execution.",
        "projects": "Find project manifests.",
        "doctor": "Check available tool names on PATH.",
        "map": "List migration artifacts and selected implementations.",
        "obligations": "Identify possible gaps in declared cases.",
        "cases": "Show case IDs and input sizes.",
        "log": "Read local selection history.",
    }.items():
        inspect_tool(action, description)

    @server.tool()
    async def report() -> str:
        """Render a Markdown summary of saved evidence."""
        return await invoke("report", root)

    @server.tool()
    async def contract(unit: str | None = None) -> str:
        """Check saved recording structure and plan compatibility without execution."""
        return await invoke("contract", root, *options(unit))

    @server.tool()
    async def worth_it(share: float, speedup: float) -> dict[str, object]:
        """Estimate application speedup from workload fraction and local speedup."""
        return json.loads(await invoke("worth-it", root, "--share", share, "--speedup", speedup))

    @server.tool()
    async def app_inspect(trace: str) -> dict[str, object]:
        """Count sanitized offline requests and response statuses."""
        return json.loads(await invoke("app-inspect", root, "--trace", local(trace)))

    @server.tool()
    async def workspace_plan(source: str) -> dict[str, object]:
        """Plan top-level Rust modules without compiling them."""
        return json.loads(await invoke("workspace", local(source)))

    if args.allow_write:

        @server.tool()
        async def seal_verification(
            action: Literal["approve", "freeze"], source: str, sha256: str, target: str
        ) -> dict[str, object]:
            """After explicit user approval of this digest, seal a contract draft or program spec."""
            return json.loads(
                await invoke(
                    action, local(source), "--sha256", sha256, "--output", local(target, new=True)
                )
            )

        @server.tool()
        async def init() -> str:
            """Create the initial project plan and handoff. Refuses existing state."""
            return await invoke("init", root)

        @server.tool()
        async def translate(source: str, target: str, ast: bool = False) -> dict[str, object]:
            """Translate standalone Rust numeric functions into a fresh Blood package without execution."""
            return json.loads(
                await invoke(
                    "translate",
                    local(source),
                    local(target, new=True),
                    *(["--ast"] if ast else []),
                )
            )

        @server.tool()
        async def app_port(source: str, target: str) -> dict[str, object]:
            """Generate a desktop and web source tree from a supported JSX component."""
            return json.loads(await invoke("app", local(source), local(target, new=True)))

        @server.tool()
        async def bridge(source: str, target: str, batch: bool = False) -> dict[str, object]:
            """Generate an FFI package from a relative .rs or .blood path into a new directory."""
            src = local(source)
            if not src.is_file() or src.stat().st_size > 1024 * 1024:
                raise ValueError("expected a regular source file under 1 MiB")
            return json.loads(
                await invoke(
                    "bridge",
                    src,
                    local(target, new=True),
                    *(["--batch"] if batch else []),
                )
            )

    if args.allow_run:

        @server.tool()
        async def go(runs: int = 30) -> str:
            """Record missing baselines, benchmark, and gate all trusted adapters."""
            if not 2 <= runs <= 200:
                raise ValueError("invalid run count")
            return await invoke("go", root, "--runs", runs)

        @server.tool()
        async def hotspots(unit: str) -> str:
            """Rank Python or Node project functions on recorded inputs and check profiled output."""
            return await invoke("hotspots", root, *options(unit))

        @server.tool()
        async def profile(unit: str) -> str:
            """Verify and measure wall time, CPU time and peak RSS for trusted adapters."""
            return await invoke("profile", root, *options(unit))

        @server.tool()
        async def drift(unit: str) -> str:
            """Replay the trusted original against its recording."""
            return await invoke("drift", root, *options(unit))

        @server.tool()
        async def fuzz(unit: str, seed: int = 0, count: int = 50) -> str:
            """Mutate stdin and minimize differences for trusted, side-effect-free adapters."""
            if not 1 <= count <= 500:
                raise ValueError("invalid sample count")
            return await invoke("fuzz", root, *options(unit), "--seed", seed, "--count", count)

        @server.tool()
        async def replay(unit: str) -> str:
            """Replay a saved fuzz failure."""
            return await invoke("replay", root, *options(unit))

        @server.tool()
        async def app_replay(unit: str, trace: str) -> str:
            """Compare trusted local adapters against saved offline responses."""
            return await invoke("app-replay", root, *options(unit), "--trace", local(trace))

        @server.tool()
        async def explore(unit: str, depth: int = 2) -> str:
            """Compare bounded sequences of operations using trusted JSON-array adapters."""
            return await invoke("explore", root, *options(unit), "--depth", depth)

        @server.tool()
        async def shadow(unit: str, trace: str) -> str:
            """Compare trusted adapters on a local JSONL corpus."""
            return await invoke("shadow", root, *options(unit), "--trace", local(trace))

        if args.allow_write:

            @server.tool()
            async def verify_port(
                port: str,
                action: Literal["verify", "infer", "calibrate", "mutate"] = "verify",
                source: str | None = None,
                cases: str | None = None,
                function: str | None = None,
                exhaustive: tuple[int, int] | None = None,
                boundaries: bool = False,
                thresholds: list[int] | None = None,
                shuffle: int | None = None,
                contracts: str | None = None,
                spec: str | None = None,
                against: str | None = None,
                limit: int | None = None,
                strict: bool = False,
                output: str | None = None,
                check_report: str | None = None,
            ) -> dict[str, object]:
                """Rebuild trusted Blood in isolation. Use project-relative paths, including the second compiler."""
                params: list[Path | str | int] = [local(port)]
                for flag, value in (
                    ("--source", source),
                    ("--cases", cases),
                    ("--contracts", contracts),
                    ("--spec", spec),
                    ("--against", against),
                    ("--check-report", check_report),
                    ("--output", output),
                ):
                    if value is not None:
                        params.extend([flag, local(value, new=flag == "--output")])
                if function is not None:
                    params.append("--function=" + function)
                if exhaustive is not None:
                    params.extend(["--exhaustive", *exhaustive])
                for point in thresholds or []:
                    params.extend(["--threshold", point])
                if shuffle is not None:
                    params.extend(["--shuffle", shuffle])
                if limit is not None:
                    params.extend(["--limit", limit])
                if boundaries:
                    params.append("--boundaries")
                if strict:
                    params.append("--strict")
                return json.loads(await invoke(action, *params))

            @server.tool()
            async def app_build(
                source: str, target: str, desktop: bool = False, mobile: bool = False
            ) -> dict[str, object]:
                """Build a trusted JSX port as WebAssembly with optional native desktop and mobile hosts."""
                return json.loads(
                    await invoke(
                        "app",
                        local(source),
                        local(target, new=True),
                        "--web",
                        *(["--desktop"] if desktop else []),
                        *(["--mobile"] if mobile else []),
                    )
                )

            @server.tool()
            async def workspace_build(
                source: str,
                target: str,
                jobs: int = 1,
                count: int = 32,
                bench: bool = False,
                edges: bool = False,
            ) -> dict[str, object]:
                """Build trusted Rust modules with checked incremental artifacts."""
                out = await invoke(
                    "workspace",
                    local(source),
                    "--output",
                    local(target),
                    "--jobs",
                    jobs,
                    "--count",
                    count,
                    *(["--bench"] if bench else []),
                    *(["--edges"] if edges else []),
                )
                return json.loads(out.strip().splitlines()[-1])

            @server.tool()
            async def translate_verify(
                source: str,
                target: str,
                count: int = 32,
                ast: bool = False,
                bench: bool = False,
            ) -> dict[str, object]:
                """Translate, compile and compare trusted Rust and Blood functions."""
                output = await invoke(
                    "translate",
                    local(source),
                    local(target, new=True),
                    "--verify",
                    "--count",
                    count,
                    *(["--ast"] if ast else []),
                    *(["--bench"] if bench else []),
                )
                return json.loads(output.strip().splitlines()[-1])

            @server.tool()
            async def migrate_unit(
                source: str, target: str, bench: bool = False
            ) -> dict[str, object]:
                """Try built-in translators and verify the resulting package. No external agent."""
                return json.loads(
                    await invoke(
                        "migrate",
                        local(source),
                        local(target, new=True),
                        *(["--bench"] if bench else []),
                    )
                )

            @server.tool()
            async def handoff(unit: str, target: str) -> str:
                """Verify a trusted binary in an empty directory and export it with a receipt."""
                await invoke("handoff", root, *options(unit), "--output", local(target, new=True))
                return "Verified " + target

            @server.tool()
            async def enable(unit: str) -> str:
                """Gate and select Blood for the CLI router."""
                return await invoke("enable", root, *options(unit))

            @server.tool()
            async def disable(unit: str) -> str:
                """Return the CLI router to the original."""
                return await invoke("disable", root, *options(unit))

        @server.tool()
        async def record(unit: str | None = None) -> str:
            """Run trusted original commands twice and save fresh baselines. Never replaces existing ones."""
            return await invoke("record", root, *options(unit))

        @server.tool()
        async def diff(unit: str | None = None) -> str:
            """Run both trusted adapters and compare with recordings."""
            return await invoke("diff", root, *options(unit))

        @server.tool()
        async def bench(unit: str | None = None, runs: int = 30) -> str:
            """Benchmark trusted commands in alternating order. Save raw JSON in project state."""
            if not 2 <= runs <= 200:
                raise ValueError("runs must be between 2 and 200")
            return await invoke("bench", root, *options(unit), "--runs", runs)

        @server.tool()
        async def gate() -> str:
            """Replay the plan and exercise fresh and private cases on trusted programs."""
            return await invoke("gate", root)

        @server.tool()
        async def bridge_build(target: str) -> str:
            """Compile a trusted generated directory into native libraries with Blood."""
            return await invoke("bridge", local(target), "--build")

    from port_mcp import register

    register(server, args, local, invoke)
    server.run(transport="stdio")


if __name__ == "__main__":
    main()
