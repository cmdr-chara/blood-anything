# Whole application

1. Trace entry points, exposed operations, persistent formats, user-visible errors, protocols, configuration, subprocesses, native dependencies and supported targets. Inventory what tests miss. Group cycles into a single unit.
2. Keep a small table in the handoff with one row per capability. Include the reference path, adapter or native test, status, remaining original dependency and rollback. Record decisions that change compatibility. Use the best available project evidence before asking for missing requirements.
3. Prove the riskiest dependency on the intended target. Include packaging, startup and shutdown. Mark unbuildable features blocked. Avoid speculative changes to unrelated modules.
4. Choose a vertical slice that a user could exercise. Record the original, port leaf dependencies, compare, then switch the caller. Keep the previous path available until verified. A facade can route unfinished calls to the original. Prevent duplicate writes and never replay live payments or outbound messages.
5. For HTTP, start an isolated local server, use a fixed database snapshot and compare status, headers, body and resulting state. For GUI, compare screenshots and input behavior at the same scale, fonts, data and motion settings. Exercise keyboard, focus, accessibility, resizing, backgrounding and lifecycle. For libraries, test real consumers and exported ABI.
6. Rebuild from clean inputs, run all declared checks and inspect the final dependency graph. Exercise the candidate without the original installed. Verify installation, update, stored-data compatibility and rollback. Remove fallback code only within the authorized scope after parity. List untested targets explicitly.

A CLI adapter can summarize these checks. Keep assertions in the native harness so a missing assertion cannot be mistaken for a matched empty response.
