"""T17 restart, permission and recovery tests, two synthetic origins only.

Uses the QA build's normal website controls. No tool mutates a live profile or
tries to read decrypted contents. Negative control profiles are created under
the same unique run folder and never replace an existing policy.
"""
import argparse,hashlib,json,tempfile,time
from pathlib import Path
from sites import (Site,Session,BODY,PAGE,QA,pick,show,tool,type_field,panel,
                   wait,policy,approve)
from flows import open_url
from qa_cleanup import make_scratch

EFFECT='style:16px|rgb(24, 56, 80)|'
PERMISSION='Authorize.*script: true.*always: true'


def source(root,site,extension):
    folder=root/'source'
    folder.mkdir()
    if extension:
        file=folder/'manifest.json'
        manifest={'manifest_version':3,'version':'1.0','name':'雪线计数器','permissions':['storage'],
                  'content_scripts':[{'matches':[site.url+'/*'],'js':['local.js']}]}
        file.write_text(json.dumps(manifest,ensure_ascii=False),encoding='utf-8')
        (folder/'local.js').write_text("""
        const count=(await chrome.storage.local.get({count:0})).count+1;
        await chrome.storage.local.set({count});
        document.querySelector('article').dataset.test='restart-'+count;
        """,encoding='utf-8')
    else:
        file=folder/'snow.user.js'
        file.write_text("""// ==UserScript==
// @name 雪线计数器
// @namespace local.qa
// @version 1.0
// @match %s/*
// @grant GM_getValue
// @grant GM_setValue
// ==/UserScript==
const n=GM_getValue('count',0)+1;
GM_setValue('count',n);
document.querySelector('article').dataset.test='restart-'+n;
"""%site.url,encoding='utf-8')
    return file


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def count(site,number):
    return site.count(EFFECT+'restart-'+str(number))


def close_web(app):
    app.clear_layers()
    row=app.state()
    assert row['doc'] and row['web']
    app.click('Close('+str(row['active'])+')',0)
    app.state(lambda s:not s['web'] and s['active']!=row['active'])


def staged(args,stage,run,site):
    app=Session(args.src,run,args=[site.url+'/first'])
    app.report('phase',stage=stage)
    return app


def ready(app,site,previous):
    app.resize(1280,760)
    app.state(lambda s:s['doc']>0 and not s['loading'] and s['web'],20)
    wait(lambda:site.count('ready')>previous)


def verify(args,run,site,other,report):
    toolname='Extensions' if args.extension else 'Scripts'
    path=source(run,site,args.extension)
    original=digest(path)
    for listener in (site,other):
        listener.files={'/first':(PAGE.replace('%BODY%',BODY).encode('utf-8'),'text/html; charset=utf-8')}
    with staged(args,'install',run,site) as app:
        ready(app,site,0)
        if args.elegant:
            tool(app,'Style')
            app.click('Pick(Style)')
            app.clear_layers()
        show(app,toolname)
        pick(app,r'Go\(Add')
        type_field(app,8 if args.extension else 4,str(path))
        pick(app,r', Import\)',pause=.8)
        app.shot('00-offer')
        approve(app,'Install')
        file=wait(lambda:policy(app))
        assert file.parent==app.root and not count(site,1)
        pick(app,r'Go\(Item\(1')
        approve(app,PERMISSION)
        wait(lambda:count(site,1))
        time.sleep(.45)
        app.shot('01-installed')
        close_web(app)
    payload=file.read_bytes()
    envelope=json.loads(payload)
    assert set(envelope)=={'schema','dpapi_user'} and envelope['schema']==1
    assert all(v not in payload for v in (site.url.encode(),b'restart-',b'GM_setValue',
                                         b'chrome.storage','雪线计数器'.encode()))
    assert path.is_file() and digest(path)==original
    detached=run/'detached'
    assert path.parent.resolve().parent==run and path.parent.name=='source' and not detached.exists()
    path.parent.rename(detached)
    assert not path.exists()
    report.update(offline_source=True,encrypted=True)
    old=site.count('ready')
    with staged(args,'restart-without-source',run,site) as app:
        ready(app,site,old)
        wait(lambda:count(site,2))
        wait(lambda:file.read_bytes()!=payload)
        app.shot('02-restarted')
        # Use the normal update flow with a now-unavailable original. An
        # interrupted update must not replace the installed source or grants.
        show(app,toolname)
        pick(app,r'Go\(Item\(1')
        pick(app,r'Update\(1\)')
        type_field(app,8 if args.extension else 4,str(path))
        unchanged=file.read_bytes()
        pick(app,r', Import\)',pause=.72)
        app.shot('02b-unavailable-update')
        assert any(', Import)' in action for action in panel(app))
        assert not any('Ask(Install' in action for action in panel(app))
        assert file.read_bytes()==unchanged and not path.exists() and count(site,2)==1
        report['offline_update_unchanged']=True
        app.clear_layers()
        open_url(app,other.url+'/first')
        wait(lambda:other.count('ready'))
        wait(lambda:other.count(EFFECT))
        time.sleep(.7)
        assert not other.count(EFFECT+'restart-')
        app.shot('03-other-origin')
        second=app.state()['active']
        app.click('Close('+str(second)+')',0)
        app.state(lambda s:s['web'] and s['active']!=second)
        close_web(app)
    assert count(site,1)==count(site,2)==1
    report.update(reloaded_storage=True,foreign_uses=0)
    # The ciphertext is bound to the correct Windows user AND policy path.
    # Use a new profile and only a copy to exercise offline failure recovery.
    invalid=run/'other-root'
    copied=invalid/'profile'/'Default'/'sites-v1.json'
    invalid.mkdir()
    make_scratch(invalid/'profile')
    copied.parent.mkdir()
    payload=file.read_bytes()
    with copied.open('xb') as w:w.write(payload)
    old=site.count('ready')
    with staged(args,'copied-policy',invalid,site) as app:
        ready(app,site,old)
        show(app,toolname)
        assert not any('Go(Item(1))' in x for x in panel(app))
        show(app,'Privacy')
        pick(app,'BlockPrompts')
        app.shot('04-protected')
        assert not count(site,3)
        close_web(app)
    assert copied.read_bytes()==payload and file.read_bytes()==payload
    report['copy_locked']=True
    old=site.count('ready')
    with staged(args,'revoke',run,site) as app:
        ready(app,site,old)
        wait(lambda:count(site,3))
        wait(lambda:file.read_bytes()!=payload)
        show(app,toolname)
        pick(app,r'Go\(Item\(1')
        approve(app,r'Revoke\(1')
        app.shot('05-revoked')
        close_web(app)
    old=site.count('ready')
    with staged(args,'restart-revoked',run,site) as app:
        ready(app,site,old)
        show(app,toolname)
        pick(app,r'Go\(Item\(1')
        assert not count(site,4)
        approve(app,r'ClearStore\(1')
        approve(app,PERMISSION)
        wait(lambda:count(site,1)==2)
        app.shot('06-storage-reset')
        approve(app,r'Remove\(1')
        assert not any('Go(Item(1))' in x for x in panel(app))
        close_web(app)
    assert (detached/path.name).is_file() and digest(detached/path.name)==original
    report.update(revoke_persists=True,cleared_counter=True,uninstalled_source_unchanged=True,
                  sequence=[r['q'].split('|')[-1] for r in site.events if r['q'].startswith(EFFECT+'restart-')])
    assert report['sequence']==['restart-1','restart-2','restart-3','restart-1']


def run():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--extension',action='store_true')
    p.add_argument('--elegant',action='store_true')
    args=p.parse_args()
    args.src=args.src.resolve()
    if not __debug__ or not args.src.is_relative_to(QA.resolve()):
        raise RuntimeError('Require a dedicated QA copy and active assertions')
    folder=Path(tempfile.mkdtemp(prefix='restart-',dir=QA)).resolve()
    print(folder,flush=True)
    report=dict(build={key:digest(args.src/key) for key in ('zhi5.exe','zhi5.dll','zhi_ui.dll')},
                extension=args.extension,elegant=args.elegant,passed=False)
    try:
        with Site('ALPHA') as original,Site('BRAVO') as foreign:
            verify(args,folder,original,foreign,report)
        report['passed']=True
    finally:
        (folder/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf-8')


if __name__=='__main__':run()
