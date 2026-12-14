"""Same software, independent fixture roots. No outside credentials or registry."""
from installed import Client, view, submit, saved, wait, switch_style, Site, TMP
from fixture import record
from gallery import stamp, save
from pathlib import Path
import hashlib, json, base64, secrets, argparse, sqlite3, contextlib

def sha(data):
    return hashlib.sha256(data).hexdigest()

def fake(root, tag):
    # A sealed-slot test envelope, deliberately not a usable login.
    file=root/'local-sealed.sqlite3'
    with file.open('xb'):pass
    with contextlib.closing(sqlite3.connect(file)) as db:
        db.executescript("""PRAGMA application_id=0x5A48534C;PRAGMA user_version=1;
            CREATE TABLE host(id INTEGER PRIMARY KEY CHECK(id=1),nonce TEXT NOT NULL,checksum TEXT NOT NULL) STRICT;
            CREATE TABLE sealed(id TEXT PRIMARY KEY,value TEXT NOT NULL,checksum TEXT NOT NULL) STRICT,WITHOUT ROWID;""")
        nonce=secrets.token_hex(16)
        slot=sha((nonce+'\0'+tag).encode())
        value='zhi5.dpapi.1.'+base64.b64encode(tag.encode()*5).decode()
        with db:
            db.execute('insert into host values(1,?,?)',(nonce,sha(nonce.encode())))
            db.execute('insert into sealed values(?,?,?)',(slot,value,sha((slot+'\0'+value).encode())))
    return sha(file.read_bytes()),value

def check_home(app,style):
    app.resize(1440,860)
    app.item('zhi.field.home')
    wait(lambda:len([v for v in view(app) if v['id'].startswith('zhi.link.')])==54,12,'54 native quick links')
    s=saved(app,lambda s:s['prefs']['style']==style,'style')
    assert s['prefs']['categories']==expected
    assert not next(app.root.glob('qa-window-*'),None)
    return s

def check_db(folder,tag):
    db=folder/'profile/Default/library.sqlite3'
    with contextlib.closing(sqlite3.connect(db.as_uri()+'?mode=ro',uri=True)) as con:
        assert con.execute('pragma quick_check').fetchone()==('ok',)
        return {k for k, in con.execute('select distinct kind from records where instr(url,?)>0',(tag,))}

def absent(folder,tokens):
    markers=[t.encode(enc) for t in tokens for enc in ('utf8','utf-16-le')]
    count=0
    for file in folder.rglob('*'):
        assert not file.is_symlink()
        if not file.is_file():continue
        assert all(t not in file.name for t in tokens)
        with file.open('rb') as f:
            carry=b''
            while data:=f.read(4*1024*1024):
                data=carry+data
                assert not any(t in data for t in markers),file.name
                carry=data[-1024:]
        count+=1
    assert count>0
    return count

def run():
    folder=args.run.resolve()
    assert folder.is_relative_to(TMP.resolve()) and folder!=TMP.resolve()
    folder.mkdir()
    a,b=folder/'A',folder/'B'
    token='fixture'+secrets.token_hex(13)
    report=dict(start=stamp(),tag_sha256=sha(token.encode()),phases=[],passed=False)
    def phase(label,**kw):
        report['phases'].append(dict(label=label,at=stamp(),**kw))
        save(folder/'report.json',report)
    with Site('ALPHA') as site:
        url=site.url+'/first?control='+token
        with Client(args.previous,a) as app:
            check_home(app,'Lumen')
            app.shot('a-first')
            switch_style(app,'Elegant')
            check_home(app,'Elegant')
            submit(app,url)
            wait(lambda:site.count('owner:'),20,'A document')
            app.operate('zhi.tool.Star.0')
            app.operate('zhi.save-star.2')
            app.no_dialog()
            wait(lambda:{1,2}<=check_db(a,token),12,'A bookmark and history')
            phase('A previous',hashes=app.evidence())
        before=record(app.root/'library.sqlite3')
        envelope,value=fake(app.root,token)
        for index in (1,2):
            with Client(args.src,b) as fresh:
                check_home(fresh,'Lumen')
                assert not check_db(b,token)
                fresh.shot('b-first-'+str(index))
                switch_style(fresh,'Elegant')
                check_home(fresh,'Elegant')
                fresh.shot('b-elegant-'+str(index))
                switch_style(fresh,'Lumen')
            phase('B clean '+str(index),checked_files=absent(fresh.profile,[token,value]),hashes=fresh.evidence())
            if index==1:
                with Client(args.src,a) as resumed:
                    resumed.item('zhi.field.address')
                    s=saved(resumed,lambda x:x['prefs']['style']=='Elegant','A explicit preference')
                    assert s['prefs']['categories']==expected and s['prefs']['layouts']==before['prefs']['layouts']
                    assert {1,2}<=check_db(a,token)
                    assert not next(resumed.root.glob('qa-window-*'),None)
                    resumed.shot('a-upgraded')
                assert sha((resumed.root/'local-sealed.sqlite3').read_bytes())==envelope
                phase('A current',hashes=resumed.evidence(),bookmark=True,history=True,synthetic_envelope_preserved=True)
    report.update(passed=True,finished=stamp(),runtime_files=absent(args.src,[token,value]))
    save(folder/'report.json',report)

if __name__=='__main__':
    parser=argparse.ArgumentParser()
    for name in ['src','previous','run']:parser.add_argument('--'+name,type=Path,required=True)
    args=parser.parse_args()
    raw=(Path(__file__).resolve().parents[1]/'assets/home.json').read_bytes()
    assert sha(raw)=='39e0d96db572339c0a2a09ba4b7e7742cc002f157b0f4f6469009f5fa862b5ab'
    expected=json.loads(raw)
    assert [len(g['links']) for g in expected]==[9]*6
    for path in (args.src,args.previous):assert path.resolve().is_relative_to(TMP.resolve())
    run()
