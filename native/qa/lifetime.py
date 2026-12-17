"""T33. The four session changes are synthetic PostMessage calls to our
private ZhiBrowser5.Session on our own isolated process. Windows, user locks,
desktop state, global keys and power settings are never modified."""
from research import *
import hashlib
from qa_cleanup import make_scratch
sys.path.insert(0,str(ROOT/'native/data/qa'))
from transfer import UI, Origin, SHA

class Check(Session):
    has=UI.has
    nav=UI.nav
    enter=UI.enter
    job=UI.job
    db=UI.db
    jobs=UI.jobs
    style=UI.style
    # These profiles are deliberately reopened between simulated sleep and
    # real transfer phases. The outer test controls the style on each start.
    fresh=False
    ready=UI.ready
    def signal(self,msg,wp,lp=0):
        assert self.owns(self.watch)
        text=C.create_unicode_buffer(80)
        assert u.GetClassNameW(self.watch,text,80) and text.value=='ZhiBrowser5.Session'
        self.msg(msg,wp,lp,h=self.watch)
        self.report('targeted-session-simulation',message=msg,wp=wp,lp=lp)
    def settings(self):
        self.clear_layers()
        tool(self,'Settings')
        self.nav('Show(Center(Files))')
        self.state(lambda s:s['top']=='主页与打开方式')

def lock_and_power(app):
    initial=tab_ready(app)
    session=initial['session']
    app.watch=session['watch']
    assert session['registered'] and session['interactive']
    app.signal(0x2b1,7)
    locked=app.state(lambda s:s['session']['locked'] and s['session']['offline'])
    assert not locked['route'] and not locked['session']['interactive'] and not locked['grants']
    app.signal(0x218,4)
    app.state(lambda s:s['session']['sleep'])
    app.signal(0x2b1,8)
    app.state(lambda s:not s['session']['locked'] and s['session']['sleep'] and s['session']['offline'])
    app.signal(0x218,18)
    row=app.state(lambda s:s['session']['interactive'] and s['route'],12)
    assert not row['grants'] and row['active']==initial['active'] and row['env']==initial['env']
    app.report('resumed',target=[row[k] for k in ('ws','env','active')],grants=row['grants'])
    app.shot('01-return')

def tray(app,site):
    app.settings()
    assert not state_json(app)['prefs']['tray']
    app.nav('Life(Tray(true))')
    wait(lambda:state_json(app)['prefs']['tray'])
    app.nav('Life(Delay(15))')
    wait(lambda:state_json(app)['prefs']['idle_exit_secs']==15)
    app.shot('02-tray-policy')
    app.nav('Life(Pause)')
    app.state(lambda s:s['session']['paused'])
    app.nav('Life(Pause)')
    app.state(lambda s:not s['session']['paused'])
    app.clear_layers()
    files=make_scratch(app.folder/'files')
    tool(app,'Downloads')
    app.nav('Transfer(Page(Downloads(New)))')
    app.enter(1,site.url+'/sample.bin')
    app.enter(2,'等候下载.bin')
    app.enter(3,str(files))
    app.nav('Transfer(Download(Preview))')
    site.resume.clear()
    try:
        app.nav('Transfer(Download(Start))')
        app.job('Running')
        wait(lambda:app.jobs()[1]['received']>0)
        app.clear_layers()
        app.state(lambda s:s['busy_tasks']>0)
        app.msg(16)
        wait(lambda:not u.IsWindowVisible(app.hwnd),5,'close to tray')
        assert app.proc.poll() is None
        app.report('hidden',pid=app.proc.pid,phase=app.jobs()[1]['phase'])
        app.signal(0x8000+122,0,4813<<16|1024)
        wait(lambda:u.IsWindowVisible(app.hwnd),5,'show from tray')
        app.state(lambda s:s['session']['interactive'] and s['route'])
        app.shot('03-restored')
        app.click('Exit')
        wait(lambda:not u.IsWindowVisible(app.hwnd),5,'second close to tray')
        assert app.proc.poll() is None
    finally:site.resume.set()
    assert not site.gate_failed.is_set()
    app.job('Completed')
    dest=files/'等候下载.bin'
    assert hashlib.sha256(dest.read_bytes()).hexdigest()==SHA
    begin=time.monotonic()
    assert app.proc.poll() is None
    code=app.proc.wait(timeout=27)
    elapsed=time.monotonic()-begin
    app.report('automatic-exit',exit=code,after_completion=elapsed,sha256=SHA)
    assert elapsed>=13 and code==0

def main():
    cli=argparse.ArgumentParser()
    cli.add_argument('--src',type=Path,required=True)
    cli.add_argument('--run',type=Path,required=True)
    cli.add_argument('--style',default='Lumen')
    a=cli.parse_args()
    with Origin() as site:
        with Check(a.src,a.run,args=[site.url+'/page']) as app:
            app.resize(1400,850)
            app.ready(True)
            app.style(a.style)
            lock_and_power(app)
            tray(app,site)
        with Check(a.src,a.run) as app:
            app.ready(True)
            session=app.state()['session']
            assert session['interactive'] and session['hidden'] is None
            assert not app.state()['grants'] and app.state()['busy_tasks']==0
            assert state_json(app)['prefs']['tray']
            app.report('restart-no-jobs-no-grants')
        assert not any(r['login'] for r in site.events if r['path']=='/sample.bin')
        app.report('requests',count=len(site.events))
if __name__=='__main__':main()
