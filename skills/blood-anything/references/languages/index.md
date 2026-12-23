# Source languages

These notes guide manual ports and adapter design. No compiler frontend for the source language is bundled.

- [Rust](rust.md)
- [C and C++](native.md)
- [Go](go.md)
- [Python, Ruby and PHP](dynamic.md)
- [JavaScript and TypeScript](web.md)
- [Java, Kotlin and C#](managed.md)
- [Swift](swift.md)

For other languages capture observable behavior through a small executable adapter. Check the original runtime's edge cases first. Pick a stable encoding for data that JSON loses.
