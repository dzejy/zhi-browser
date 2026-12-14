"""Exercise native client approvals against the actual packaged message bridge.
Only loopback fixture data, with the client homes created by the isolated probes.
"""
from flows import *
import queue

class Probe:
    def __init__(self, app, client, instance, write=False):
        self.app=app
        self.client=client
        path=ROOT/f'native/intelligence/qa/{client}_probe.py'
        cmd=[sys.executable,'-X','utf8',path,'--instance',instance,
            '--bridge',app.src/'zhi-bridge.exe','--expect','ZHIDOC','--await-revoke']
        if write:cmd.append('--write')
        self.incoming=queue.Queue()
        self.log=(app.folder/f'{client}-stderr.txt').open('ab')
        self.proc=subprocess.Popen(cmd,stdout=subprocess.PIPE,stderr=self.log,stdin=subprocess.DEVNULL,cwd=ROOT)
        def read():
            try:
                for line in self.proc.stdout:
                    self.incoming.put(json.loads(line))
            finally:self.incoming.put(None)
        self.watcher=threading.Thread(target=read,daemon=True);self.watcher.start()
    def until(self,phase):
        until=time.monotonic()+54
        while True:
            obj=self.incoming.get(timeout=max(.1,until-time.monotonic()))
            if obj is None:raise RuntimeError(f'{self.client} exited before {phase}')
            self.app.report(self.client,**obj)
            if obj.get('phase')==phase:return obj
            if obj.get('phase')=='failed':raise RuntimeError(obj)
    def __enter__(self):return self
    def __exit__(self,err,*args):
        if err and self.proc.poll() is None:
            if visible(self.app,'Takeover(',0):
                self.app.click(visible(self.app,'Takeover(',0),0)
            elif visible(self.app,'Reject(',2):
                self.app.click(visible(self.app,'Reject(',2),2)
        try:self.proc.wait(55 if err else 15)
        except subprocess.TimeoutExpired:
            self.proc.kill();self.proc.wait(8)
            raise
        finally:self.log.close();self.watcher.join(2)
        if err is None:assert self.proc.returncode==0

def run_one(app,site,name,write,via,slim):
    current=app.state(lambda s:s['doc']>0 and not s['loading'] and s['web'] and not s['grants'],15)
    assert wait(lambda:site.count('owner:'),6)
    marker='value:ZHITEST-首个输入'
    prior=site.count(marker)
    tool(app,'Agent')
    if visible(app,'Bridge(true)',2):app.click('Bridge(true)',2)
    live=app.state(lambda s:s['hub'])
    instance=live['hub']
    with Probe(app,name,instance,write) as probe:
        probe.until('awaiting-grant')
        def grant():
            return next((a for _,a,r,d in app.state()['hits'] if d==2 and a.startswith('Grant(') and
                    a.endswith(', '+str(write).lower()+')')),None)
        approve=wait(grant,8,'authorization option missing')
        assert app.state()['grants']==0
        app.shot(name+'-01-approve')
        app.click(approve,2)
        active=app.state(lambda s:s['grants']==1 and not s['popup'])
        assert active['env']==current['env']
        status=probe.until('granted')
        assert status['write']==write and int(status['tab'])==current['active'] and int(status['document'])==current['doc']
        probe.until('wrong-target-denied')
        assert probe.until('read')['synthetic_marker']
        if write:
            assert probe.until('write-receipt')['duplicate_suppressed']
            wait(lambda:site.count(marker)>prior,4,'no field mutation')
            assert site.count(marker)-prior==1
        probe.until('awaiting-revoke')
        app.shot(name+'-02-assisting')
        if slim:
            app.resize(600,730)
            assert app.state()['grants']==1
            app.shot(name+'-03-narrow')
        if via=='navigate':
            app.click('Tool(Reload)',0)
            app.state(lambda s:s['doc'] and s['doc']!=current['doc'],8)
        else:
            app.click('Takeover('+str(current['active'])+')',0)
        assert probe.until('revoked')['old_lease_denied']
        probe.until('complete')
        app.state(lambda s:s['grants']==0)
        app.shot(name+'-04-resumed')
        if slim:app.resize(1280,806)
        assert site.count(marker)-prior==int(write)
    app.report('client-pass',client=name,write=write,mutations=site.count(marker)-prior,revoke=via)

def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,default=TMP/'dev')
    p.add_argument('--run',type=Path)
    p.add_argument('--flow',choices=['codex','hermes','claude','all'],default='all')
    p.add_argument('--via',choices=['press','navigate'],default='press')
    p.add_argument('--osr',action='store_true')
    p.add_argument('--read',action='store_true')
    p.add_argument('--slim',action='store_true')
    a=p.parse_args()
    clients=['claude','hermes','codex'] if a.flow=='all' else [a.flow]
    with Site('ALPHA') as site,Session(a.src,a.run,a.osr,args=[site.url+'/first']) as app:
        try:
            app.resize(1440,806)
            for i,name in enumerate(clients):
                if i:open_url(app,site.url+'/first')
                run_one(app,site,name,not a.read,a.via,a.slim)
            tool(app,'Agent')
            app.click('Bridge(false)',2)
            app.state(lambda s:not s['grants'] and s['hub'] is None)
            app.key('escape')
            if not a.read and a.via=='press':
                app.click('Exit',0)
                if app.proc.poll() is None and visible(app,'Accept(Exit)',2):app.click('Accept(Exit)',2)
                assert app.proc.wait(10)==0
        finally:record_site(app,[site])
if __name__=='__main__':main()
