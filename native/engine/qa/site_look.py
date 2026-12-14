"""P927 hit testing, layout preview and per-origin recovery on owned windows."""
from __future__ import annotations
import argparse,json,tempfile,time
from pathlib import Path
from sites import Site,Session,QA,wait,show,pick,panel,open_url,policy,type_field
from site_colors import start
from site_restart import digest

PAGE="""<!doctype html><meta charset=utf-8><link rel=icon href="data:,"><title>山谷观察 · 排版</title>
<style>
body{margin:0;color:#123741;background:#ecf4f6;font:16px/1.7 sans-serif}
article{font-size:16px;width:354px;padding:24px}
aside{position:absolute;left:22px;top:114px;width:242px;height:104px;background:white;padding:12px;border-radius:16px}
form{position:absolute;left:22px;top:325px;width:290px;height:70px}
</style>
<article>风沿着山谷吹来，积雪照亮了小径。</article>
<aside id=%CARD%>短篇索引<br>下一站 · 雪峰</aside>
<section id=account-panel><form><input autocomplete=off placeholder=仅测试保护不填内容></form></section>
<script>
const send=v=>fetch('/event?q='+encodeURIComponent(v),{cache:'no-store'});
let prior='';
function inspect(){
 const text=getComputedStyle(document.querySelector('article'));
 const item=getComputedStyle(document.querySelector('aside'));
 if(document.querySelector('form').getClientRects().length===0)send('unexpected-form-hidden');
 const q=[text.fontSize,getComputedStyle(document.body).maxWidth,
   item.display==='none'?'hidden':item.outlineStyle==='solid'?'outline':'plain'].join('/');
 if(q!==prior){prior=q;send(q)}
}
new MutationObserver(inspect).observe(document.head,{childList:true});
const guide=document.querySelector('aside');
const deadline=performance.now()+26000;
function highlight(){
 if(guide.getAnimations().length && getComputedStyle(guide).outlineStyle==='solid'){
    send('highlight');
    Promise.allSettled(guide.getAnimations().map(a=>a.finished)).then(()=>{
      if(guide.hasAttribute('style'))send('unexpected-inline-style');
      else send('highlight-ended');
    });
 }else if(performance.now()<deadline)requestAnimationFrame(highlight)
}
requestAnimationFrame(highlight);
for(const name of ['pointerdown','click','submit']){
 document.addEventListener(name,e=>{send('unexpected-'+name);e.preventDefault()},true)
}
inspect()
</script>"""


def tools(app):
    show(app,'Scripts')
    if not any('Tune(' in item for item in panel(app)):pick(app,r'Go\(Look')


def fixture(src,folder,a,b,report):
    for site in (a,b):
        site.files={k:(PAGE.replace('%CARD%',v).encode(),'text/html; charset=utf-8')
                    for k,v in [('/first','guide'),('/changed','replaced')]}
    with Session(src,folder,args=[a.url+'/first']) as app:
        start(app,report['elegant'])
        def stage(name,site,expected,count=1):
            wait(lambda:site.count(expected)>=count,12)
            time.sleep(.33)
            observed=[e['q'] for e in site.events if e['q'] and not e['q'].startswith('highlight')]
            report['steps'].append([name,observed[-1]])
            assert observed[-1]==expected and not site.count('unexpected-'),observed
            app.shot(name)
        stage('00-original',a,'16px/none/plain')
        tools(app)
        pick(app,r', Pick\)')
        state=app.state(lambda s:s['web'] and not s['popup'])
        app.web_click(state['web'][0][0],139,156)
        wait(lambda:a.count('highlight')>0)
        app.shot('01-picked')
        wait(lambda:a.count('highlight-ended')>0)
        report.update(highlighted=True)
        tools(app)
        app.shot('01-selection')
        pick(app,r', Adopt\)')
        pick(app,r', Preview\)')
        stage('02-preview',a,'16px/none/outline')
        pick(app,r', Hide\)')
        stage('03-hidden',a,'16px/none/hidden')
        pick(app,r'Tune\(2, 0\)')
        pick(app,r'Tune\(0, -80\)')
        stage('04-tuned',a,'18px/880px/hidden')
        pick(app,r'Restore\(0\)')
        stage('05-individual',a,'18px/880px/plain')
        pick(app,r', Hide\)')
        stage('06-again',a,'18px/880px/hidden',2)
        pick(app,r', SaveLook\)')
        file=wait(lambda:policy(app))
        original=file.read_bytes()
        assert b'#guide' not in original
        app.clear_layers()
        app.key('f5')
        stage('07-reloaded',a,'18px/880px/hidden',3)
        open_url(app,b.url+'/first')
        stage('08-other-port',b,'16px/none/plain')
        open_url(app,a.url+'/changed')
        wait(lambda:a.count('18px/880px/plain')>=2)
        tools(app)
        stage('09-missing',a,'18px/880px/plain',2)
        assert file.read_bytes()==original
        pick(app,r', ResetLook\)')
        stage('10-reset',a,'16px/none/plain',4)
        pick(app,r', SaveLook\)')
        wait(lambda:file.read_bytes()!=original)
        app.clear_layers()
        open_url(app,a.url+'/first')
        stage('11-recovered',a,'16px/none/plain',5)
        assert not app.state()['error']
        # No credential is created or entered. Reject hiding a parent of an
        # ordinary form and reject saving the unsuccessful draft.
        original=file.read_bytes()
        tools(app)
        type_field(app,5,'#account-panel')
        pick(app,r', Hide\)',pause=.7)
        app.shot('12-form-parent')
        pick(app,r', SaveLook\)',pause=.7)
        app.shot('13-refuse-save')
        report.update(form_visible=a.count('unexpected-form-hidden')==0,
                      policy_unmodified=file.read_bytes()==original)
        assert report['form_visible'] and report['policy_unmodified']
        pick(app,r'Restore\(0\)')
        pick(app,r'Tune\(2, 0\)')
        pick(app,r', SaveLook\)')
        wait(lambda:file.read_bytes()!=original)
        app.clear_layers()
        app.key('f5')
        stage('14-edit-valid',a,'18px/none/plain',2)


def run():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--src',required=True,type=Path)
    p.add_argument('--elegant',action='store_true')
    args=p.parse_args()
    src=args.src.resolve()
    if not __debug__ or src.parent!=QA.resolve() or not src.name.startswith('site'):
        raise RuntimeError('Dedicated QA copy required')
    folder=Path(tempfile.mkdtemp(prefix='site-look-',dir=QA)).resolve()
    print(folder,flush=True)
    report=dict(build={k:digest(src/k) for k in ('zhi5.exe','zhi5.dll','zhi_ui.dll')},
                elegant=args.elegant,passed=False,steps=[])
    try:
        with Site('ALPHA') as a,Site('BRAVO') as b:fixture(src,folder,a,b,report)
        report['passed']=True
    finally:
        (folder/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf8')


if __name__=='__main__':run()
