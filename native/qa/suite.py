"""Isolated Windows QA runner. Bounded, independently disposable Windows jobs.
Only local build artifacts + method-specific loopback fixtures are used.
Reports remain in tmp/v5 and can be reviewed even after a later case fails.
"""
from __future__ import annotations
import datetime as dt
from pathlib import Path
import argparse, os, sys, platform, json, hashlib, time, traceback, re
from desktop_guard import run_isolated
import qa_cleanup
ROOT=Path(__file__).resolve().parents[2]
QA=ROOT/'native/qa'
TMP=ROOT/'tmp/v5'
sys.path.insert(0,str(ROOT/'native/data/qa'))
import owned

def digest(file):
    with file.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def at():
    return dt.datetime.now(dt.timezone.utc).isoformat(timespec='milliseconds')
def write(path,obj):
    pending=path.with_suffix('.tmp')
    pending.write_text(json.dumps(obj,ensure_ascii=False,indent=2),encoding='utf-8')
    pending.replace(path)
def inventory(src):
    return {name:digest(src/name) for name in ('zhi5.exe','zhi5.dll','zhi_ui.dll','zhi-bridge.exe','libcef.dll','mihomo.exe')}
def listed():
    specs={
        'home':('window',80,'T08 T41 T42',''),
        'page':('flows',90,'T10 T46','--flow local'),
        'identities':('flows',120,'T01 T26','--flow identities'),
        'split':('split',180,'T28 T29','--flow full'),
        'network':('network',180,'T02 T30',''),
        'subscription':('subscription',110,'T02 T30',''),
        'tab-mute':('tab_mute',105,'T45',''),
        'restore-window':('restore_window',110,'T08',''),
        'address-focus':('address_focus',150,'T10 T25',''),
        'clauses':('clauses',210,'T10 T25',''),
        'network-elegant':('network',180,'T02 T30','--elegant'),
        'agents':('agents',360,'T14 T32','--flow all --slim'),
        'movie':('movie',150,'T41 T42 T45','--width 1440 --height 780'),
        'accessible':('accessible',100,'T25 T44',''),
        'osr':('flows',90,'R1 T46','--flow local --osr'),
    }
    for key,module,seconds,story,extra in [
        ('research','research',180,'T10 T11 T13 T21 T34','--flow research --crash'),
        ('parking','research',135,'T27','--flow parking'),
        ('notes','notes',180,'T18 T26',''),
        ('portals','portals',180,'T47',''),
        ('screen','screen',240,'T10 T18 T26',''),
        ('layouts','layouts',300,'T06 T08 T38 T40 T43',''),
        ('search','search',180,'T04 T07 T29',''),
        ('lifetime','lifetime',180,'T33','')]:
        for style in ('Lumen','Elegant'):
            label=key if style=='Lumen' else key+'-elegant'
            specs[label]=(module,seconds,story,(extra+' --style '+style).strip())
    return specs

def run_case(key,spec,src,batch,env):
    module,timeout,story,options=spec
    dest=batch/key
    dest.mkdir()
    cmd=[sys.executable,'-X','utf8','-B',str(QA/(module+'.py')),'--run',str(dest),'--src',str(src),*options.split()]
    log=batch/(key+'.log')
    info={'id':key,'requirements':story.split(),'start':at(),'timeout_seconds':timeout,
          'entry':module+'.py','options':options,'expected':'All named scenario assertions, application exit checks, and owned process cleanup',
          'log':log.name,'fixture':digest(QA/(module+'.py')),'evidence':dest.name}
    t=time.monotonic()
    env=qa_cleanup.worker_env(env,nested=True)
    result=None
    try:
        result=owned.run(cmd,env=env,cwd=ROOT,log=log,seconds=timeout)
        info.update(result)
        lines=log.read_text(encoding='utf8',errors='replace').splitlines()
        entries=[]
        for line in lines:
            try:item=json.loads(line)
            except ValueError:continue
            if isinstance(item,dict) and 'name' in item:entries.append(item['name'])
        info.update(steps=len(entries),starts=entries.count('start'),exits=entries.count('exit'),
            screenshots=[x.relative_to(dest).as_posix() for x in dest.rglob('*.png') if 'profile' not in x.relative_to(dest).parts])
        failures=[f.name for f in dest.rglob('*') if f.name in ('native-errors.log','startup-error.txt') and f.stat().st_size]
        info.update(panics=failures)
        info['passed']=result['exit_code']==0 and not result['timeout'] and not failures and not result['descendants_after_exit'] and len(entries)>2 and info['starts']>0 and info['exits']>0
        if not info['passed']:
            info['actual']='\n'.join(lines[-7:])[-1500:]
        else:
            info['actual']='All assertions reached the final block. Clean job exit.'
    except Exception:
        info.update(passed=False,actual=traceback.format_exc(limit=3))
    finally:
        # Read panic logs and collect screenshots first. Never guess that
        # an interrupted or failed invocation of owned.run drained its job.
        if result is not None:
            try:
                info['scratch_removed']=qa_cleanup.finish_job(dest,env,result)
            except (OSError,ValueError,RuntimeError) as error:
                info.update(passed=False,cleanup_error=str(error))
    info.update(end=at(),seconds=round(time.monotonic()-t,3))
    return info
def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--id',required=True)
    p.add_argument('--cases',default='home,page,identities')
    args=p.parse_args()
    src=args.src.resolve(strict=True)
    if not src.is_relative_to(TMP.resolve()) or not re.fullmatch(r'[a-zA-Z0-9-]{3,72}',args.id):p.error('expected staged QA under tmp/v5 with a new identifier')
    specs=listed()
    keys=list(specs) if args.cases=='all' else args.cases.split(',')
    if not keys or len(keys)!=len(set(keys)) or not set(keys)<=set(specs):p.error('case names must be unique and known')
    run_isolated()
    batch=TMP/args.id
    batch.mkdir()
    manifest=inventory(src)
    output={'id':args.id,'start':at(),'requested':keys,'status':'running','runtime':src.relative_to(ROOT).as_posix(),
        'files':manifest,'platform':platform.platform(),'architecture':platform.machine(),
        'driver':{path.name:digest(path) for path in QA.glob('*.py')},'items':[]}
    file=batch/'report.json'
    write(file,output)
    env={**os.environ,'PYTHONIOENCODING':'utf-8','PYTHONUTF8':'1','PYTHONDONTWRITEBYTECODE':'1'}
    for name in keys:
        print(name,'starting',flush=True)
        item=run_case(name,specs[name],src,batch,env)
        output['items'].append(item)
        write(file,output)
        print(name,'PASS' if item['passed'] else 'FAIL',item['seconds'],item.get('actual','')[-280:],flush=True)
    output['complete']=len(output['items'])==len(keys)
    output['passed']=sum(bool(item['passed']) for item in output['items'])
    output['failed']=len(keys)-output['passed']
    output['unchanged']=inventory(src)==manifest
    ok=output['complete'] and output['unchanged'] and output['passed']==len(keys)
    output.update(end=at(),status='passed' if ok else 'failed')
    write(file,output)
    return 0 if ok else 1
if __name__=='__main__':raise SystemExit(main())
