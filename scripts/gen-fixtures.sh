#!/usr/bin/env bash
# Regenerates every decoder and palette test fixture under tests/fixtures.
# Deterministic and idempotent: rerunning produces identical bytes.
# Needs: magick (ImageMagick 7 with WebP), cjpeg, djpeg, python3.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FX="$ROOT/tests/fixtures"
mkdir -p "$FX"
cd "$FX"

PNGOPTS=(-define png:exclude-chunks=date,time +set date:create +set date:modify)

# Copy wraith's templates.
TPL_SRC="$ROOT/../wraith/wal/.config/wal/templates"
if [ -d "$TPL_SRC" ]; then
  mkdir -p wraith-templates
  cp "$TPL_SRC"/* wraith-templates/
fi
[ -d wraith-templates ] || { echo "missing wraith-templates" >&2; exit 1; }

ppm() { # ppm <src> <dst>: 8-bit RGB P6, alpha composited over black
  magick "$1" -background black -alpha remove -alpha off -depth 8 \
    -colorspace sRGB -type TrueColor "PPM:$2"
}

# Base image (odd size on purpose).
magick -seed 7 -size 67x45 plasma:fractal -depth 8 PPM:base.ppm

# PNG writers: png <src> <name> <colortype> <bitdepth> [extra magick args]
png() {
  local src=$1 name=$2 ct=$3 bd=$4
  shift 4
  magick "$src" "$@" "${PNGOPTS[@]}" \
    -define png:color-type="$ct" -define png:bit-depth="$bd" "$name.png"
}

ALPHA=(-alpha set -channel A -fx 'i/(w-1)' +channel)
GRAY=(-colorspace Gray)

png base.ppm rgb8 2 8
png base.ppm rgba8 6 8 "${ALPHA[@]}"
png base.ppm rgb16 2 16 -depth 16
png base.ppm rgba16 6 16 -depth 16 "${ALPHA[@]}"
png base.ppm gray1 0 1 "${GRAY[@]}" -dither FloydSteinberg -colors 2
png base.ppm gray2 0 2 "${GRAY[@]}" -depth 2
png base.ppm gray4 0 4 "${GRAY[@]}" -depth 4
png base.ppm gray8 0 8 "${GRAY[@]}"
png base.ppm gray16 0 16 "${GRAY[@]}" -depth 16
png base.ppm graya8 4 8 "${GRAY[@]}" "${ALPHA[@]}"
png base.ppm pal1 3 1 -colors 2 -type Palette
png base.ppm pal2 3 2 -colors 4 -type Palette
png base.ppm pal4 3 4 -colors 16 -type Palette
png base.ppm pal8 3 8 -colors 256 -type Palette
# Binary alpha so the PNG8 writer emits a tRNS chunk.
magick base.ppm -alpha set -channel A -fx '(i<34&&j<23)?0:1' +channel -colors 200 \
  "${PNGOPTS[@]}" PNG8:pal8-trns.png
png base.ppm rgb8-adam7 2 8 -interlace PNG
png base.ppm gray1-adam7 0 1 "${GRAY[@]}" -dither FloydSteinberg -colors 2 -interlace PNG
png base.ppm png-tiny-1x1 2 8 -crop 1x1+0+0 +repage
png base.ppm small-7x3-adam7 2 8 -crop 7x3+0+0 +repage -interlace PNG

# JPEG writers.
jpg() { # jpg <src.ppm> <name> [cjpeg args]
  local src=$1 name=$2
  shift 2
  cjpeg -quality 90 "$@" -outfile "$name.jpg" "$src"
}
magick base.ppm -crop 1x1+0+0 +repage PPM:.tmp-1x1.ppm
magick base.ppm -crop 9x9+0+0 +repage PPM:.tmp-9x9.ppm
magick -seed 7 -size 75x43 plasma:fractal -depth 8 PPM:.tmp-75x43.ppm
# One sequential scan per component, so each scan is non-interleaved.
printf '0;1;2;\n' > .tmp-scans.txt

jpg base.ppm s444 -sample 1x1
jpg base.ppm s422 -sample 2x1
jpg base.ppm s420 -sample 2x2
jpg base.ppm s440 -sample 1x2
jpg base.ppm gray -grayscale
jpg base.ppm restart -sample 2x2 -restart 1
jpg base.ppm optimized -optimize
jpg base.ppm prog420 -sample 2x2 -progressive
jpg base.ppm prog444 -sample 1x1 -progressive
jpg base.ppm prog-gray -grayscale -progressive
jpg base.ppm prog-restart -sample 2x2 -progressive -restart 1
jpg .tmp-1x1.ppm tiny-1x1
jpg .tmp-9x9.ppm odd-9x9
jpg .tmp-75x43.ppm nonint420 -sample 2x2,1x1,1x1 -scans .tmp-scans.txt -restart 1
rm -f .tmp-1x1.ppm .tmp-9x9.ppm .tmp-75x43.ppm .tmp-scans.txt

# Palette set.
magick -seed 7 -size 320x200 plasma:fractal "${PNGOPTS[@]}" pal-plasma.png
magick -seed 11 -size 320x200 plasma:fractal -modulate 40 "${PNGOPTS[@]}" pal-plasma-dark.png
magick -size 320x200 'xc:#1f6f7f' "${PNGOPTS[@]}" pal-flat.png
magick -size 320x200 gradient:black-white "${PNGOPTS[@]}" pal-gray.png
magick -size 320x200 pattern:checkerboard "${PNGOPTS[@]}" pal-bw.png
magick -size 160x200 'xc:#c03030' -size 160x200 'xc:#202838' +append \
  "${PNGOPTS[@]}" pal-twotone.png
magick -seed 23 -size 320x200 plasma:fractal -depth 8 PPM:.tmp-pal.ppm
cjpeg -quality 85 -outfile pal-plasma.jpg .tmp-pal.ppm
rm -f .tmp-pal.ppm

# Reference decodes.
# PNG and JPEG references share the X.ppm namespace, so a stem must not exist
# as both. pal-plasma is the one exception: its PNG gets no reference and
# pal-plasma.ppm is the JPEG's reference. trunc is also allowed because
# neither trunc file has a reference.
for f in *.png; do
  b=${f%.png}
  if [ -e "$b.jpg" ] && [ "$b" != pal-plasma ] && [ "$b" != trunc ]; then
    echo "stem $b exists as both .png and .jpg" >&2
    exit 1
  fi
done
# Skipped PNGs: trunc and badcrc (corrupt), pal-plasma (palette-only, see
# above), and pal-flat, pal-gray, pal-bw, pal-twotone, pal-plasma-dark
# (palette-only, skipped to keep the fixture directory under 2 MB).
for f in *.png; do
  case $f in trunc.png|badcrc.png|pal-plasma.png|pal-flat.png|pal-gray.png|pal-bw.png|pal-twotone.png|pal-plasma-dark.png) continue ;; esac
  ppm "$f" "${f%.png}.ppm"
done
for f in *.jpg; do
  case $f in trunc.jpg|trunc-prog.jpg|png-named.jpg) continue ;; esac
  b=${f%.jpg}
  for s in 1 2 4 8; do
    out="$b.s$s.ppm"
    [ "$s" = 1 ] && out="$b.ppm"
    djpeg -dct int -nosmooth -scale "1/$s" -ppm "$f" > ".tmp-ref.pnm"
    # Force P6 RGB even for grayscale sources (R=G=B).
    magick ".tmp-ref.pnm" -depth 8 -type TrueColor "PPM:$out"
  done
done
rm -f .tmp-ref.pnm

# Corrupt and non-image set.
python3 -I - "$FX" <<'PY'
import random, sys, zlib, struct
d = sys.argv[1] + "/"
def rd(n): return open(d + n, "rb").read()
def wr(n, b): open(d + n, "wb").write(b)

png = rd("rgb8.png")
wr("trunc.png", png[: len(png) * 60 // 100])
# Flip one byte inside the first IDAT chunk's data.
i = 8
while True:
    ln, = struct.unpack(">I", png[i:i+4])
    if png[i+4:i+8] == b"IDAT":
        break
    i += 12 + ln
bad = bytearray(png)
bad[i + 8 + min(ln - 1, 5)] ^= 0xFF
wr("badcrc.png", bytes(bad))
for src, dst in (("s420.jpg", "trunc.jpg"), ("prog420.jpg", "trunc-prog.jpg")):
    b = rd(src)
    wr(dst, b[: len(b) * 60 // 100])
random.seed(1)
wr("random.bin", bytes(random.getrandbits(8) for _ in range(4096)))
wr("png-named.jpg", png)

random.seed(2)
text = b"the quick brown fox jumps over the lazy dog. wail makes palettes. "
out = bytearray()
while len(out) < 100_000:
    if random.random() < 0.5:
        out += text * random.randint(1, 6)
    else:
        out += bytes(random.getrandbits(8) for _ in range(random.randint(20, 200)))
payload = bytes(out[:100_000])
wr("zlib-payload.raw", payload)
wr("zlib-stored.bin", zlib.compress(payload, 0))
c = zlib.compressobj(1, zlib.DEFLATED, 15, 9, zlib.Z_FIXED)
wr("zlib-fixed.bin", c.compress(payload) + c.flush())
wr("zlib-dynamic.bin", zlib.compress(payload, 9))
PY
magick base.ppm webp.webp

# Verify that every forced PNG and JPEG property took effect.
python3 -I - "$FX" <<'PY'
import struct, sys, zlib
d = sys.argv[1] + "/"
# name: (bit depth, color type, interlace)
expect = {
 "rgb8": (8,2,0), "rgba8": (8,6,0), "rgb16": (16,2,0), "rgba16": (16,6,0),
 "gray1": (1,0,0), "gray2": (2,0,0), "gray4": (4,0,0), "gray8": (8,0,0),
 "gray16": (16,0,0), "graya8": (8,4,0),
 "pal1": (1,3,0), "pal2": (2,3,0), "pal4": (4,3,0), "pal8": (8,3,0),
 "pal8-trns": (8,3,0), "rgb8-adam7": (8,2,1), "gray1-adam7": (1,0,1),
 "png-tiny-1x1": (8,2,0), "small-7x3-adam7": (8,2,1),
}
bad = []
for n, (bd, ct, il) in expect.items():
    b = open(d + n + ".png", "rb").read()
    got = (b[24], b[25], b[28])
    print(f"{n}.png bitdepth={got[0]} colortype={got[1]} interlace={got[2]}")
    if got != (bd, ct, il):
        bad.append(f"{n}: expected {(bd,ct,il)} got {got}")
b = open(d + "pal8-trns.png", "rb").read()
if b"tRNS" not in b:
    bad.append("pal8-trns: no tRNS chunk")
if b"PLTE" not in open(d + "pal8.png", "rb").read():
    bad.append("pal8: no PLTE")
dims = {"png-tiny-1x1": (1,1), "small-7x3-adam7": (7,3)}
for n, wh in dims.items():
    b = open(d + n + ".png", "rb").read()
    if struct.unpack(">II", b[16:24]) != wh:
        bad.append(f"{n}: wrong size")
prog = ["prog420", "prog444", "prog-gray", "prog-restart"]
for n in prog:
    ok = b"\xff\xc2" in open(d + n + ".jpg", "rb").read()
    print(f"{n}.jpg SOF2={ok}")
    if not ok: bad.append(f"{n}: not progressive")
for n in ["s444","s422","s420","s440","gray","restart","optimized","tiny-1x1","odd-9x9","pal-plasma","nonint420"]:
    if b"\xff\xc2" in open(d + n + ".jpg", "rb").read():
        bad.append(f"{n}.jpg unexpectedly progressive")
for n in ["restart", "nonint420", "prog-restart"]:
    ok = b"\xff\xdd" in open(d + n + ".jpg", "rb").read()
    print(f"{n}.jpg DRI={ok}")
    if not ok: bad.append(f"{n}.jpg: no DRI")
# nonint420 must be baseline with three single-component scans.
b = open(d + "nonint420.jpg", "rb").read()
sos = [b[i + 4] for i in range(len(b) - 4) if b[i:i+2] == b"\xff\xda"]
ok = b"\xff\xc0" in b and sos == [1, 1, 1]
print(f"nonint420.jpg SOF0 scans={sos}")
if not ok: bad.append(f"nonint420.jpg: expected SOF0 with 3 one-component scans, got {sos}")
# Reference ppm magic must be P6.
import glob
for p in glob.glob(d + "*.ppm"):
    if open(p, "rb").read(2) != b"P6":
        bad.append(p + ": not P6")
if bad:
    print("FIXTURE VERIFICATION FAILED:\n" + "\n".join(bad), file=sys.stderr)
    sys.exit(1)
print("fixture verification OK")
PY
