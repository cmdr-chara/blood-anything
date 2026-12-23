import sys
from pathlib import Path
from generated.bindings import Bridge

lib = "libba_bridge_shared.dylib" if sys.platform == "darwin" else "libba_bridge.so"
port = Bridge(Path(__file__).parent / "generated" / lib)
assert port.add(-1, 43) == 42
out = bytearray(3)
assert port.copy_bytes(b"a\x00bc", out) == 3 and out == b"a\x00b"
assert port.copy_bytes(b"", bytearray()) == 0
try:
    port.add(2**32, 0)
except ValueError:
    pass
else:
    raise AssertionError("an invalid i32 was accepted")
