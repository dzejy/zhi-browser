"""B30 script proposals, explicit approval and stale-document invalidation.

An own-session counter observes navigation, ordinary document requests and
suggestions. The clipboard proposal is always declined, even in QA.
"""
from __future__ import annotations
import argparse,json,re,tempfile,time
from pathlib import Path
from sites import Site,Session,QA,wait,show,pick,panel,policy,approve,type_field,open_url
from site_colors import start
from site_restart import digest,PERMISSION

PAGE="""<!doctype html><meta charset=utf-8><title>山谷记录 · 脚本建议</title><link rel=icon href="data:,">
<style>body{margin:0;font:16px/1.7 sans-serif;background:#e7f2fa;color:#173246}
article{width:410px;margin:24px;padding:18px;background:#fff;border-radius:14px}
button{position:fixed;top:238px;left:31px;width:215px;height:56px}</style>
<article><h1>山谷记录</h1><p>本机阅读测试</p></article>
<button>本页切换章节再返回</button>
<script>
const send=value=>fetch('/event?q='+encodeURIComponent(value),{cache:'no-store'});
const marker=document.querySelector('article');
new MutationObserver(()=>send(marker.dataset.proposed)).observe(marker,{attributes:true,attributeFilter:['data-proposed']});
document.querySelector('button').onclick=()=>{
 history.pushState({},'', '/second');
 setTimeout(()=>{history.replaceState({},'','/first');send('changed')},350);
};
send('ready')
</script>"""
OTHER="""<!doctype html><title>授权的新标签</title><h1>谷底的积雪</h1>
<script>fetch('/event?q=destination')</script>"""

SCRIPT="""// ==UserScript==
// @name 阅读助手
// @version 1
// @match %ORIGIN%/first
// @grant GM_notification
// @grant GM.setClipboard
// @grant GM_download
// @grant GM.openInTab
// ==/UserScript==
const el=document.querySelector('article');
try{
 const all=[
    GM_notification('新的一节已整理','山谷记录'),
    await GM.setClipboard('合成摘要'),
    GM_download('/public.md','unused-name.md'),
    await GM.openInTab('/destination')
 ];
 el.dataset.proposed=all.every(v=>v.pending)?'proposed':'unexpected';
}catch{el.dataset.proposed='unexpected'}
"""


def menu(app):
    show(app,'Scripts')
    if any('Go(Main)' in x for x in panel(app)):pick(app,r'Go\(Main\)')


def choose(app,n):
    pick(app,r'Ask\(Offer\(\d+, '+str(n)+r'\)\)')


def fixture(src,folder,a,report):
    a.files={'/first':(PAGE.encode(),'text/html; charset=utf-8'),
             '/destination':(OTHER.encode(),'text/html; charset=utf-8'),
             '/public.md':(b'QA document','text/markdown; charset=utf-8')}
    f=folder/'sample.user.js'
    f.write_text(SCRIPT.replace('%ORIGIN%',a.url),encoding='utf8')
    original=digest(f)
    def requests(path):
        return sum(e.get('path')==path for e in a.events)
    def safe():
        assert not requests('/public.md') and not a.count('unexpected')
        return True
    with Session(src,folder,args=[a.url+'/first']) as app:
        start(app,report['elegant'])
        wait(lambda:a.count('ready'))
        show(app,'Scripts')
        pick(app,r'Go\(Add')
        type_field(app,4,str(f))
        pick(app,r', Import\)',pause=.8)
        app.shot('00-install')
        approve(app,'Install')
        wait(lambda:policy(app))
        pick(app,r'Go\(Item\(1')
        approve(app,PERMISSION)
        wait(lambda:a.count('proposed'))
        time.sleep(.7)
        assert safe() and not a.count('destination')
        app.clear_layers()
        menu(app)
        app.shot('01-queue')
        choose(app,0)
        app.shot('02-notice')
        pick(app,r'Approve\(')
        choose(app,1)
        app.shot('03-decline-clipboard')
        pick(app,r', Reject\)')
        choose(app,2)
        app.shot('04-before-draft')
        pick(app,r'Approve\(',pause=.64)
        app.shot('05-draft')
        current=panel(app)
        report['draft_actions']=[x.split('(')[0] for x in current]
        assert not any('Site(Apply(' in x for x in current),current
        assert any('Transfer(' in x for x in current),current
        assert safe() and not a.count('destination')
        app.clear_layers()
        menu(app)
        choose(app,3)
        app.shot('06-open')
        assert safe() and not a.count('destination')
        pick(app,r'Approve\(',pause=.74)
        wait(lambda:a.count('destination')==1)
        app.state(lambda s:s['web'] and not s['loading'] and not s['popup'])
        app.shot('07-destination')
        # Fresh page, fresh four proposals. No proposal may survive the
        # intervening same-document route, even after the URL returns.
        open_url(app,a.url+'/first')
        wait(lambda:a.count('proposed')>=2)
        time.sleep(.64)
        menu(app)
        choose(app,0)
        pick(app,r', Reject\)')
        app.clear_layers()
        web=app.state(lambda s:len(s['web'])==1 and not s['popup'])['web']
        app.web_click(web[0][0],136,259)
        wait(lambda:a.count('changed'))
        time.sleep(.7)
        menu(app)
        app.shot('08-address-changed')
        assert not any('Ask(Offer(' in item for item in panel(app))
        assert safe() and a.count('destination')==1 and digest(f)==original
        report.update(opened=1,downloads=requests('/public.md'),clipboard='declined',history_invalidated=True)


def run():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--src',required=True,type=Path)
    p.add_argument('--elegant',action='store_true')
    args=p.parse_args()
    src=args.src.resolve()
    if not __debug__ or src.parent!=QA.resolve() or not src.name.startswith('site'):
        raise RuntimeError('Dedicated QA copy required')
    folder=Path(tempfile.mkdtemp(prefix='site-offers-',dir=QA)).resolve()
    print(folder,flush=True)
    report=dict(build={k:digest(src/k) for k in ('zhi5.exe','zhi5.dll','zhi_ui.dll')},
                elegant=args.elegant,passed=False)
    try:
        with Site('ALPHA') as a:fixture(src,folder,a,report)
        report['passed']=True
    finally:
        (folder/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf8')


if __name__=='__main__':run()
