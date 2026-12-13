"""Build the checked-in UI subsets on demand with fontTools and Brotli.

The full fonts stay available for user content.
"""
from concurrent.futures import ProcessPoolExecutor
from io import BytesIO
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont


ROOT = Path(__file__).resolve().parents[1]
RENDERER = ROOT / "src/renderer/src"
FONTS = RENDERER / "assets/fonts"


def characters():
    # Latin, general punctuation, CJK punctuation and full-width ASCII.
    points = set(range(0x20, 0x7F)) | set(range(0xA0, 0x100))
    points.update(range(0x2000, 0x2070))
    points.update(range(0x3000, 0x3040))
    points.update(range(0xFF01, 0xFF61))
    # Intl.DateTimeFormat supplies these at runtime, outside source literals.
    points.update(map(ord, "年月日星期周一二三四五六天上午下午"))
    for folder in (RENDERER, ROOT / "src/shared"):
        for path in folder.rglob("*"):
            if path.suffix in {".ts", ".tsx", ".css"}:
                points.update(map(ord, path.read_text(encoding="utf-8")))
    return {cp for cp in points if cp >= 0x20}


def build(style, points):
    src = FONTS / f"HarmonyOS_Sans_SC_{style}.woff2"
    dst = FONTS / f"HarmonyOS_Sans_SC_UI_{style}.woff2"
    font = TTFont(src, recalcTimestamp=False)
    codes = dict(font.getBestCmap())
    wanted = points.intersection(codes)
    horizontal = {cp: font["hmtx"].metrics[codes[cp]] for cp in wanted}
    names = {i: font["name"].getDebugName(i) for i in [0, 1, 2, 4, 6, 16]}
    options = subset.Options()
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.name_legacy = True
    options.layout_features = ["*"]
    subsetter = subset.Subsetter(options=options)
    subsetter.populate(unicodes=wanted)
    subsetter.subset(font)
    saved = BytesIO()
    font.save(saved)
    saved.seek(0)
    check = TTFont(saved)
    cmap = check.getBestCmap()
    assert set(cmap) == wanted, (wanted - set(cmap), set(cmap) - wanted)
    assert all(check["name"].getDebugName(i) == name for i, name in names.items())
    mismatches = [cp for cp in wanted if check["hmtx"].metrics[cmap[cp]] != horizontal[cp]]
    assert not mismatches, [(cp, horizontal[cp], check["hmtx"].metrics[cmap[cp]]) for cp in mismatches[:8]]
    dst.write_bytes(saved.getvalue())
    print(dst.name, len(cmap), "characters,", src.stat().st_size, "->", dst.stat().st_size, flush=True)


if __name__ == "__main__":
    selected = characters()
    with ProcessPoolExecutor(max_workers=3) as pool:
        jobs = [pool.submit(build, style, selected) for style in ("Regular", "Medium", "Bold")]
        for job in jobs:
            job.result()
