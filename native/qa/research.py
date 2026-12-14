"""M2 offline research, recovery, exact citation targets, and staged parking.
The failure is an actual competing SQLite writer on the disposable profile.
"""
from flows import *

QUOTES=['雪山图书馆位于杭州。馆内图书可借阅。','二层北侧设有一间开放阅览室。']

def state_json(app):
    rows=sql(app,'SELECT state_json FROM profile WHERE singleton=1')
    return json.loads(rows[0][0]) if rows and rows[0][0] else None
def tab_ready(app):
    return app.state(lambda s:s['doc'] and s['web'] and not s['loading'] and
        any(p[0]==s['active'] and p[8] for p in s['page_states']),15)
def lock(app):
    db=sqlite3.connect(app.root/'library.sqlite3',timeout=2)
    db.execute('BEGIN IMMEDIATE')
    return db
def top_change(app,scenario):
    if scenario=='Elegant':
        tool(app,'Style');app.click('Pick(Style)',2)
        app.state(lambda s:s['style']=='Elegant' and not s['writing_prefs'] and not s['trial'],10)
        app.clear_layers()
def parking(app,site):
    first=tab_ready(app)
    old=first['tabs']
    tool(app,'Time')
    app.click('Checkpoint',2)
    for i in range(4):open_url(app,site.url+'/cite'+str(i))
    ready=tab_ready(app)
    app.state(lambda s:sum(p[8] for p in s['page_states'])>=5)
    assert ready['tabs']==old+4
    tool(app,'Time');app.shot('01-before-park')
    prior=app.state()
    wait(lambda:len(state_json(app)['tabs'])==old+4,6)
    db=lock(app)
    try:
        app.click('Park',2,pause=.025)
        app.state(lambda s:s['busy'])
        app.state(lambda s:not s['busy'] and s['error_count']>prior['error_count'])
        assert len(state_json(app)['sessions'])==0
        assert app.state()['tabs']==old+4
        app.report('busy-write-preserved',tabs=old+4)
        app.shot('02-busy')
    finally:
        db.rollback();db.close()
    db=lock(app)
    try:
        x,y,d=app.hit('Park',2)
        app.click_at(x,y,pause=.012)
        app.click_at(x,y,pause=.012)
    finally:db.rollback();db.close()
    s=app.state(lambda s:s['sessions']==1 and not s['busy'] and s['active']==first['active'] and s['tabs']==old,9)
    wait(lambda:len(state_json(app)['tabs'])==old,5)
    saved=state_json(app)['sessions'];assert len(saved)==1 and len(saved[0]['entries'])==5
    app.report('staged',session=saved[0]['id'],active=s['active'],restorable=len(saved[0]['entries']))
    app.shot('03-parked')
    return saved[0]['id'],old
def resume(app,site,session,old):
    tab_ready(app)
    assert app.state()['sessions']==1
    prior=site.count('owner:')
    for i in range(2):
        tool(app,'Time')
        app.click('Resume('+str(session)+', false)',2)
        app.state(lambda s:s['tabs']==old+4 and not s['popup'])
        tab_ready(app)
        assert len(app.state()['web'])==1
    wait(lambda:site.count('owner:')>prior,5)
    assert site.count('owner:')==prior+1
    app.shot('04-resume')
    app.report('resume',logical=old+4,additional_requests=site.count("owner:")-prior,attempts=2)
def collect(app,site):
    for i,quote in enumerate(QUOTES):
        if i:open_url(app,site.url+'/second')
        ready=tab_ready(app)
        app.shot('01-'+str(i)+'-selection')
        tool(app,'Note')
        app.click('Excerpt',2)
        dbrow=wait(lambda:sql(app,'select id,body,workspace,environment,tab,document,url from records where kind=4 and body=?',quote),7)
        assert len(dbrow)==1 and dbrow[0][2:6]==(ready['ws'],ready['env'],ready['active'],ready['doc'])
        app.report('excerpt',record=dbrow[0][0],document=ready['doc'],tab=ready['active'],characters=len(quote))
        app.clear_layers()
    tool(app,'Read')
    app.click('Book(SaveCapture)',2)
    wait(lambda:sql(app,'select id from records where kind=5'),5)
    app.shot('02-reading')
    app.clear_layers()
    tool(app,'Note')
    memo='大雪之后，仍可在开放阅览室阅读。'
    app.type(memo)
    db=lock(app)
    try:
        row=app.state()
        app.click('SaveNote',2)
        wait(lambda:app.state()['focus'].startswith('Some(Memo('),3)
        time.sleep(.55)
        assert not sql(app,'select id from records where kind=3')
        app.shot('03-failed-save')
        assert app.state()['focus']==row['focus']
    finally:db.rollback();db.close()
    app.click('SaveNote',2)
    wait(lambda:sql(app,'select id from records where kind=3 and body=?',memo),5)
    app.clear_layers()
    app.report('retry-note',characters=len(memo),count=1)
    ids=[v[0] for v in sql(app,'select id from records where kind=4 order by id')]
    assert len(ids)==2
    for i,id in enumerate(ids):
        tool(app,'Note')
        wait(lambda:visible(app,'RecordOpen(',2))
        app.panel_click('RecordOpen('+str(id)+')')
        app.click('Book(Toggle('+str(id)+'))',2)
        if i:break
        app.clear_layers()
    app.click('Book(Show(Compose))',2)
    app.type('两条记录均能定位到自己的来源。')
    app.shot('04-compare')
    app.click('Book(Commit)',2)
    wait(lambda:sql(app,'select count(*) from citations')==[(2,)],6)
    app.shot('05-citations')
    noteid=sql(app,'select note from citations limit 1')[0][0]
    assert not app.state()['hub']
    app.report('local-note',note=noteid,sources=ids,citations=2,bridge_active=False)
    return noteid
def recover(app,site,id):
    tab_ready(app)
    assert not app.state()['hub'] and not app.state()['grants']
    assert sql(app,'select count(*) from records where kind=4')==[(2,)]
    assert sql(app,'select count(*) from citations where note=?',id)==[(2,)]
    for i in range(2):
        tool(app,'Library')
        wait(lambda:visible(app,'RecordOpen(',2))
        app.panel_click('RecordOpen('+str(id)+')')
        app.click('Book(Cite('+str(i)+'))',2)
        fresh=tab_ready(app)
        row=sql(app,'select tab from records where kind=4 and body=?',QUOTES[i])
        assert row[0][0]==fresh['active']
        app.shot('06-return-'+str(i))
        app.report('jump',tab=fresh['active'],quote=i,doc=fresh['doc'])
    tool(app,'Library')
    app.click('Book(Show(Export))',2);app.click('Book(Export)',2)
    file=wait(lambda:next((app.root/'Exports').glob('*.json'),None))
    data=json.loads(file.read_text('utf8'))
    assert len(data['records'])>=6
    app.report('export',records=len(data['records']),bytes=file.stat().st_size)
    app.clear_layers()
def main():
    p=argparse.ArgumentParser()
    p.add_argument('--run',type=Path);p.add_argument('--src',type=Path,default=TMP/'dev')
    p.add_argument('--flow',choices=['research','parking'],default='research')
    p.add_argument('--style',choices=['Lumen','Elegant'],default='Lumen')
    p.add_argument('--osr',action='store_true')
    p.add_argument('--crash',action='store_true')
    a=p.parse_args()
    with Site('ALPHA') as site:
        app=Session(a.src,a.run,a.osr,args=[site.url+'/first'])
        try:
            app.start();app.resize(1440,864)
            tab_ready(app);top_change(app,a.style)
            if a.flow=='parking':args=parking(app,site)
            else:args=(collect(app,site),)
            if a.crash:
                assert app.owns(app.hwnd) and app.profile.resolve().is_relative_to(TMP)
                assert app.proc.args==app.args
                app.proc.kill();code=app.proc.wait(10)
                app.report('intentional-force-exit',code=code)
        except Exception:
            if app.proc.poll() is None:app.shot('failure')
            record_site(app,[site]);raise
        finally:app.close()
        if not a.crash:assert app.proc.returncode==0
        with Session(a.src,app.folder,a.osr) as next_app:
            try:
                next_app.resize(1440,864)
                if a.flow=='parking':resume(next_app,site,*args)
                else:recover(next_app,site,*args)
                assert next_app.state()['style']==a.style
            finally:record_site(next_app,[site])
if __name__=='__main__':main()
