"""kanseito HUD: uvx --with fonttools==4.69.1 python tools/fonts/build_fonts.py

고정 원본은 target/font-src에만 캐시한다. KR/EN 기존 산출물을 유지하고 JP/SC는
가변 폰트를 먼저 서브셋한 뒤 정적 인스턴스로 만든다. --catalog 경로를 주면
외부 번역 검수표의 네 열도 실제 번들 폴백 순서로 검사한다.
"""

from __future__ import annotations

import argparse
import hashlib
import re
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

# 캐시 파일 이름 -> (URL, 기대 sha256)
SOURCES = {
    "NotoSerifKR[wght].ttf": (
        f"{GF}/notoserifkr/NotoSerifKR%5Bwght%5D.ttf",
        "11f8d5de6f1b79195efba3828aaa2ec95c1178f5ae976fb23c8d53250a9938f3",
    ),
    "notoserifkr-OFL.txt": (
        f"{GF}/notoserifkr/OFL.txt",
        "5e0da210fb04058a8c0087985d2d456b931c2579811a49655721d3cf0c36b6d6",
    ),
    "NotoSerifJP[wght].ttf": (
        f"{GF}/notoserifjp/NotoSerifJP%5Bwght%5D.ttf",
        "2fd527ba12b6a44ec30d796d633360da0aeba6c5d4af1304ce12bb4dc15a7dfc",
    ),
    "NotoSansJP[wght].ttf": (
        f"{GF}/notosansjp/NotoSansJP%5Bwght%5D.ttf",
        "c2f3b4d463500a2ddcd3849cded1fceeb9fd6d1c32e6cbecd568453ba50fc68f",
    ),
    "NotoSerifSC[wght].ttf": (
        f"{GF}/notoserifsc/NotoSerifSC%5Bwght%5D.ttf",
        "050080d9255a86808f2945bffac582b31ef32bc36411ce29563b4961670c66f9",
    ),
    "NotoSansSC[wght].ttf": (
        f"{GF}/notosanssc/NotoSansSC%5Bwght%5D.ttf",
        "a3041811a78c361b1de50f953c805e0244951c21c5bd412f7232ef0d899af0da",
    ),
    "notoserifjp-OFL.txt": (
        f"{GF}/notoserifjp/OFL.txt",
        "5e0da210fb04058a8c0087985d2d456b931c2579811a49655721d3cf0c36b6d6",
    ),
    "notoserifsc-OFL.txt": (
        f"{GF}/notoserifsc/OFL.txt",
        "5e0da210fb04058a8c0087985d2d456b931c2579811a49655721d3cf0c36b6d6",
    ),
    "notosansjp-OFL.txt": (
        f"{GF}/notosansjp/OFL.txt",
        "1c05c68c34f9708415aada51f17e1b0092d2cea709bf4a94cd38114f9e73d7d9",
    ),
    "notosanssc-OFL.txt": (
        f"{GF}/notosanssc/OFL.txt",
        "1c05c68c34f9708415aada51f17e1b0092d2cea709bf4a94cd38114f9e73d7d9",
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


def grid(codec: str, first: int, last: int, count: int) -> str:
    text = "".join(
        bytes([row + 0xA0, col]).decode(codec, errors="ignore")
        for row in range(first, last + 1)
        for col in range(0xA1, 0xFF)
    )
    if len(set(text)) != count:
        sys.exit(f"{codec}: expected {count} unique characters")
    return text


def block(first: int, last: int) -> str:
    return "".join(map(chr, range(first, last + 1)))


ASCII = block(0x20, 0x7E)
HANGUL = grid("euc-kr", 16, 40, 2350)
JIS = grid("euc_jp", 16, 47, 2965)
GB = grid("gb2312", 16, 55, 3755)
# Unicode 17.0 Unihan_OtherMappings.txt: kJoyoKanji=2010 (2,136) minus JIS level 1.
JOYO_EXTRA = "丼傲刹剝哺喩嗅嘲塡彙恣惧慄憬拉摯曖楷毀璧瘍箋籠緻羞訃諧貪踪辣錮頰鬱𠮟"
KANA = block(0x3041, 0x3096) + block(0x3099, 0x30FF) + block(0x31F0, 0x31FF)
CJK = block(0x3000, 0x303F) + block(0xFF01, 0xFF9F) + block(0xFFE0, 0xFFE6)
# N16 번역표에서 기본 문자 집합 밖의 기호·자칭. 한국어는 JP/SC 원본에 없어 KR로 표시.
SELECTOR = "한국어日本語中文EN"
EXTRA = "▲▼“”・日本語中文"
REQUIRED = {
    "KR": HANGUL,
    "JP": JIS + JOYO_EXTRA + KANA + CJK + EXTRA,
    "SC": GB + CJK + EXTRA + "残余時間次回発動切迫待機作動中停止完了未実行異常結果喪失承認要請拒否閉鎖格納展開追加設定終了編集履歴削除再開再始動試聴全件正常外部登録",
}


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
    if got != want:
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
    name.setName(f"{ps};kanseito", 3, 3, 1, 0x409)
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


def check_glyphs(label: str, text: str, available: set[int]) -> None:
    missing = sorted(set(map(ord, text)) - available)
    if missing:
        sys.exit(f"{label}: missing " + " ".join(f"U+{cp:04X}" for cp in missing))


def check_catalog(path: Path, maps: dict[str, set[int]]) -> None:
    # 각 지역 maps는 네 굵기 교집합이다. 현지 문자는 현지 서체에서, 자칭은 해당 언어로.
    columns = {lang: set() for lang in ("ko", "ja", "zh", "en")}
    rows = 0
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.startswith("| ") or line.startswith("| Caption / context |"):
            continue
        _, caption, *cells, end = line.split("|")
        if end or len(cells) != 4 or not all(cell.strip() for cell in cells):
            sys.exit(f"invalid catalog row: {line}")
        for chars, cell in zip(columns.values(), cells):
            chars.update(caption + cell)
        rows += 1
    if not rows:
        sys.exit("empty catalog")
    coverage = maps["JP"] | maps["KR"] | maps["SC"]
    for lang, region in zip(columns, ("KR", "JP", "SC", "KR")):
        text = "".join(columns[lang])
        check_glyphs(lang, text, coverage)
        check_glyphs(lang, "".join(columns[lang] - set(SELECTOR + "▲▼")), maps[region])
        print(f"catalog={lang} rows={rows} chars={len(text)} missing=0")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--catalog", type=Path, help="N16 four-language Markdown copy table")
    args = parser.parse_args()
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
        set_names(f, "Kanseito Sans KR", style, w)
        built.append((save(f, f"KanseitoSansKR-{style}.subset.ttf"), "Kanseito Sans KR", src.name))

    licenses = ["NotoSerifKR", "IBMPlexSansKR", "ArchivoNarrow"]
    for region in ("JP", "SC"):
        for face in ("Serif", "Sans"):
            family = f"Noto {face} {region}"
            stem = family.replace(" ", "")
            licenses.append(stem)
            src = CACHE / f"{stem}[wght].ttf"
            vf = TTFont(src, recalcTimestamp=False)
            text = REQUIRED[region] + ASCII + SYMBOLS
            upstream = vf.getBestCmap()
            text += "".join(c for c in SELECTOR if ord(c) in upstream)
            subset_font(vf, text)
            weights = ((700, "Bold"), (900, "Black")) if face == "Serif" else ((400, "Regular"), (500, "Medium"))
            for weight, style in weights:
                f = instancer.instantiateVariableFont(vf, {"wght": weight})
                set_names(f, family, style, weight)
                built.append((save(f, f"{stem}-{style}.subset.ttf"), family, src.name))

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

    for stem in licenses:
        data = (CACHE / f"{stem.lower()}-OFL.txt").read_bytes()
        (OUT / f"OFL-{stem}.txt").write_bytes(norm_text(data))

    lines = [
        "kanseito 번들 폰트 (tools/fonts/build_fonts.py 생성, 손으로 고치지 않는다)",
        f"google/fonts commit {GF_COMMIT}; JetBrains Mono release {JB_TAG}",
        "IBM Plex Sans KR 서브셋은 OFL §3(RFN \"Plex\")에 따라 패밀리 이름 \"Kanseito Sans KR\"로 바꿨다.",
        "OFL-*.txt는 원문 그대로이고 줄 끝 공백·CRLF만 정리했다(원본 sha256은 [sources]).",
        "",
        "[sources]",
    ]
    for n in SOURCES:
        p = CACHE / n
        lines.append(f"{n}\t{p.stat().st_size}\tsha256={sha256(p)}\t{SOURCES[n][0]}")
    lines += ["", "[licenses]"]
    assets = 0
    for stem in licenses + ["JetBrainsMono"]:
        p = OUT / f"OFL-{stem}.txt"
        notice = p.read_text(encoding="utf-8").split("This Font Software", 1)[0]
        names = re.findall(r"""Reserved Font Name ['"]([^'"]+)['"]""", notice)
        expected = {"IBMPlexSansKR": ["Plex"], "NotoSansJP": ["Source"], "NotoSansSC": ["Source"]}
        if names != expected.get(stem, []):
            sys.exit(f"{stem}: unexpected OFL Reserved Font Name: {names}")
        assets += p.stat().st_size
        lines.append(f"{p.name}\tRFN={','.join(names) or 'none'}\tbytes={p.stat().st_size}\tsha256={sha256(p)}")

    lines += ["", "[outputs]"]
    maps = {}
    for p, family, src in built:
        f = TTFont(p)
        cmap = f.getBestCmap()
        available = {cp for cp, glyph in cmap.items() if f.getGlyphID(glyph)}
        region = family[-2:]
        check_glyphs(p.name, ASCII + SYMBOLS + REQUIRED.get(region, ""), available)
        if region in REQUIRED:
            maps[region] = maps[region] & available if region in maps else available
            if "fvar" in f or f["name"].getDebugName(16) != family:
                sys.exit(f"{p.name}: invalid static family")
        assets += p.stat().st_size
        lines.append(
            f"{p.name}\tfamily={family}\tweight={f['OS/2'].usWeightClass}\tbytes={p.stat().st_size}"
            f"\tglyphs={len(f.getGlyphOrder())}\tcmap={len(cmap)}\trequired_missing=0"
            f"\tascii_missing=0\tsymbols_missing=0\tsha256={sha256(p)}\tfrom={src}"
        )
    check_glyphs("selector", SELECTOR + "▲▼", maps["KR"] | maps["JP"] | maps["SC"])
    if args.catalog:
        check_catalog(args.catalog, maps)
    lines += [
        "",
        f"KR={len(HANGUL)} JIS1={len(JIS)} joyo_extra={len(JOYO_EXTRA)} GB1={len(GB)} ASCII={len(ASCII)} symbols={SYMBOLS}",
        "selector=한국어(KR) 日本語(JP) 中文(SC) EN selector_missing=0",
        f"fonts_and_licenses_bytes={assets}",
    ]
    text = "\n".join(lines) + "\n"
    # Fixed-width field includes this UTF-8 manifest itself.
    total = assets + len(text.encode()) + len("assets_total_bytes=00000000\n")
    text += f"assets_total_bytes={total:08d}\n"
    (OUT / "MANIFEST.txt").write_text(text, encoding="utf-8", newline="\n")
    sys.stdout.buffer.write(text.encode("utf-8"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
