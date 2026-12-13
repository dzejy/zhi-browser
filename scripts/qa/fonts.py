"""Rebuild only the six local desktop fonts used as compressed web assets.
The original font files are never modified. No glyphs are subset.
"""
from pathlib import Path
from fontTools.ttLib import TTFont
from fontTools.ttLib.woff2 import compress
import json
import os

root = Path(__file__).resolve().parents[2]
directory = root / "src/renderer/src/assets/fonts"
records = []
for source in sorted(directory.iterdir()):
    if source.suffix.lower() not in (".ttf", ".otf"):
        continue
    target = source.with_suffix('.woff2')
    if target.exists() and not os.environ.get("ZHI_REBUILD_FONTS"):
        print("Verifying", source.name)
    else:
        compress(source, target)
    with TTFont(source) as before, TTFont(target) as after:
        assert before.getBestCmap() == after.getBestCmap(), source.name
        assert before['hmtx'].metrics == after['hmtx'].metrics, source.name
        assert before['maxp'].numGlyphs == after['maxp'].numGlyphs, source.name
        assert before['OS/2'].fsType == after['OS/2'].fsType, source.name
        assert before.getGlyphOrder() == after.getGlyphOrder(), source.name
        records.append(dict(font=source.name, original=source.stat().st_size,
                            compressed=target.stat().st_size, glyphs=before['maxp'].numGlyphs,
                            codepoints=len(after.getBestCmap())))
        print(records[-1], flush=True)
out=Path(os.environ.get('ZHI_QA_OUTPUT', root/'tmp/v4/acceptance'))
out.mkdir(parents=True, exist_ok=True)
(out/'fonts.json').write_text(json.dumps(records,ensure_ascii=False,indent=2),encoding="utf-8")
