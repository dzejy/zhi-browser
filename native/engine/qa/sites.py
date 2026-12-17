"""End-to-end site tools via one passive QA profile and real HWND hit targets."""
from __future__ import annotations
import argparse,hashlib,json,os,re,subprocess,sys,tempfile,time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[3]
QA=ROOT/'tmp/v5/cef'
sys.path.insert(0,str(ROOT/'native/qa'))
from window import Session,wait
from flows import Site,tool,visible,open_url

PAGE="""<!doctype html><html lang="zh-CN"><meta charset="UTF-8">
<title>霜雪观察站 · 智浏览器测试页</title>
<style>
body{margin:0;background:#edf5fa;color:#183850;font:16px/1.6 "Microsoft YaHei UI",sans-serif}
header{background:#244969;color:#fff;padding:18px 8%;letter-spacing:3px}
main{max-width:600px;margin:auto;padding:18px 30px}article{margin:16px 0;padding:18px;background:#fff;border-radius:16px}
h1{font-size:28px;margin:0}p{margin:10px 0}
video{display:block;width:300px;max-width:100%;background:#15233a}
input{display:block;width:220px;font-size:14px;margin:12px 0;padding:8px}
</style>
<header>山野记录　/　霜雪观察站</header>
<main>
<h1>落雪以后，气温为什么会回升？</h1>
<p>这是仅用于浏览器验证的本机合成文档。</p>
<article id="reading">积雪像一层薄毯，减慢了地面热量的散失。山谷中的气温还会受到气流和云层的影响。</article>
<section id=card>%BODY%</section>
</main>
<script>
const send=id=>fetch('/event?q='+encodeURIComponent(id),{cache:'no-store'}).catch(()=>{});
const tag=document.querySelector('article');
let last='';
setInterval(()=>{
  const n=[getComputedStyle(tag).fontSize,getComputedStyle(tag).color,tag.dataset.test||''].join('|');
  if(n!==last){last=n;send('style:'+n)}
},250);
const video=document.querySelector('video');
if(video){
  video.addTextTrack('captions','测试字幕','zh');video.addTextTrack('subtitles','English','en');
  for(const type of ['loadedmetadata','ratechange','volumechange','play','pause']){
    video.addEventListener(type,()=>send('media:'+type+':'+video.playbackRate+':'+Math.round(video.volume*100)))
  }
}
const form=document.querySelector('form');
if(form) {
  form.addEventListener('submit',e=>{e.preventDefault();send('unexpected-submit')});
  form.addEventListener('input',()=>{if(form.elements[0].value&&form.elements[1].value)send('both-filled')});
}
send('ready')
</script>"""
LOGIN='<form method="post" action="/never-submit"><input placeholder="合成账号" autocomplete="username"><input type=password placeholder="合成测试口令" autocomplete="current-password"></form>'
VIDEO='<video src="/pattern.webm" muted loop playsinline autoplay controls></video>'
BODY='<p>更多信息由独立环境中的本地数据提供。刷新此页可重新核对显示效果。</p>'


def setup(folder,site,flow):
    upload=folder/'pattern.webm'
    site.files={}
    body=LOGIN if flow in ('vault','accounts') else VIDEO if flow=='media' else BODY
    if flow=='media':
        subprocess.run(['ffmpeg','-loglevel','error','-nostdin','-f','lavfi','-i',
            'testsrc2=duration=7:size=300x170:rate=15','-an','-c:v','libvpx','-threads','1',
            '-n',str(upload)],check=True,timeout=28,creationflags=subprocess.CREATE_NO_WINDOW)
        site.files['/pattern.webm']=(upload.read_bytes(),'video/webm')
    site.files['/first']=(PAGE.replace('%BODY%',body).encode('utf-8'),'text/html; charset=utf-8')


def panel(app):
    s=app.state(lambda s:s['popup'] and s['hits'])
    return [name for _,name,r,d in s['hits'] if d==2]


def show(app,name):
    app.clear_layers()
    tool(app,name)
    hits=panel(app)
    app.report('site_panel',tool=name,items=hits)
    assert any('Site(Apply(' in x and f', {name}, ' in x for x in hits),hits
    app.shot(name)


def overview(app,site):
    for name in ['Privacy','Scripts','Extensions','Media','Filter','Passwords']:
        show(app,name)
        app.clear_layers()


def pick(app,pattern,pause=.35):
    rex=re.compile(pattern)
    for move in range(27):
        state=app.state(lambda s:s['popup'] and s.get('panel'))
        match=next((a for _,a,r,d in state['hits'] if d==2 and rex.search(a)),None)
        if match:
            app.click(match,2,pause=pause)
            return
        if move in (0,1):time.sleep(.28);continue
        if move==2 and state['panel']['scroll']>0:
            app.key('home')
        else:
            x,y,w,h=state['popup']
            app.wheel(x+w*.46,y+h*.65,-2)
    raise AssertionError((pattern,panel(app)))


def type_field(app,num,value):
    pick(app,rf'Site\({num}\)')
    app.state(lambda s:s['focus']==f'Some(Site({num}))')
    app.type(value)


def approve(app,action=None):
    if action:pick(app,r'Ask\('+action)
    pick(app,r'Approve\(',pause=.61)


def policy(app):
    return next(app.root.rglob('sites-v1.json'),None)


def privacy(app,site):
    show(app,'Privacy')
    pick(app,'BlockPrompts')
    file=wait(lambda:policy(app))
    previous=file.read_bytes()
    assert site.url.encode() not in previous
    pick(app,'Language')
    wait(lambda:file.read_bytes()!=previous)
    approve(app,r'ThirdParty\(true')
    pick(app,'CheckPermissions',pause=.6)
    app.shot('permissions')
    approve(app,r'SetPermission.*Notifications.*Ask.*true')
    approve(app,r'SetPermission.*Notifications.*Block.*false')
    app.shot('permissions-reset')
    app.clear_layers()
    show(app,'Filter')
    pick(app,r'Go\(EditFilter')
    pick(app,r'Example')
    app.shot('filter-import')
    previous=file.read_bytes()
    pick(app,'SaveFilter')
    wait(lambda:file.read_bytes()!=previous)
    app.shot('filter-saved')


def media(app,site):
    show(app,'Media')
    pick(app,r'Speed\(150\)')
    wait(lambda:site.count('media:ratechange:1.5:'))
    pick(app,r'Adjust\(-10')
    wait(lambda:site.count('media:volumechange:1.5:90'))
    pick(app,r'Playback\(CaptionNext\)')
    pick(app,'Remember')
    wait(lambda:policy(app))
    app.shot('media-changed')
    app.clear_layers()
    app.key('f5')
    wait(lambda:site.count('ready')>=2,12)
    wait(lambda:site.count('media:ratechange:1.5:')>=2)
    wait(lambda:site.count('media:volumechange:1.5:90')>=2)
    show(app,'Media')
    app.shot('media-reloaded')


def script(app,site):
    show(app,'Scripts')
    pick(app,r'Go\(Add')
    type_field(app,1,'霜雪阅读样式')
    type_field(app,3,'article{font-size:24px!important;color:#1632ac!important}')
    pick(app,r'Inline\(true\)')
    app.shot('review')
    approve(app,'Install')
    wait(lambda:policy(app))
    assert not site.count('style:24px')
    pick(app,r'Go\(Item')
    app.shot('inactive')
    approve(app,'Authorize.*script: false.*always: true')
    wait(lambda:site.count('style:24px'))
    app.shot('applied')
    app.clear_layers()
    app.key('f5')
    wait(lambda:site.count('style:24px')>=2,12)
    app.shot('persisted')


def check_empty_vault(app,*,registered=False):
    # Disk commits and the next rendered hit map are independent. Only accept
    # the expected list view, never a confirmation overlay or closed panel.
    marker=', Passwords, Go(Main)' if registered else ', Passwords, Go(Vault(None))'
    stale=('Ask(Fill(', 'Go(Vault(Some(', 'Ask(DeleteAccount(', 'Ask(ForgetAccount(')
    def ready():
        hits=panel(app)
        if any(marker in hit for hit in hits) and not any('Approve(' in hit for hit in hits):
            return hits
    hits=wait(ready,5,'password list after confirmed removal')
    assert not any(action in hit for hit in hits for action in stale),hits
    app.report('empty-vault',registered=registered,remaining_actions=0)


def vault(app,site):
    show(app,'Passwords')
    pick(app,r'Go\(Vault\(None')
    type_field(app,10,'本机夹具')
    type_field(app,11,'fixture-example')
    secret='fixture-only-482'
    type_field(app,12,secret)
    pick(app,r', Seal\)')
    app.shot('credential-confirm')
    approve(app)
    file=wait(lambda:policy(app))
    assert secret.encode() not in file.read_bytes() and b'fixture-example' not in file.read_bytes()
    assert not site.count('both-filled')
    approve(app,r'Fill\(')
    wait(lambda:site.count('both-filled'))
    assert not site.count('unexpected-submit') and not any(e['path']=='/never-submit' for e in site.events)
    previous=file.read_bytes()
    approve(app,r'DeleteAccount\(')
    wait(lambda:file.read_bytes()!=previous)
    check_empty_vault(app)
    app.shot('credential-cleared')
    show(app,'Passwords')
    check_empty_vault(app)
    assert not site.count('unexpected-submit') and not any(e['path']=='/never-submit' for e in site.events)


def accounts(app,site):
    # Deliberately use only disposable synthetic entries. The page receives
    # nothing as this flow never approves a fill.
    show(app,'Passwords')
    pick(app,r'Go\(Vault\(None')
    type_field(app,10,'本机登记甲')
    def proposal(number):
        type_field(app,11,'qa-entry-'+str(number))
        type_field(app,12,'synthetic-test-'+str(number))
        pick(app,r', Seal\)')
        assert any('Approve(' in k for k in panel(app))
    proposal(1)
    approve(app)
    file=wait(lambda:policy(app))
    start=file.read_bytes()
    pick(app,r'Go\(Vault\(Some\(1')
    proposal(2)
    pick(app,r', Reject\)')
    assert file.read_bytes()==start
    # The cancelled proposal and both native account fields must be cleared.
    pick(app,r', Seal\)')
    assert not any('Approve(' in k for k in panel(app))
    assert file.read_bytes()==start
    pick(app,r'Go\(Main\)')
    pick(app,r'Go\(Vault\(Some\(1')
    proposal(3)
    approve(app)
    wait(lambda:file.read_bytes()!=start)
    saved=file.read_bytes()
    assert all(secret not in saved for secret in (site.url.encode(),b'qa-entry-',b'synthetic-test-'))
    app.clear_layers()
    original=app.state()['active']
    with Site('BRAVO') as other:
        setup(app.folder,other,'accounts')
        open_url(app,other.url+'/first')
        wait(lambda:other.count('ready'))
        show(app,'Passwords')
        assert not any('Ask(Fill(' in k for k in panel(app))
        pick(app,r'Go\(Accounts\(0')
        app.shot('registered-sites')
        pick(app,r'Ask\(ForgetAccount\(1')
        pick(app,r', Reject\)')
        assert file.read_bytes()==saved
        approve(app,r'ForgetAccount\(1')
        wait(lambda:file.read_bytes()!=saved)
        check_empty_vault(app,registered=True)
        app.shot('registered-cleared')
        assert not other.count('both-filled') and not other.count('unexpected-submit')
        app.clear_layers()
        app.click('Close('+str(app.state()['active'])+')',0)
        app.state(lambda s:s['active']==original)
    show(app,'Passwords')
    check_empty_vault(app)
    assert not site.count('both-filled')


def package(app,site,version):
    root=app.folder/'package'
    root.mkdir(exist_ok=True)
    file=root/'manifest.json'
    if version:
        config={'manifest_version':3,'name':'阅读指示器','version':str(version)+'.0',
                'content_scripts':[{'matches':[site.url+'/*'],'js':['reader.js']}]}
        (root/'reader.js').write_text(
            "document.querySelector('article').dataset.test='version-%d';"%version,
            encoding='utf-8')
    else:
        config={'manifest_version':2,'name':'山蓝配色','version':'2.3',
                'theme':{'colors':{'frame':[17,23,32],'ntp_background':[216,236,252],
                                   'ntp_link':[39,82,125],'toolbar':[114,130,155]}}}
    file.write_text(json.dumps(config,ensure_ascii=False),encoding='utf-8')
    return file


def offer(app,site,version):
    file=package(app,site,version)
    if version==2:pick(app,r'Update\(1\)')
    else:
        pick(app,r'Go\(Add')
        type_field(app,8,str(file))
    pick(app,r', Import\)',pause=.72)
    app.shot('offer-'+str(version))
    if not version:
        pick(app,r', PreviewTheme\)',pause=.72)
        app.shot('theme-editor')
        pick(app,r'Decor\(Discard\)')
        assert not policy(app)
        return
    approve(app,'Install')
    wait(lambda:policy(app))
    pick(app,r'Go\(Item\(1')
    app.shot('installed-'+str(version))


def theme(app,site):
    show(app,'Extensions')
    offer(app,site,0)


def addon(app,site):
    show(app,'Extensions')
    first='style:16px|rgb(24, 56, 80)|version-1'
    second=first[:-1]+'2'
    grant='Authorize.*script: true.*always: true'
    offer(app,site,1)
    assert not site.count(first)
    approve(app,grant)
    wait(lambda:site.count(first))
    offer(app,site,2)
    assert not site.count(second)
    approve(app,grant)
    wait(lambda:site.count(second))
    approve(app,r'Rollback\(1')
    app.shot('rolled-back')
    app.clear_layers()
    app.key('f5')
    wait(lambda:site.count('ready')>=2,12)
    show(app,'Extensions')
    assert site.count(first)==1 and site.count(second)==1
    pick(app,r'Go\(Item\(1')
    approve(app,grant)
    wait(lambda:site.count(first)==2)
    approve(app,r'Remove\(1')
    assert not any('Go(Item(1))' in i for i in panel(app))
    assert (app.folder/'package'/'reader.js').exists()
    app.shot('extension-removed')


def run():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--flow',default='overview')
    p.add_argument('--elegant',action='store_true')
    p.add_argument('--width',type=int,default=1280)
    p.add_argument('--height',type=int,default=760)
    args=p.parse_args()
    flows={'overview':overview,'privacy':privacy,'script':script,'media':media,'vault':vault,
           'addon':addon,'theme':theme,'accounts':accounts}
    if not __debug__ or args.flow not in flows:raise RuntimeError('Unexpected flow')
    if not args.src.resolve().is_relative_to((ROOT/'tmp/v5').resolve()):raise RuntimeError('Use a QA build')
    build={f:hashlib.sha256((args.src/f).read_bytes()).hexdigest() for f in ('zhi5.exe','zhi5.dll','zhi_ui.dll')}
    folder=Path(tempfile.mkdtemp(prefix='site-'+args.flow+'-',dir=QA))
    print(folder,flush=True)
    report=dict(build=build,flow=args.flow,elegant=args.elegant,passed=False)
    try:
        with Site('ALPHA') as site:
            setup(folder,site,args.flow)
            with Session(args.src,folder,args=[site.url+'/first']) as app:
                app.resize(args.width,args.height)
                start=app.state(lambda s:s['doc']>0 and not s['loading'] and s['web'],18)
                wait(lambda:site.count('ready'))
                if args.elegant:
                    tool(app,'Style')
                    app.click('Pick(Style)')
                    app.clear_layers()
                app.shot('start')
                flows[args.flow](app,site)
                app.clear_layers()
                end=app.state()
                report.update(errors=end['error_count'],ready=site.count('ready'),
                              documents=[start['doc'],end['doc']],unexpected=site.count('unexpected-submit'))
                assert not report['unexpected']
                if args.flow=='vault':
                    # An explicitly filled, unsubmitted form must still be
                    # protected against accidental window closure.
                    app.msg(16)
                    app.hit('Accept(Exit)')
                    app.shot('unsaved-form')
                    app.click('Accept(Exit)')
                    assert app.proc.wait(20)==0
                    report['draft_guard']=True
            report['passed']=True
    finally:
        (folder/'site-report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf-8')


if __name__=='__main__':run()
