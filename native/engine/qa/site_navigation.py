"""GPUI website grants and signed MV3 or userscript navigation behavior.

Only isolated local origins are used. The optional disposable CRX signing key
is generated in memory. There is no store, external extension or user profile.
"""
from __future__ import annotations
import argparse,hashlib,io,json,struct,tempfile,time,zipfile
from pathlib import Path
from urllib.parse import urlsplit
from sites import Site,Session,QA,show,tool,pick,type_field,approve,wait,policy,panel
from flows import Handler,open_url
from site_restart import digest,PERMISSION

HTML="""<!doctype html><meta charset=utf-8><title>雪线观察 · %NAME%</title>
<style>body{background:#e4f0fa;padding:42px;color:#12385c;font:18px/1.7 "Microsoft YaHei UI"}
article{max-width:620px;background:white;border-radius:14px;padding:18px}iframe{width:230px;height:92px;border:0}</style>
<article><h2>第 %NAME% 站</h2><p id=tag>尚未启用</p></article>
%FRAMES%
<script>
const tag=document.querySelector('#tag');
const ping=q=>fetch('/event?q='+encodeURIComponent(q),{cache:'no-store'}).catch(()=>{});
const isolated=()=>typeof window.__zhiActivity==='undefined'&&typeof window.GM_getValue==='undefined'&&
                   typeof window.__fixtureExecution==='undefined';
const log=type=>ping([type,location.pathname,tag.dataset.runs||0,tag.dataset.kind||'-',isolated()].join('|'));
new MutationObserver(()=>log('script')).observe(tag,{attributes:true,attributeFilter:['data-runs']});
log('ready');
let last=0;
if(top===self)setInterval(async()=>{
  const {serial,next}=await (await fetch('/control',{cache:'no-store'})).json();
  if(!serial||serial<=last||!['/second','/skip-later','/third','/fourth','/fifth'].includes(next))return;
  last=serial;
  history.pushState(null,'',next);
  log('history');
},140);
</script>"""

SCRIPT="""globalThis.__fixtureExecution=true;
const tag=document.querySelector('#tag');
tag.dataset.kind=LABEL;
tag.textContent=tag.dataset.kind;
tag.dataset.runs=String(Number(tag.dataset.runs||0)+1);"""

class Navigation(Handler):
    def do_GET(self):
        site=self.server
        if self.headers.get('Host')!=site.authority:return self.send_error(403)
        path=urlsplit(self.path).path
        if path=='/control':
            body=json.dumps(site.control).encode()
            self.send_response(200)
            self.send_header('Content-Type','application/json')
            self.send_header('Cache-Control','no-store')
            self.send_header('Content-Length',str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path in site.redirects:
            self.send_response(307)
            self.send_header('Location',site.redirects[path])
            self.send_header('Cache-Control','no-store')
            self.send_header('Content-Length','0')
            self.end_headers()
            return
        super().do_GET()


def setup(a,b):
    for site in (a,b):
        site.control=dict(serial=0,next='')
        site.RequestHandlerClass=Navigation
        site.redirects={}
        site.files={}
        for name in ('first','inside','foreign','skip-entry','again'):
            frames='' if name=='inside' else '<iframe src="/inside"></iframe><iframe src="'+b.url+'/inside"></iframe>'
            page=HTML.replace('%NAME%',name).replace('%FRAMES%',frames)
            site.files['/'+name]=(page.encode(),'text/html; charset=utf-8')
    a.redirects={'/to-skip':'/skip-entry','/to-b':b.url+'/foreign','/to-first':'/again'}


def user_script(a):
    return ("""// ==UserScript==
// @name 雪线观察
// @namespace local.test
// @version 1.0
// @match *://*/*
// @exclude %s/skip*
// @run-at document-end
// @grant GM_getResourceText
// @resource title data:text/plain,local-GM
// ==/UserScript==
"""%a.url+SCRIPT.replace('LABEL',"GM_getResourceText('title')")).encode()


def crx(a,rsa_mode):
    from cryptography.hazmat.primitives import hashes,serialization
    from cryptography.hazmat.primitives.asymmetric import ec,padding,rsa
    def varint(n):
        data=b''
        while n>=128:
            data+=bytes([(n&127)+128])
            n>>=7
        return data+bytes([n])
    def field(num,data):
        return varint((num<<3)|2)+varint(len(data))+data
    le=lambda n:struct.pack('<I',n)
    key=rsa.generate_private_key(65537,2048) if rsa_mode else ec.generate_private_key(ec.SECP256R1())
    spki=key.public_key().public_bytes(serialization.Encoding.DER,serialization.PublicFormat.SubjectPublicKeyInfo)
    signed=field(1,hashlib.sha256(spki).digest()[:16])
    manifest={'manifest_version':3,'name':'__MSG_title__','version':'1.0','default_locale':'en',
              'content_scripts':[{'matches':['*://*/*'],'exclude_matches':[a.url+'/skip*'],
                         'run_at':'document_idle','js':['snow.js']}]}
    buf=io.BytesIO()
    with zipfile.ZipFile(buf,'w',compression=zipfile.ZIP_DEFLATED) as z:
        z.writestr('manifest.json',json.dumps(manifest))
        z.writestr('snow.js',SCRIPT.replace('LABEL',"chrome.i18n.getMessage('tag')"))
        for locale,name,mark in (('en','Snow','english'),('zh_CN','雪线观察','local-MV3')):
            z.writestr('_locales/'+locale+'/messages.json',json.dumps({'title':{'message':name},'tag':{'message':mark}}))
    archive=buf.getvalue()
    blob=b'CRX3 SignedData\0'+le(len(signed))+signed+archive
    sig=key.sign(blob,padding.PKCS1v15(),hashes.SHA256()) if rsa_mode else key.sign(blob,ec.ECDSA(hashes.SHA256()))
    header=field(2 if rsa_mode else 3,field(1,spki)+field(2,sig))+field(10000,signed)
    return b'Cr24'+le(3)+le(len(header))+header+archive


def run_checks(args,folder,a,b,report):
    setup(a,b)
    ext=args.extension or args.rsa
    source=folder/('snow.crx' if ext else 'snow.user.js')
    package=crx(a,args.rsa) if ext else user_script(a)
    if ext:
        corrupt=bytearray(package)
        corrupt[-1]^=1
        source.write_bytes(corrupt)
    else:source.write_bytes(package)
    name='Extensions' if ext else 'Scripts'
    label='local-MV3' if ext else 'local-GM'
    def injected(path):
        return a.count('script|/'+path+'|1|'+label+'|true')
    def phase(path):
        a.control={'serial':a.control['serial']+1,'next':'/'+path}
        wait(lambda:a.count('history|/'+path+'|'))
        time.sleep(.72)
    def total():
        return a.count('script|')+b.count('script|')
    with Session(args.src,folder,args=[a.url+'/first']) as app:
        app.resize(1280,760)
        row=app.state(lambda s:s['doc']>0 and not s['loading'] and s['web'],25)
        wait(lambda:a.count('ready|/first') and b.count('ready|/inside'))
        if args.elegant:
            tool(app,'Style')
            app.click('Pick(Style)')
            app.clear_layers()
        show(app,name)
        pick(app,r'Go\(Add')
        type_field(app,8 if ext else 4,str(source))
        if ext:
            pick(app,r', Import\)',pause=.75)
            app.shot('00-corrupt-package')
            assert not policy(app) and not any('Ask(Install' in key for key in panel(app))
            assert source.read_bytes()==corrupt
            report['invalid_signature_unchanged']=True
            source.write_bytes(package)
        pick(app,r', Import\)',pause=.75)
        app.shot('01-verified')
        approve(app,'Install')
        wait(lambda:policy(app))
        assert not total()
        pick(app,r'Go\(Item\(1')
        approve(app,PERMISSION)
        wait(lambda:injected('first'))
        app.shot('02-authorized')
        app.clear_layers()
        for path in ('second','skip-later','third'):
            phase(path)
        assert total()==1 and app.state()['doc']==row['doc']
        report['once_per_document']=True
        before=row['active']
        a.control={'serial':0,'next':''}
        skipped=open_url(app,a.url+'/to-skip')
        wait(lambda:a.count('ready|/skip-entry'))
        time.sleep(.8)
        assert total()==1
        app.shot('03-skipped')
        phase('fourth')
        wait(lambda:injected('fourth'))
        phase('fifth')
        assert total()==2 and app.state()['doc']==skipped['doc']
        report['excluded_redirect_then_spa']=True
        a.control={'serial':0,'next':''}
        foreign=open_url(app,a.url+'/to-b')
        wait(lambda:b.count('ready|/foreign'))
        time.sleep(.8)
        assert total()==2
        app.shot('04-cross-site')
        report['cross_origin_uses']=0
        final=open_url(app,a.url+'/to-first')
        wait(lambda:injected('again'))
        time.sleep(.65)
        assert total()==3 and a.count('ready|/inside')>=3 and b.count('ready|/inside')>=3
        assert len({before,skipped['active'],foreign['active'],final['active']})==4
        show(app,name)
        pick(app,r'Go\(Item\(1')
        approve(app,r'Remove\(1')
        app.clear_layers()
        app.key('f5')
        wait(lambda:a.count('ready|/again')>=2,18)
        time.sleep(.75)
        assert total()==3 and source.read_bytes()==package
        app.shot('05-uninstalled')
        report.update(total_injections=total(),same_origin_subframes=a.count('ready|/inside'),
                      cross_origin_subframes=b.count('ready|/inside'),uninstalled=True)
        for site in (a,b):
            assert all(e['q'].endswith('|true') for e in site.events if e['path']=='/event')


def run():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--extension',action='store_true')
    p.add_argument('--rsa',action='store_true')
    p.add_argument('--elegant',action='store_true')
    args=p.parse_args()
    args.src=args.src.resolve()
    if not __debug__ or args.src.parent!=QA.resolve() or not args.src.name.startswith('site'):
        raise RuntimeError('Requires dedicated QA build and active assertions')
    folder=Path(tempfile.mkdtemp(prefix='site-nav-',dir=QA)).resolve()
    print(folder,flush=True)
    report=dict(build={key:digest(args.src/key) for key in ('zhi5.exe','zhi5.dll','zhi_ui.dll')},
                package='CRX3-RSA' if args.rsa else ('CRX3-P256' if args.extension else 'GM'),
                elegant=args.elegant,passed=False)
    try:
        with Site('ALPHA') as a, Site('BRAVO') as b:
            try:
                run_checks(args,folder,a,b,report)
                report['passed']=True
            finally:
                report['markers']={site.zone:[e['q'] for e in site.events if e['path']=='/event'] for site in (a,b)}
    finally:
        (folder/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf-8')


if __name__=='__main__':run()
