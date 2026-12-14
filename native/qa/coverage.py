"""Build a line-addressed inventory. Passing requires reviewed evidence."""
from collections import Counter
from pathlib import Path
import json, re, sys

root = Path(__file__).resolve().parents[2]
docs = root / "docs/5.0"
plan = root / "Zhi_Browser_5.0_Upgrade_Plan.md"
rows = {}
def add(k, src, title, tier, old="见 BASELINE", failure="", expected=""):
    assert k not in rows, k
    rows[k] = dict(source=src,tier=tier,baseline=old,scenario=title,
        failure=failure,expected=expected,implemented="未开始",entry="",code=[],build="",
        normal="未验证",fault="未验证",recovery="未验证",state="未开始",evidence=[],risk="待实测")

def tidy(s):
    return re.sub(r"\[([^\]]+)\]\([^)]+\)",r"\1",s).replace("**","").strip(" "+chr(96))

chapter=""
content=plan.read_text(encoding="utf-8-sig").splitlines()
for n,line in enumerate(content,1):
    src=f"{plan.name}#L{n}"
    if line.startswith("## "):
        chapter=line.split()[1]
    cols=[tidy(c) for c in line.strip("|").split("|")]
    tier="S+" if chapter in ("03","04","11","15","16") else "S"
    if line.startswith("| ") and re.fullmatch(r"(?:T\d\d|R\d{1,2}|V\d\d)",cols[0]):
        k, a, b, c=cols
        level="S+" if k in "T01 T02 T03 T14 T19 T20 T26 T30 T32 T35 T36 T37 R1 R2 R6 R7 R8 R9 R10".split() else "A" if k=="T24" else "S"
        add(k,src,a,level,failure=b,expected=c)
    elif line.startswith("- [ ]"):
        add(f"END-{n}",src,tidy(line[6:]),"必需")
    elif 1393 <= n <= 1405 and line.startswith("| "):
        for i, action in enumerate(cols[1].split("、")):
            add(f"A{n}.{i}",src,action,"附录 A",cols[0])
    elif line.startswith("| ") and chapter=="01" and cols[0] in {"S+","S","A","B"}:
        for i, entry in enumerate(cols[2].split("、")):
            add(f"{cols[0]}-{i+1}",src,entry,cols[0])
    elif line.startswith("过去出现"):
        for i, risk in enumerate(line.split("包括")[1].split("。")[0].split("、")):
            add(f"REG-{i+1}",src,risk,"必需","历史风险，未判当前旧版仍可复现")
    elif line.startswith("### ") and n < 1370:
        add(f"CH-{n}",src,tidy(line[4:]),"章节")
    elif line.startswith("| ") and n>=24 and len(cols)>=2 and not re.match(r"^\|\s*:?-{2,}",content[n] if n<len(content) else ""):
        add(f"P{n}",src," · ".join(cols),tier)
    elif 50 <= n < 1388 and re.match(r"^(?:- |\d+\. |\*\*)",line):
        add(f"P{n}",src,tidy(line),tier)
for path in sorted((root/"scripts").glob("*.cjs")):
    if path.name.startswith(("test-","verify-")):
        add("4-"+path.stem,path.relative_to(root).as_posix(),path.stem,"4.0","旧版专项")
for path, pattern in [
    ("src/main/shortcuts/defaults.ts",r"entry\('([^']+)', '([^']+)', '[^']+', '([^']*)'"),
    ("src/renderer/src/pages/commands/store.ts",r"createBuiltin\('([^']+)', '([^']+)', '([^']+)'"),
    ("src/shared/personalization.ts",r"^  (\w+): '([\u4e00-\u9fff][^']*)'()"),
    ("src/shared/preferences.ts",r"^  (\w+): (boolean|number|string|[A-Z]\w+)()\s*$")
]:
    for n,line in enumerate((root/path).read_text(encoding="utf8").splitlines(),1):
        if m:=re.search(pattern,line):
            add(f"4-{Path(path).stem}-{n}",path+f"#L{n}"," · ".join(m.groups()),"4.0","旧版入口与配置")
required={f"T{i:02}" for i in range(1,51)}|{f"V{i:02}" for i in range(1,9)}|{f"R{i}" for i in range(1,11)}
assert not required-rows.keys(),required-rows.keys()
assert len([k for k in rows if k.startswith("END-")])==11
assert len([k for k in rows if k.startswith("REG-")])==8
result=docs/"verdicts.json"
if result.exists():
    def unique(items):
        assert len(dict(items))==len(items),"duplicate verdict"
        return dict(items)
    for k,v in json.loads(result.read_text(encoding="utf8"),object_pairs_hook=unique).items():
        assert k in rows and v.keys()<=rows[k].keys(), k
        rows[k].update(v)
for k,r in rows.items():
    for s in [r["source"],*r["code"],*r["evidence"]]:
        f=(root/s.split("#")[0]).resolve()
        assert f.is_relative_to(root) and f.exists(), (k,s)
    if r["state"]=="通过":
        assert r["implemented"]=="已实现" and r["entry"] and r["code"] and r["build"] and r["evidence"], k
        assert all(r[x]=="通过" for x in ("normal","fault","recovery")),k
summary=Counter(r["state"] for r in rows.values())
lines=["# 智浏览器 5.0 验收索引","",f"共 {len(rows)} 个检查条目，含章节对照和子项。"+ "，".join(f"{k} {v}" for k,v in summary.items())+"。不按条目数推算产品完成率。","","[完整清单和分支结果](coverage.json) · [4.0 与原图](BASELINE.md)","","| 编号 | 级别 | 场景 | 实现 | 正常 / 故障 / 恢复 | 验收 | 入口和限制 |","|---|---|---|---|---|---|---|"]
for k in sorted(rows,key=lambda k:(k not in required,k)):
    r=rows[k]
    lines.append("| "+" | ".join([f"[{k}](../../{r['source']})",r["tier"],r["scenario"].replace("|","／"),r["implemented"]," / ".join(r[x] for x in ("normal","fault","recovery")),r["state"],r["entry"]+" "+r["risk"]])+" |")
for path,data in [(docs/"coverage.json",json.dumps(rows,ensure_ascii=False,indent=1)+"\n"),(docs/"COVERAGE.md","\n".join(lines)+"\n")]:
    if "--check" in sys.argv:
        assert path.read_text(encoding="utf8")==data,path
    else:
        path.write_text(data,encoding="utf8")
print(len(rows),summary)
