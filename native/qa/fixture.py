"""Pristine synthetic data, pre-launch only. Only accept a new profile folder
below the current test batch. Never edit the source or an active database."""
from accessible import Client,TMP,Path,wait
import sqlite3, hashlib, json, copy

def record(path):
    db=sqlite3.connect(path.absolute().as_uri()+'?mode=ro',uri=True,timeout=3)
    try:
        row=db.execute('SELECT state_json,sha256 FROM profile WHERE singleton=1').fetchone()
        if not row or not row[0]:return None
        assert hashlib.sha256(row[0].encode('utf-8')).hexdigest()==row[1]
        return json.loads(row[0])
    finally:db.close()

class Seed:
    def __init__(self,src,output):
        self.output=Path(output).resolve()
        assert self.output.is_relative_to(TMP.resolve()) and self.output!=TMP.resolve()
        self.src=Path(src).resolve()
        self.seed=self.output/'pristine'
        if self.seed.exists():raise ValueError('Expected a new batch without existing profiles.')
        with Client(src,self.seed) as app:
            app.item('zhi.field.home',timeout=20)
            self.file=app.root/'library.sqlite3'
            self.build=app.evidence()
        initial=record(self.file)
        assert initial and len(initial['workspaces'])==1 and len(initial['tabs'])==1
        assert initial['tabs'][0]['url']=='zhi://newtab' and not initial['providers']
        self.initial=initial
    def prepare(self,subdir,edit=None,args=(),kind=Client):
        folder=(self.output/subdir).resolve()
        assert folder.is_relative_to(self.output) and not folder.is_relative_to(self.seed) and folder!=self.output
        if folder.exists():raise ValueError('Refusing to replace a prior test.')
        app=kind(self.src,folder,args=args)
        app.root.mkdir(parents=True,exist_ok=False)
        dest=app.root/'library.sqlite3'
        db=sqlite3.connect(dest)
        src=sqlite3.connect(self.file.as_uri()+'?mode=ro',uri=True)
        try:
            src.backup(db)
            state=copy.deepcopy(self.initial)
            if edit is not None:edit(state)
            raw=json.dumps(state,ensure_ascii=False,separators=(',',':'))
            with db:
                assert db.execute('UPDATE profile SET state_json=?,sha256=?,state_revision=state_revision+1 WHERE singleton=1',
                        (raw,hashlib.sha256(raw.encode('utf8')).hexdigest())).rowcount==1
                assert db.execute('PRAGMA quick_check').fetchone()==('ok',)
        finally:src.close();db.close()
        assert state==record(dest)
        return app

def add_tabs(state,urls,active=0):
    tabs=state['tabs']
    assert len(tabs)==1 and tabs[0]['id']==1
    for i,url in enumerate(urls):
        from urllib.parse import urlsplit
        u=urlsplit(url)
        assert url in ('zhi://newtab','zhi://blank') or (u.scheme=='http' and u.hostname=='127.0.0.1')
        tab=copy.deepcopy(tabs[0])
        if i==0:tabs.clear()
        tab.update(id=i+1,url=url,title='资料页 '+str(i+1))
        tabs.append(tab)
    state['workspaces'][0]['active']=tabs[active]['id']
    state['next_id']=max(len(tabs)+1,state['next_id'])