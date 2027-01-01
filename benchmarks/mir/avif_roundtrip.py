"""Decode AVIFs from a generated image package with an independent AV1 decoder."""

import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile


# Emit width, height, file length, original RGB samples and file bytes.
# Cover each supported size, then exercise neutral channels and extreme DCs.
DRIVER = r"""
namespace baport

pub fn main() needs { std.sys.Stdio } fails { std.sys.IoError } {
    let seed = 127u64
    for i in 0u64..72u64 {
        let w = if i < 64 { (i % 8) + 1 } else { 8u64 }
        let h = if i < 64 { (i / 8) + 1 } else { 8u64 }
        let mem = BaMirMemory { slots: [] }
        let pixels: Vec<u8> = []
        let solid: [u8; 8] = [0, 1, 126, 127, 128, 129, 130, 255]
        for j in 0u64..w * h * 3 {
            seed = (1664525 * seed + 1013904223) % 4294967296
            pixels.push(if i < 64 { (seed >> 24).to_u8() } else { solid[i - 64] })
        }
        let at = baMirAlloc(mut mem, 1)
        let src = baMirBytes(mut mem, pixels[..], true)
        let encoder = baMirRecord(mut mem, 0, [baMirScalar(at), baMirWords(10, 100)])
        let result = codecs__avif__encoder__AvifEncoder_W__write_image(mut mem, 0, encoder, src, baMirScalar(w), baMirScalar(h), baMirScalar(16))
        assert result.lo == 0
        let file = baMirStream(mem, baMirWords(at, mem.slots[at].count))
        let header: Vec<u8> = [w.to_u8(), h.to_u8()]
        baMirBoxU32(mut header, file.len())
        std.sys.Stdio.write_out(header[..])?
        std.sys.Stdio.write_out(pixels[..])?
        std.sys.Stdio.write_out(file[..])?
    }
}
"""


def compare(package):
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        for file in ("package.blood", "port.blood"):
            shutil.copyfile(package / file, root / file)
        (root / "main.blood").write_text(DRIVER)
        program = root / "write-avif"
        subprocess.run(["blood", "build", "baport.main", "--db", root / "avif.db",
                        "-o", program], cwd=root, check=True)
        data = subprocess.check_output([program], cwd=root)
        image = root / "frame.avif"
        worst = samples = 0
        for i in range(72):
            w, h = data[:2]
            expected_size = (1 + i % 8, 1 + i // 8) if i < 64 else (8, 8)
            if (w, h) != expected_size:
                raise ValueError(f"case {i} has the wrong input dimensions")
            n = int.from_bytes(data[2:6], "big")
            end = 6 + w * h * 3
            expected = data[6:end]
            encoded = data[end:end+n]
            data = data[end+n:]
            if not n or len(encoded) != n:
                raise ValueError(f"case {i} has a missing or truncated AVIF")
            image.write_bytes(encoded)
            pixels = subprocess.check_output([
                "ffmpeg", "-nostdin", "-loglevel", "error", "-c:v", "libdav1d",
                "-i", image, "-pix_fmt", "rgb24", "-f", "rawvideo", "-",
            ])
            diff = max(abs(a - b) for a, b in zip(expected, pixels, strict=True))
            if diff > 2 or (i >= 64 and diff):
                raise ValueError(f"case {i} ({w}x{h}) has a maximum error of {diff}")
            worst = max(worst, diff)
            samples += len(pixels)
        if data:
            raise ValueError("unexpected extra frames")
        print(f"72 frames, {samples} channels, maximum absolute error {worst}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", type=Path, help="generated image package")
    compare(parser.parse_args().port)
