"""Cross-module regressions. All data is generated inside the QA profile."""
from __future__ import annotations
import json
import time
from window import wait
from flows import tool


def drafts(app):
    return [(f,n) for f,n in app.state()["draft_lengths"] if n and f.startswith(("NoteEdit(","Detached("))]
def records(app):
    return app.db("select id from records where kind=3 and purging=0 order by id")
def open_record(app,key):
    app.clear_layers()
    tool(app,"Note")
    app.nav(f"RecordOpen({key})")
    app.seen(f"Book(Show(Edit({key})))")
def delete(app,key):
    open_record(app,key)
    app.nav(f"Book(Show(Remove({key})))")
    app.seen("Book(Delete)")
    app.shot_safe("02-removal-preview")
    app.nav("Book(Delete)")
    wait(lambda:(key,) not in records(app),8)
    time.sleep(.4)
def draft(app):
    tool(app,"Note")
    text = "合成复查原文"
    app.type(text)
    app.nav("SaveNote")
    key=wait(lambda:records(app),5)[0][0]
    open_record(app,key)
    app.nav(f"Book(Show(Edit({key})))")
    app.state(lambda s:"NoteEdit(" in s["focus"])
    marker="独立工作区中正在撰写的一行新文字"
    app.type(marker)
    before=drafts(app)
    assert before and before[0][1]>len(text)
    app.shot_safe("01-uncommitted-edit")
    app.clear_layers()
    assert drafts(app)==before
    delete(app,key)
    app.clear_layers()
    tool(app,"Note")
    after=drafts(app)
    app.shot_safe("03-after-removal")
    app.safe_trace(text,marker)
    app.report("uncommitted-edit-after-removal",edited=before,after=after,records=len(records(app)))
    if not after:
        return False
    field,n=after[0]
    assert field.startswith("Detached(") and n==before[0][1]
    app.nav("Show(Notes(Choose))")
    app.nav(f"Show(Notes(Edit({field})))")
    app.shot_safe("04-detached")
    app.nav(f"Draft(Save({field}))")
    new_id,body,url=wait(lambda:app.db("select id,body,url from records where kind=3 and purging=0"),6)[0]
    assert new_id!=key and marker in body and not url
    wait(lambda:not drafts(app),5)
    app.report("resaved-as-a-fresh-note",new_id=new_id,characters=len(body),source_blank=not url)
    return True
def portal(app):
    source=app.folder/"遗留副本"
    (source/"browser-data").mkdir(parents=True)
    (source/"browser-data"/"bookmarks.json").write_text("[]",encoding="utf8")
    marker="跨窗撤销后不再允许导出的测试资料"
    (source/"quick-notes.json").write_text(json.dumps([
        dict(id="revoked",title="合成笔记",content=marker,updatedAt=1760000000000)
    ],ensure_ascii=False),encoding="utf8")
    tool(app,"Import")
    app.enter(5,source)
    app.nav("Transfer(Import(Preview))")
    app.seen("Transfer(Page(Import(Records)))")
    app.nav("Transfer(Page(Import(Records)))")
    app.nav("Transfer(Import(SelectFiltered))")
    app.nav("Transfer(Page(Import(Destination)))")
    app.nav("Transfer(Import(Approve))")
    app.nav("Transfer(Import(Commit))")
    app.seen("Transfer(Page(Home))")
    key,version=app.db("select id,version from records where kind=3 and body=?",marker)[0]
    app.clear_layers()
    tool(app,"Note")
    app.seen(f"RecordOpen({key})")
    app.nav("Float")
    try:
        state=app.switch_window(2)
        assert state["owner_window"]==1 and state["form"]=="Panel"
        app.nav(f"RecordOpen({key})")
        command=f"Book(Show(Markdown({key}, {version})))"
        app.seen(command)
        app.nav(command)
        save=f"Transfer(SaveMarkdown({key}, {version}))"
        app.seen(save)
        app.shot_safe("01-child-authorized")
        def keycheck(name):
            def active():
                now=app.state()
                return [now["focus"],now["layers"],now["keyboard"] if "keyboard" in now else None]
            before=active()
            app.key("escape",delay=.36)
            after=active()
            app.report("escape",scene=name,before=before,after=after)
            assert before[1]==3 and after[1]==2
            if name=="revoked":
                assert before[0]=="None"
        keycheck("intact")
        app.nav(command)
        app.seen(save)
        app.switch_window(1)
        tool(app,"Import")
        app.nav("Transfer(Import(Batches))")
        app.seen("Transfer(Page(Import(Undo(0))))")
        app.nav("Transfer(Page(Import(Undo(0))))")
        app.shot_safe("02-parent-preview")
        app.nav("Transfer(Import(Undo(0)))")
        wait(lambda:not records(app),7)
        app.shot_safe("03-parent-removed")
        app.switch_window(2)
        wait(lambda:not app.has(save),6)
        app.shot_safe("04-child-revoked")
        keycheck("revoked")
        app.state(lambda r:r["layers"]==2)
        assert not app.has(command)
        app.shot_safe("05-child-detail")
        app.nav("Back")
        app.state(lambda r:r["layers"]==1)
        assert not app.has(f"RecordOpen({key})")
        app.shot_safe("06-child-list")
        app.safe_trace(marker)
        assert not list((app.root/"Exports").glob("*.md"))
    finally:
        if app.id!=2:app.switch_window(2)
        app.msg(16)
        time.sleep(.45)

        app.switch_window(1)
    app.clear_layers()
    app.report("source-removed",key=key,replayed=False,files_written=0)
    return not records(app)

def studio(app):
    tool(app,"Screenshot")
    app.nav("Screen(Visible)")
    app.state(lambda s:s["top"]=="截图标注" and not s["studio"]["busy"],16)
    app.nav("Screen(Preview)")
    app.nav("Screen(Note)")
    key=wait(lambda:records(app),8)[0][0]
    app.state(lambda s:not s["studio"]["busy"])
    app.shot_safe("01-saved-studio")
    delete(app,key)
    app.clear_layers()
    tool(app,"Screenshot")
    app.shot_safe("03-current-picture")
    if app.has("Screen(Preview)"):
        app.nav("Screen(Preview)")
    elif app.has("Screen(Inspect)"):
        app.nav("Screen(Inspect)")
        app.nav("Screen(Preview)")
    app.nav("Screen(Note)")
    wait(lambda:len(records(app))==1 and records(app)[0][0]!=key,8)
    app.state(lambda s:not s['studio']['busy'])
    app.shot_safe("04-save-again")
    updated=records(app)
    app.report("screenshot-resave-after-removal",original=key,now=updated,top=app.state()["top"],
              errors=app.state()["error_count"])
    return len(updated)==1 and updated[0][0]!=key


def attachment(app):
    import io
    from PIL import Image, ImageChops
    from screen import cleanup,inspect
    tool(app,"Screenshot")
    app.nav("Screen(Visible)")
    original=inspect(app)["size"]
    app.nav("Screen(Preview)")
    app.nav("Screen(Note)")
    key=wait(lambda:records(app),8)[0][0]
    app.state(lambda s:not s["studio"]["busy"])
    cleanup(app)
    app.clear_layers()
    button=f"Screen(Attachment({key}, 1))"
    open_record(app,key)
    app.nav(button)
    assert inspect(app)["size"]==original
    assert not app.has("Screen(Agent)") and not app.has("Screen(Ai)")
    app.shot_safe("01-parent-attachment")
    cleanup(app)
    app.clear_layers()
    tool(app,"Note")
    app.nav("Float")
    try:
        app.switch_window(2)
        app.nav(f"RecordOpen({key})")
        app.seen(button)
        app.shot_safe("02-child-before")
        app.nav(button)
        child=app.state(lambda s:s["top"]=="截图标注" and not s["studio"]["busy"],9)
        assert child["studio"]["size"]==original and child["studio"]["proof"]
        visible=[label for _,label,_,_ in child["hits"] if label.startswith("Screen(")]
        assert not any(k in visible for k in ["Screen(Agent)","Screen(Ai)","Screen(Note)","Screen(Undo)","Screen(Brush(Mask))"])
        app.shot_safe("03-child-after")
        # QA deliberately keeps the physical z-order intact. Verify the
        # independent tool's toggle by comparing only its own drawing area.
        x,y,w,h=next(area for _,label,area,_ in child["hits"] if label=="Panel(Top)")
        def top_button(file):
            with Image.open(app.folder/(file+".png")) as im:
                scale=im.width/child["popup"][2]
                return im.crop(tuple(round(n*scale) for n in (x+2,y+2,x+w-2,y+h-2))).convert("RGB")
        app.nav("Panel(Top)")
        app.nav("Screen(Zoom(1))")
        app.shot_safe("03b-child-zoom")
        on,off=map(top_button,("03b-child-zoom","03-child-after"))
        pixels=sum(1 for px in ImageChops.difference(on,off).getdata() if max(px)>8)
        assert pixels>on.width*on.height//4
        app.nav("Panel(Top)")
        app.nav("Screen(Fit)")
        app.nav("Screen(Save)")
        app.state(lambda s:s["studio"]["saved"] and not s["studio"]["busy"])
        app.shot_safe("04-child-saved")
        (file,)=list((app.root/"Screenshots").glob("*.png"))
        (encoded,)=app.db("select encoded from screenshots where record=?",key)[0]
        with Image.open(io.BytesIO(encoded)) as source, Image.open(file) as actual:
            assert source.size==actual.size==tuple(original)
            assert source.convert("RGBA").tobytes()==actual.convert("RGBA").tobytes()
        app.report("attachment-verified",bytes=file.stat().st_size,original=original,controls=visible,copy_equal=True,top_pixels=pixels)
        app.nav("Panel(Merge)")
        app.switch_window(1)
        parent=app.state(lambda s:s["panel"] and s["panel"]["state"]!="Child",6)
        assert parent["studio"]["size"] is None
        app.shot_safe("05-parent-after")
        app.report("attachment-detached",initial_size=original,
                   child=[child["top"],child["studio"]],parent=[parent["top"],parent["studio"]])
        return True
    finally:
        if app.id==2:
            if app.owns(app.hwnd):app.msg(16)
            time.sleep(.4)
            app.switch_window(1)



def run(name,app):
    case={"study_draft":draft,"study_studio":studio,"study_portal":portal,"study_attachment":attachment}[name]
    app.ready(True)
    assert case(app), f"{name} reached the wrong terminal state"
    app.report("study-checked",case=name,errors=app.state()["error_count"])
