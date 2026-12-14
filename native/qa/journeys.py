"""Installed journeys with no testing feature, app-websocket or renderer injection.

Each test gets local HTML documents, an independent profile, a restricted
WM/UI Automation target, and a read-only observer of actual persisted state.
SQLite busy is delivered by a temporary writer lock with no writes.
"""
from __future__ import annotations
import os, traceback
from contextlib import contextmanager
from datetime import datetime,timezone
from installed import *
from flows import sql
from research import QUOTES

def stamp():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")

def item(app,text,timeout=10):
    return app.item('zhi.action.2',where=lambda r:text in r['name'],timeout=timeout)

def click(app,text):
    app.operate(item(app,text))

def selected(app,tab):
    return app.item(f'zhi.tab.{tab}.0',where=lambda t:t['selected']==1,timeout=14)

def message(app,expected):
    def find_text():
        lines=[x['name'] for x in view(app,'--messages') if x['name'].strip()]
        for s in lines:
            if expected in s:return s
        return None
    try:return wait(find_text,8,'Accessible message '+expected)
    except Exception:
        app.save_access('messages',view(app,'--messages'))
        raise

def shot(app,label):
    app.save_access(label)
    app.shot(label)

def note(app,word,prefix):
    tool(app,'Note')
    editor=app.item('zhi.field.note')
    if not editor['focus']:app.operate(editor)
    app.type(word)
    shot(app,prefix+'-draft')

@contextmanager
def busy_writer(app):
    folder=app.root.resolve()
    assert folder.is_relative_to(app.folder.resolve()) and folder.is_relative_to(TMP.resolve())
    db=sqlite3.connect((folder/'library.sqlite3').as_uri()+'?mode=rw',uri=True,timeout=3)
    try:
        db.execute('BEGIN IMMEDIATE')
        yield
        assert db.total_changes==0
    finally:
        db.rollback()
        db.close()

def reopen(app,a):
    app.clear()
    image=app.evidence()
    app.close()
    assert app.proc.returncode==0
    app.args=app.args[:2]
    app.start()
    app.item('zhi.workspace-new.0',timeout=20)
    assert evidence(app,a)==image

def new_doc(app,site,page):
    n=site.count('owner:')
    app.operate('zhi.tab-new.0')
    app.item('zhi.field.address')
    app.type(site.url+page)
    app.key('enter')
    correct(site,n)
    s=saved(app,lambda b:any(t['url']==site.url+page for t in b['tabs']),page)
    tab=next(t['id'] for t in s['tabs'] if t['url']==site.url+page)
    selected(app,tab)
    return tab

def db_note(app,body):
    return sql(app,'select id,body from records where kind=3 and body=?',body)

def library(app,site,a):
    """Two excerpts, local conclusion, real busy error, restart, jumps and JSON."""
    app.resize(1440,875)
    correct(site)
    s=saved(app,lambda b:any(t['url']==site.url+'/first' for t in b['tabs']),'external document')
    assert not s['providers']
    tabs=[next(t['id'] for t in s['tabs'] if t['url']==site.url+'/first')]
    sources=[]
    for i,quote in enumerate(QUOTES):
        if i:tabs.append(new_doc(app,site,'/second'))
        selected(app,tabs[i])
        app.shot(f'01-selected-{i}')
        tool(app,'Note')
        app.operate('zhi.excerpt.2')
        rows=wait(lambda:sql(app,'select id,workspace,environment,tab,document,url from records where kind=4 and body=?',quote),9,'exact web selection')
        assert len(rows)==1
        rid,ws,env,tab,doc,url=rows[0]
        assert tab==tabs[i] and doc and url==site.url+['/first','/second'][i]
        assert (ws,env)==(s['workspaces'][0]['id'],s['workspaces'][0]['environment'])
        sources.append(rid)
        app.report('excerpt',record=rid,scope=[ws,env],tab=tab,doc=doc,chars=len(quote))
        app.clear()
    tool(app,'Read')
    click(app,'存入资料库')
    wait(lambda:sql(app,'select id from records where kind=5'),8,'a saved readable document')
    shot(app,'02-reading')
    app.clear()
    memo='大雪之后，仍可在开放阅览室阅读。'
    note(app,memo,'03')
    with busy_writer(app):
        app.operate('zhi.save-note.2')
        text=message(app,'草稿保留')
        assert not db_note(app,memo)
        shot(app,'03-busy')
        app.report('writer-busy',actual=text,rows=0)
    app.operate('zhi.save-note.2')
    assert len(wait(lambda:db_note(app,memo),8,'retry without retyping'))==1
    app.clear()
    app.report('retry',characters=len(memo),rows=1)
    for i,quote in enumerate(QUOTES):
        tool(app,'Note')
        # A saved full-text article can contain the entire same selection
        # in its preview. Pick the exact excerpt, not a substring match.
        row=app.item('zhi.action.2',where=lambda v:v['name'].rstrip().endswith(quote))
        app.operate(row)
        click(app,'加入对照')
        item(app,'移出对照')
        if not i:app.clear()
    click(app,'写对照笔记')
    conclusion='两条记录均能定位到各自的出处。'
    edit=app.item('zhi.field.note')
    if not edit['focus']:app.operate(edit)
    app.type(conclusion)
    shot(app,'04-compare')
    click(app,'保存对照笔记')
    rows=wait(lambda:sql(app,'select note,source,note_line from citations order by id'),9,'saved citations')
    assert len(rows)==2 and len({r[0] for r in rows})==1 and [r[1] for r in rows]==sources,rows
    assert [r[2] for r in rows]==[0,0],rows
    nid=rows[0][0]
    assert sql(app,'select title from records where id=?',nid)==[(conclusion,)]
    shot(app,'05-saved')
    app.report('local-compare',note=nid,records=sources,citations=2,model_count=len(s['providers']))
    before=site.count('owner:')
    reopen(app,a)
    correct(site,before)
    assert len(db_note(app,memo))==1
    assert sql(app,'select count(*) from citations where note=?',nid)==[(2,)]
    assert not state(app)['providers']
    for i,tab in enumerate(tabs):
        tool(app,'Library')
        click(app,conclusion)
        choose(app,'zhi.action.2',f'[{i+1}] ')
        selected(app,tab)
        app.no_dialog()
        shot(app,'06-return-'+str(i))
        app.report('jump',index=i,source=sources[i],tab=tab)
    tool(app,'Library')
    click(app,'导出')
    click(app,'导出到新文件')
    path=wait(lambda:next((app.root/'Exports').glob('*.json'),None),9,'local JSON')
    data=json.loads(path.read_text(encoding='utf-8'))
    assert len(data['records'])>=6
    assert all(s in path.read_text(encoding='utf-8') for s in [memo,*QUOTES,conclusion])
    app.report('export',count=len(data['records']),bytes=path.stat().st_size,all_text=True)
    app.clear()

def parking(app,site,a):
    app.resize(1440,875)
    correct(site)
    initial=saved(app,lambda b:any(t['url']==site.url+'/first' for t in b['tabs']),'existing tabs')
    start=next(t['id'] for t in initial['tabs'] if t['url']==site.url+'/first')
    original=[t['id'] for t in initial['tabs']]
    selected(app,start)
    tool(app,'Time')
    click(app,'记录出发页')
    app.clear()
    opened=[new_doc(app,site,'/reference'+str(i)) for i in range(4)]
    tool(app,'Time')
    shot(app,'01-park')
    with busy_writer(app):
        click(app,'暂放并返回')
        response=message(app,'出发点')
        assert not state(app)['sessions']
        assert [t['id'] for t in state(app)['tabs']]==original+opened
        app.report('preserved',response=response,tabs=original+opened)
        shot(app,'02-failed')
    node=item(app,'暂放并返回')
    point=app.point_for(node)
    # The same position is pressed twice while the first commit is pending.
    with busy_writer(app):
        app.click_at(*point,pause=.015)
        app.click_at(*point,pause=.015)
    parked=saved(app,lambda s:len(s['sessions'])==1 and len(s['tabs'])==len(original),'single saved session')
    assert [t['id'] for t in parked['tabs']]==original and len(parked['sessions'][0]['entries'])==5
    selected(app,start)
    shot(app,'03-return')
    app.report('parked',id=parked['sessions'][0]['id'],kept=original,entries=5)
    before=site.count('owner:')
    reopen(app,a)
    correct(site,before)
    selected(app,start)
    originally=site.count('owner:')
    for attempt in range(2):
        tool(app,'Time')
        click(app,'继续')
        app.no_dialog()
        b=saved(app,lambda s:len(s['tabs'])==len(original)+4,'continue saved tabs')
        assert len(b['sessions'])==1
        assert len(set(t['url'] for t in b['tabs']))==len(b['tabs'])
        if not attempt:correct(site,originally)
    shot(app,'04-resumed')
    assert site.count('owner:')==originally+1
    app.report('resumed',opened=len(b['tabs']),requests=site.count('owner:')-originally,attempts=2)

CASES={'library':library,'parking':parking}

def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--styles',default='Lumen,Elegant')
    p.add_argument('--cases',default=','.join(CASES))
    p.add_argument('--production',action='store_true')
    p.add_argument('--movie',action='store_true')
    a=p.parse_args()
    assert __debug__ and a.run.resolve().is_relative_to(TMP.resolve()) and not a.run.exists()
    a.run.mkdir()
    result=[]
    for style in a.styles.split(','):
        assert style in ('Lumen','Elegant')
        for k in a.cases.split(','):
            assert k in CASES
            folder=a.run/(style+'-'+k)
            row=dict(start=stamp(),style=style,case=k,ok=False)
            try:
                with Site('ALPHA') as site:
                    with Client(a.src,folder,args=[site.url+'/first']) as app:
                        try:
                            app.item('zhi.workspace-new.0',timeout=22)
                            row.update(image=evidence(app,a))
                            switch_style(app,style)
                            CASES[k](app,site,a)
                        finally:record_site(app,[site])
                    assert app.proc.returncode==0
                    assert not any(json.loads(line)['name']=='abnormal-close' for line in app.file.read_text('utf8').splitlines())
                    if a.production:assert not (app.root/'qa-window-1.json').exists()
                    row.update(ok=True)
            except Exception as e:
                traceback.print_exc()
                row.update(error=str(e))
            row.update(stop=stamp())
            result.append(row)
            (a.run/'report.json').write_text(json.dumps(result,ensure_ascii=False,indent=1),encoding='utf8')
    if not result or not all(r['ok'] for r in result):raise SystemExit(1)
if __name__=='__main__':main()
