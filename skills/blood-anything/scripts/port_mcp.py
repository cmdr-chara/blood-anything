"""Expose function conversion and verified caller changes on the project MCP server."""

import json
import re


def register(server, flags, local, invoke):
    def name(value):
        if not re.fullmatch(r"[A-Za-z_]\w*", value, re.ASCII):
            raise ValueError("expected a function name")
        return value

    @server.tool()
    async def function_plan(
        source: str, function: str | None = None, types: str | None = None
    ) -> dict[str, object]:
        """Inspect Ruby, Go or Bash functions. C requires run access for Clang."""
        path = local(source)
        if path.suffix == ".c" and not flags.allow_run:
            raise ValueError("C planning runs Clang, start with --allow-run")
        options = []
        if function:
            options.append("--function=" + name(function))
        if types:
            options.append("--types=" + types)
        return json.loads(await invoke("plan", path, *options, "--json"))

    if flags.allow_write:

        @server.tool()
        async def bridge_regenerate(target: str, update_signatures: bool = False) -> dict[str, object]:
            """Restore bindings or adopt changed standalone signatures and remove stale libraries."""
            local(target + "/bridge.json")
            local(target + "/port.blood")
            flags = ["--update-signatures"] if update_signatures else []
            return json.loads(await invoke("bridge", local(target), "--regenerate", *flags))

    if flags.allow_run:

        @server.tool()
        async def function_compare(
            source: str,
            function: str,
            cases: str,
            against: str | None = None,
            target_function: str | None = None,
        ) -> dict[str, object]:
            """Run trusted JSON function cases. With a second source, require equal observations."""
            options = ["--cases", local(cases)]
            if against:
                options += ["--against", local(against)]
            if target_function:
                options.append("--target-function=" + name(target_function))
            result = json.loads(await invoke("function", local(source), name(function), *options))
            return result if against else {"observations": result}

    if flags.allow_run and flags.allow_write:

        @server.tool()
        async def function_convert(
            source: str,
            function: str,
            target: str,
            cases: str,
            types: str | None = None,
            port: str | None = None,
        ) -> dict[str, object]:
            """Build a fresh Blood worker and compare it to a trusted source."""
            options = ["--cases", local(cases)]
            if types:
                options.append("--types=" + types)
            if port:
                options += ["--port", local(port)]
            return json.loads(
                await invoke(
                    "convert",
                    local(source),
                    name(function),
                    local(target, new=True),
                    *options,
                    "--json"
                )
            )

        @server.tool()
        async def caller_activate(
            source: str, function: str, worker: str, cases: str, shadow: bool = False
        ) -> dict[str, object]:
            """Check and replace a pure Python or JS function. Shadow keeps the original result."""
            return json.loads(
                await invoke(
                    "activate",
                    local(source),
                    name(function),
                    local(worker),
                    "--cases",
                    local(cases),
                    *(["--shadow"] if shadow else [])
                )
            )

        @server.tool()
        async def caller_restore(source: str) -> dict[str, object]:
            """Restore the previous caller if the switched file is still intact."""
            return json.loads(await invoke("restore", local(source)))
