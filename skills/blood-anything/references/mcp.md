# MCP over stdio

Use Python 3.10+ and install the optional SDK into a dedicated environment. From the repository root:

```sh
python3 -m venv .venv
.venv/bin/python -m pip install -r skills/blood-anything/requirements-mcp.txt
.venv/bin/python skills/blood-anything/scripts/ba.py mcp /absolute/project
```

Connect an MCP stdio client. The process waits for JSON-RPC on stdin. Replace the three paths in this example. Do not start the process manually when the client launches it.

```json
{
  "mcpServers": {
    "blood-anything": {
      "command": "/absolute/repo/.venv/bin/python",
      "args": ["/absolute/repo/skills/blood-anything/scripts/ba.py", "mcp", "/absolute/project"]
    }
  }
}
```

Each server instance binds one project at startup. The SDK handles initialization, tools, resources and prompts. Read the migration guide at `skill://blood-anything/SKILL.md` and list resources for the reference documents. Use the `migrate` prompt with a unit name.

| Startup flag | Additional tools | Behavior |
| --- | --- | --- |
| None | scan, plan, analyze, projects, doctor, map, obligations, cases, log, report, contract, worth_it, app_inspect, workspace_plan, function_plan | Read-only inspection. C planning needs run access for Clang |
| --allow-write | init, bridge, translate, app_port, bridge_regenerate, seal_verification | Create state, generate files or replace generated bindings |
| --allow-run | record, diff, bench, gate, bridge_build, go, profile, hotspots, drift, fuzz, replay, shadow, explore, app_replay, function_compare | Run trusted programs or compile code. Can also write recordings, results and build artifacts |
| Both flags | enable, disable, handoff, translate_verify, migrate_unit, workspace_build, app_build, function_convert, caller_activate, caller_restore, verify_port | Verify workers, switch callers and export executables |

Use workspace_plan with a project-relative source directory. Use workspace_build on trusted sources with a dedicated cache directory and inspect report.json after a failed run. Both require the optional grammar packages in the server environment. The bridge tool accepts batch=true for unary numeric Rust slice wrappers. Read [workspace.md](workspace.md) for scope and examples.

Append flags as separate args. For trusted projects, combine the two flags to expose all tools. Restart after changing flags. There is no tool to escalate access or replace a recording. The native compiler and linker must be on the server's PATH.

For [function conversion](conversion.md), install requirements-ast.txt in the server environment. Call function_plan with `{"source":"width.rb","function":"width","types":"str,i64->i64"}`. Add `"target":"ruby-port","cases":"widths.json"` for function_convert. Call function_compare with `{"source":"caller.py","function":"width","cases":"widths.json","against":"ruby-port"}`. Omit against to return observations. Call caller_activate with the same source, function, cases and `"worker":"ruby-port","shadow":true`. Call caller_restore with `{"source":"caller.py"}`. For an existing FFI directory call bridge_regenerate with `{"target":"generated"}`.

Use `verify_port` with `{"port":"verified","action":"mutate","limit":8,"strict":true,"output":"evidence"}` for mutation testing. Actions include `verify`, `calibrate`, `mutate` and `infer`. Use project-relative paths for cases, contracts, frozen specs, reports and the optional second compiler. Supply `exhaustive` as a two-integer array and `thresholds` as an integer list. See [verification](verification.md).

To propose contracts, call `verify_port` with `{"port":"verified","action":"infer","output":"draft.json"}`. Only after explicit user approval of the document and its digest, call `seal_verification` with action `approve`, source `draft.json`, the reviewed `sha256` and a new target such as `rules.lock`. Pass that target as `contracts` to `verify_port`. Use action `freeze` for [new programs](new-app.md) and pass the lock as `spec`.

Example sequence with both flags:

1. Call scan, then init if the project has no plan. Review the plan locally and fill in adapter commands.
2. Call bridge with `{"source":"math.blood","target":"generated"}`.
3. Inspect the package. Call bridge_build with `{"target":"generated"}`.
4. Link a host program, then call record, diff and bench with `{"unit":"parser"}`. Gate takes no arguments.

The server refuses absolute, parent, .git and symlink paths for bridge tools. This is not a sandbox. A project can contain arbitrary commands and native build scripts. A generated directory is ordinary source code. Review it before enabling execution. Run in an isolated environment for untrusted projects. Calls are serialized for subprocess tools. Each operation has a 600-second limit and returns at most 1 MiB of CLI output. Check files on disk for full benchmarks.

Use translate with source and target for an uncompiled draft. Use translate_verify with the same arguments and optional count for trusted native verification. Start live-http from the CLI to control the listener lifetime. See [automation](automation.md).

For [advanced migration](advanced.md), set ast on translate or translate_verify. Set bench on translate_verify or migrate_unit for per-export timings. The server never accepts an external agent command. Use hotspots for trusted Python and Node scripts. The gate sends additional generated inputs.
