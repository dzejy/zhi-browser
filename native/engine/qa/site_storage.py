"""T19 actual site privacy UI. Two synthetic origins in one private test profile.

The fixture reports presence bits only, never cookie or stored values. The
initial seed and every later read use dedicated, fresh HTTP origins.
"""
from __future__ import annotations
import argparse,json,tempfile,time
from pathlib import Path
from sites import Site,Session,QA,wait,pick,approve,show,tool,open_url,panel
from site_restart import digest
from flows import Handler

PAGE=r"""<!doctype html><meta charset=utf-8><link rel=icon href="data:,"><title>本机测试记录</title>
<style>
body{font:16px/1.6 'Microsoft YaHei UI';background:#e1eff9;color:#144267;padding:40px}
article{border-radius:16px;padding:24px;background:white;max-width:390px}
</style>
<article><h2>资料留存检查 · %LABEL%</h2><p id=status>载入中</p><p>仅报告有无，没有真实账号。</p></article>
<script>
(async()=>{
 const send=m=>fetch('/event?q='+encodeURIComponent(m),{cache:'no-store'});
 const key='own-fixture';
 try{
  if(location.pathname==='/seed'){
    document.cookie=key+'=test; SameSite=Strict; Path=/';
    localStorage.setItem(key,'1');
    await new Promise((resolve,reject)=>{
      const r=indexedDB.open(key,1);
      r.onupgradeneeded=()=>r.result.createObjectStore('ok');
      r.onsuccess=()=>{r.result.close();resolve()};
      r.onerror=reject;
    });
    await caches.open(key);
    await navigator.serviceWorker.register('/test.js',{scope:'/empty/'});
  }
  function bit(v){return v?'1':'0'}
  async function snapshot(){
    const cookie=document.cookie.split(/;\s*/).some(c=>c.startsWith(key+'='));
    const db=(await indexedDB.databases()).some(v=>v.name===key);
    const reg=(await navigator.serviceWorker.getRegistrations()).some(r=>r.scope===location.origin+'/empty/');
    const bits=[cookie,localStorage.getItem(key),db,await caches.has(key),reg].map(bit).join('');
    document.getElementById('status').textContent=['Cookie','本地存储','数据库','离线缓存','后台服务'].map(
        (t,i)=>t+' '+(bits[i]==='1'?'有':'无')).join('　');
    await send('state:'+bits)
  }
  await snapshot();
  await send('ready');
  setInterval(snapshot,680);
 }catch(e){send('failure:'+e.name)}
})();
</script>"""


class Presence(Handler):
    def send_header(self,key,value):
        if key.lower()!='set-cookie':super().send_header(key,value)

    def do_GET(self):
        if self.headers.get('Host')!=self.server.authority:return self.send_error(403)
        # Cookie values must never enter the fixture log.
        del self.headers['Cookie']
        super().do_GET()


def prepare(site,label):
    body=PAGE.replace('%LABEL%',label).encode()
    site.RequestHandlerClass=Presence
    site.files={'/seed':(body,'text/html; charset=utf-8'),'/verify':(body,'text/html; charset=utf-8'),
                '/test.js':(b'self.addEventListener("install",()=>self.skipWaiting())','text/javascript')}


def sample(site,expected,steps,label,timeout=12):
    serial=len(site.events)
    try:
        wait(lambda:sum(e['q']=='state:'+expected for e in site.events[serial:])>=2,timeout)
    finally:
        states=[r['q'][6:] for r in site.events[serial:] if r['q'].startswith('state:')]
        steps.append(dict(stage=label,expected=expected,observed=states[-6:]))
    assert len(states)>=2 and states[-2:]==[expected,expected],(label,states)


def test(src,folder,alpha,bravo,report):
    steps=report['observations']=[]
    normal='11111'
    with Session(src,folder,args=[bravo.url+'/seed']) as app:
        app.resize(1260,826)
        app.state(lambda s:s['web'] and s['doc'] and not s['loading'],20)
        wait(lambda:bravo.count('ready') or bravo.count('failure:'))
        assert bravo.count('state:'+normal),[r['q'] for r in bravo.events]
        if report['elegant']:
            tool(app,'Style')
            app.click('Pick(Style)')
            app.clear_layers()
        start=open_url(app,alpha.url+'/seed')
        wait(lambda:alpha.count('ready') or alpha.count('failure:'))
        sample(alpha,normal,steps,'before')
        show(app,'Privacy')
        pick(app,r', Measure\)',pause=1.3)
        app.shot('01-local-summary')
        pick(app,r'Go\(Manage\)')
        pick(app,r'Ask\(ClearCurrent.*false')
        app.shot('02-review')
        pick(app,r', Reject\)')
        sample(alpha,normal,steps,'cancelled')
        approve(app,r'ClearCurrent.*false')
        sample(alpha,'10000',steps,'local data cleared')
        assert start['doc']==app.state()['doc']
        app.shot('03-data-cleared')
        approve(app,r'ClearCurrent.*true')
        sample(alpha,'00000',steps,'cookie cleared')
        app.shot('04-cookie-cleared')
        app.clear_layers()
        open_url(app,alpha.url+'/verify')
        wait(lambda:alpha.count('ready')>=2)
        assert not alpha.count('failure:')
        sample(alpha,'00000',steps,'same origin reopened')
        app.shot('05-reopen')
        # Use a new document in the same context to confirm the neighboring
        # origin is untouched, independent of background-tab timer throttling.
        first=len(bravo.events)
        final=open_url(app,bravo.url+'/verify')
        wait(lambda:bravo.count('ready')>=2)
        assert final['env']==start['env']
        assert bravo.events[first:] and all(e['q'] in ('','ready','state:'+normal) for e in bravo.events[first:])
        sample(bravo,normal,steps,'other origin unchanged')
        app.shot('06-neighbor')
        assert not alpha.count('failure:') and not bravo.count('failure:')
        assert not app.state()['error']
        report['same_environment']=True


def run():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--src',required=True,type=Path)
    p.add_argument('--elegant',action='store_true')
    args=p.parse_args()
    src=args.src.resolve()
    if not __debug__ or src.parent!=QA.resolve() or not src.name.startswith('site'):
        raise RuntimeError('Dedicated QA runtime required')
    folder=Path(tempfile.mkdtemp(prefix='site-state-',dir=QA)).resolve()
    print(folder,flush=True)
    report=dict(build={key:digest(src/key) for key in ('zhi5.exe','zhi5.dll','zhi_ui.dll')},
                elegant=args.elegant,passed=False,
                columns=['cookie','local_storage','indexeddb','cache_storage','service_worker'])
    try:
        with Site('ALPHA') as a,Site('BRAVO') as b:
            b.authority='localhost:'+str(b.server_port)
            prepare(a,'甲')
            prepare(b,'乙')
            test(src,folder,a,b,report)
        report['passed']=True
    finally:
        (folder/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf8')


if __name__=='__main__':run()
