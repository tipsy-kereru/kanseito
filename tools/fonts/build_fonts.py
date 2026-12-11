"""seal-timer HUD 폰트 번들 재현 스크립트 (N10a).

출처(이것만):
  - google/fonts @ 0971bed9ebd93c249db44ee5a31ec097da47fe24 : ofl/notoserifkr, ofl/ibmplexsanskr, ofl/archivonarrow
  - JetBrains/JetBrainsMono 릴리스 v2.304 (태그 커밋 cd5227bd1f61dff3bbd6c814ceaf7ffd95e947d9)

하는 일:
  1. 원본을 내려받아(캐시 target/font-src, 이미 있으면 재사용) sha256을 확인한다.
  2. 한글 2종: 가변 폰트면 정적 인스턴스로 만든 뒤 KS X 1001 한글 2,350자(EUC-KR 0xB0A1–0xC8FE)
     + ASCII + UI 기호로 서브셋한다. 영문 2종: Archivo Narrow는 가변 원본을 정적 인스턴스(글리프 전부 유지),
     JetBrains Mono는 릴리스의 정적 TTF를 그대로 복사.
  3. assets/fonts/ 에 결과와 각 OFL 라이선스, MANIFEST.txt(출처·sha256·크기·글리프 수)를 쓴다.
  4. 2,350자 누락 검사. 누락이 있으면 exit 1.

OFL §3: IBM Plex는 Reserved Font Name "Plex"가 있어 서브셋(수정본)은 그 이름을 쓸 수 없다.
그래서 서브셋 패밀리 이름을 "Seal Sans KR"로 바꾼다. Noto·Archivo·JetBrains Mono는 RFN 없음.

실행(저장소 루트에서): python tools/fonts/build_fonts.py
필요: fontTools 4.x (python -m pip install fonttools)
"""

from __future__ import annotations

import hashlib
import sys
import urllib.request
import zipfile
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

ROOT = Path(__file__).resolve().parents[2]
CACHE = ROOT / "target" / "font-src"
OUT = ROOT / "assets" / "fonts"

GF_COMMIT = "0971bed9ebd93c249db44ee5a31ec097da47fe24"
GF = f"https://raw.githubusercontent.com/google/fonts/{GF_COMMIT}/ofl"
JB_TAG = "v2.304"
JB_ZIP = f"https://github.com/JetBrains/JetBrainsMono/releases/download/{JB_TAG}/JetBrainsMono-2.304.zip"

# 캐시 파일 이름 -> (URL, 기대 sha256). sha256은 2026-12-11 처음 받은 파일에서 고정했다.
SOURCES = {
    "NotoSerifKR[wght].ttf": (
        f"{GF}/notoserifkr/NotoSerifKR%5Bwght%5D.ttf",
        "11f8d5de6f1b79195efba3828aaa2ec95c1178f5ae976fb23c8d53250a9938f3",
    ),
    "notoserifkr-OFL.txt": (
        f"{GF}/notoserifkr/OFL.txt",
        "5e0da210fb04058a8c0087985d2d456b931c2579811a49655721d3cf0c36b6d6",
    ),
    "IBMPlexSansKR-Regular.ttf": (
        f"{GF}/ibmplexsanskr/IBMPlexSansKR-Regular.ttf",
        "53750379270312368cf7641901f43a98dd892e3d9d5798cf25cdc245c85c71c0",
    ),
    "IBMPlexSansKR-Medium.ttf": (
        f"{GF}/ibmplexsanskr/IBMPlexSansKR-Medium.ttf",
        "4a7130f56ce50bf10f9d383f624e50bad2c80bebc63e51f4269ece2c7d919166",
    ),
    "ibmplexsanskr-OFL.txt": (
        f"{GF}/ibmplexsanskr/OFL.txt",
        "7e6b2818edbd8f6a01ae80641cc8f16a51080d08fb4e532be3a0b6f74adb07da",
    ),
    "ArchivoNarrow[wght].ttf": (
        f"{GF}/archivonarrow/ArchivoNarrow%5Bwght%5D.ttf",
        "adbe027f625c8393ae0f6e174e32e233dda485bc3eda5153ce428275394ef97f",
    ),
    "archivonarrow-OFL.txt": (
        f"{GF}/archivonarrow/OFL.txt",
        "b2087ef3fb91248e346600d19021249152a9688efea72905aa1996bb16a4c8de",
    ),
    "JetBrainsMono-2.304.zip": (
        JB_ZIP,
        "6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf",
    ),
}

# UI·시안에서 실제로 쓰는 기호(design/screens/index.html, src/ui 스캔 결과).
SYMBOLS = "·×–—…←→↑↓≤°"


def ks_x_1001_hangul() -> str:
    out = []
    for hi in range(0xB0, 0xC9):
        for lo in range(0xA1, 0xFF):
            try:
                out.append(bytes([hi, lo]).decode("euc-kr"))
            except UnicodeDecodeError:
                pass
    return "".join(out)


HANGUL = ks_x_1001_hangul()
ASCII = "".join(chr(c) for c in range(0x20, 0x7F))


def sha256(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


def fetch(name: str) -> Path:
    url, want = SOURCES[name]
    p = CACHE / name
    if not p.exists():
        CACHE.mkdir(parents=True, exist_ok=True)
        print(f"download {url}")
        with urllib.request.urlopen(url) as r:
            p.write_bytes(r.read())
    got = sha256(p)
    if want is not None and got != want:
        sys.exit(f"sha256 불일치 {name}: {got} != {want}")
    return p


def norm_text(b: bytes) -> bytes:
    """라이선스 문서: 내용은 그대로, 줄 끝 공백과 CRLF만 정리(저장소 `git diff --check`·eol=lf)."""
    lines = b.decode("utf-8").replace("\r\n", "\n").split("\n")
    return ("\n".join(line.rstrip() for line in lines).rstrip("\n") + "\n").encode("utf-8")


def set_names(font: TTFont, family: str, style: str, weight: int) -> None:
    """정적 인스턴스의 이름·굵기를 DirectWrite/CoreText가 같은 패밀리로 묶도록 맞춘다."""
    ribbi = style in ("Regular", "Bold")
    name = font["name"]
    ps = f"{family.replace(' ', '')}-{style}"
    full = f"{family} {style}"
    for rec in list(name.names):
        if rec.nameID in (1, 2, 3, 4, 6, 16, 17, 21, 22, 25):
            name.removeNames(nameID=rec.nameID)
    name.setName(family if ribbi else full, 1, 3, 1, 0x409)
    name.setName(style if ribbi else "Regular", 2, 3, 1, 0x409)
    name.setName(f"{ps};seal-timer", 3, 3, 1, 0x409)
    name.setName(full, 4, 3, 1, 0x409)
    name.setName(ps, 6, 3, 1, 0x409)
    name.setName(family, 16, 3, 1, 0x409)
    name.setName(style, 17, 3, 1, 0x409)
    os2 = font["OS/2"]
    os2.usWeightClass = weight
    sel = os2.fsSelection & ~(1 << 0 | 1 << 5 | 1 << 6)  # italic, bold, regular
    if style == "Bold":
        sel |= 1 << 5
    elif style == "Regular":
        sel |= 1 << 6
    os2.fsSelection = sel
    head = font["head"]
    head.macStyle = (head.macStyle & ~0b11) | (1 if style == "Bold" else 0)


def instance(src: Path, wght: int) -> TTFont:
    f = TTFont(src, recalcTimestamp=False)
    if "fvar" in f:
        f = instancer.instantiateVariableFont(f, {"wght": wght})
    return f


def subset_font(f: TTFont, text: str) -> TTFont:
    opts = subset.Options()
    opts.name_IDs = ["*"]
    opts.name_languages = ["*"]
    opts.layout_features = ["*"]
    opts.notdef_outline = True
    opts.recalc_timestamp = False
    s = subset.Subsetter(opts)
    s.populate(text=text)
    s.subset(f)
    return f


def save(f: TTFont, name: str) -> Path:
    p = OUT / name
    f.save(p, reorderTables=True)
    return p


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    for n in SOURCES:
        fetch(n)

    ko_text = HANGUL + ASCII + SYMBOLS
    built: list[tuple[Path, str, str]] = []  # (file, family, source)

    noto = CACHE / "NotoSerifKR[wght].ttf"
    for w, style in ((700, "Bold"), (900, "Black")):
        f = subset_font(instance(noto, w), ko_text)
        set_names(f, "Noto Serif KR", style, w)
        built.append((save(f, f"NotoSerifKR-{style}.subset.ttf"), "Noto Serif KR", noto.name))

    for w, style in ((400, "Regular"), (500, "Medium")):
        src = CACHE / f"IBMPlexSansKR-{style}.ttf"
        f = subset_font(TTFont(src, recalcTimestamp=False), ko_text)
        set_names(f, "Seal Sans KR", style, w)
        built.append((save(f, f"SealSansKR-{style}.subset.ttf"), "Seal Sans KR", src.name))

    archivo = CACHE / "ArchivoNarrow[wght].ttf"
    for w, style in ((400, "Regular"), (500, "Medium")):
        f = instance(archivo, w)
        set_names(f, "Archivo Narrow", style, w)
        built.append((save(f, f"ArchivoNarrow-{style}.ttf"), "Archivo Narrow", archivo.name))

    with zipfile.ZipFile(CACHE / "JetBrainsMono-2.304.zip") as z:
        for style in ("Regular", "Medium"):
            data = z.read(f"fonts/ttf/JetBrainsMono-{style}.ttf")
            p = OUT / f"JetBrainsMono-{style}.ttf"
            p.write_bytes(data)
            built.append((p, "JetBrains Mono", f"JetBrainsMono-2.304.zip:fonts/ttf/JetBrainsMono-{style}.ttf"))
        (OUT / "OFL-JetBrainsMono.txt").write_bytes(norm_text(z.read("OFL.txt")))

    for src, dst in (
        ("notoserifkr-OFL.txt", "OFL-NotoSerifKR.txt"),
        ("ibmplexsanskr-OFL.txt", "OFL-IBMPlexSansKR.txt"),
        ("archivonarrow-OFL.txt", "OFL-ArchivoNarrow.txt"),
    ):
        (OUT / dst).write_bytes(norm_text((CACHE / src).read_bytes()))

    # 검사: 한글 2,350자 + ASCII + 기호 누락, 글리프 수.
    lines = [
        "seal-timer 번들 폰트 (tools/fonts/build_fonts.py 생성, 손으로 고치지 않는다)",
        f"google/fonts commit {GF_COMMIT}; JetBrains Mono release {JB_TAG}",
        "IBM Plex Sans KR 서브셋은 OFL §3(RFN \"Plex\")에 따라 패밀리 이름 \"Seal Sans KR\"로 바꿨다.",
        "OFL-*.txt는 원문 그대로이고 줄 끝 공백·CRLF만 정리했다(원본 sha256은 [sources]).",
        "",
        "[sources]",
    ]
    for n in SOURCES:
        p = CACHE / n
        lines.append(f"{n}\t{p.stat().st_size}\tsha256={sha256(p)}\t{SOURCES[n][0]}")
    lines += ["", "[outputs]"]
    failed = False
    for p, family, src in built:
        f = TTFont(p)
        cmap = f.getBestCmap()
        miss_h = [c for c in HANGUL if ord(c) not in cmap]
        miss_a = [c for c in ASCII if ord(c) not in cmap]
        miss_s = [c for c in SYMBOLS if ord(c) not in cmap]
        korean = family in ("Noto Serif KR", "Seal Sans KR")
        if korean and (miss_h or miss_a or miss_s):
            failed = True
        lines.append(
            f"{p.name}\tfamily={family}\tweight={f['OS/2'].usWeightClass}\tbytes={p.stat().st_size}"
            f"\tglyphs={len(f.getGlyphOrder())}\tcmap={len(cmap)}\thangul_2350_missing={len(miss_h) if korean else 'n/a'}"
            f"\tascii_missing={len(miss_a)}\tsymbols_missing={''.join(miss_s) or 0}"
            f"\tsha256={sha256(p)}\tfrom={src}"
        )
    lines.append("")
    lines.append(f"hangul_set={len(HANGUL)} ascii_set={len(ASCII)} symbols={SYMBOLS}")
    (OUT / "MANIFEST.txt").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print("\n".join(lines))
    if failed:
        print("FAIL: 한글 2,350자, ASCII 또는 UI 기호 누락", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
