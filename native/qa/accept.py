"""Serial, local verification. No soak, global input or external services.
Keep cases, independent logs and the result of every failed attempt."""
from pathlib import Path
import sys, os, datetime, json, argparse, subprocess, hashlib, time
ROOT=Path(__file__).resolve().parents[2]
TMP=ROOT/'tmp/v5'

def stamp():
    return datetime.datetime.now().astimezone().isoformat(timespec='seconds')

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--src',required=True,type=Path)
    ap.add_argument('--batch',required=True)
    ap.add_argument('--mode',choices=('qa','installed','performance','visual'),required=True)
    ap.add_argument('--cases',nargs='+')
    args=ap.parse_args()
    src=args.src.resolve(strict=True)
    assert __debug__ and src.is_relative_to(TMP.resolve()) and src!=TMP
    assert args.batch.isascii() and args.batch.replace('-','').isalnum()
    run=TMP/args.batch
    run.mkdir()
    result=dict(start=stamp(),runtime=str(src),mode=args.mode,items=[])
    def files():
        out={}
        for file in ['zhi5.exe','zhi5.dll','zhi_ui.dll','zhi-bridge.exe','libcef.dll','mihomo.exe']:
            with (src/file).open('rb') as f:out[file]=hashlib.file_digest(f,'sha256').hexdigest()
        return out
    result['sha256']=files()
    cases={}
    def add(name,module,timeout,*opts):
        cases[name]=[module,timeout,*opts]
    if args.mode=='qa':
        add('journeys','journeys',550)
        add('suite','suite',3600,'--cases','all')
        add('spatial','spatial',800,'--movies','--photos')
        add('clauses','clauses',280)
        add('quality','quality',300,'--n','32')
    elif args.mode=='installed':
        extra=['--production']
        for name in ('home','panel','identity','status','tabs'):
            add(name,'installed',550,'--cases',name,*extra,*(['--movie'] if name in ('home','panel','identity','status') else []))
        for name in ('library','parking'):
            add(name,'journeys',520,'--cases',name,*extra)
    elif args.mode=='visual':
        add('gallery','gallery',9000,'--all')
        add('glass','colorimeter',1800,'--all')
    elif args.mode=='performance':
        add('wake','wake',1800,'--n','100')
        add('lumen','switch',480,'--n','100','--style','Lumen')
        add('elegant','switch',480,'--n','100','--style','Elegant','--delay','125')
        add('resources','resources',2400,'--cases','blank,lumen,elegant,empty,1,10,20,30,50,100','--keep-going')
        add('compare','compare',3000,'--cases','blank,home,empty,1,10,20,30,50,100')
    names=args.cases or list(cases)
    assert names and len(set(names))==len(names) and set(names)<=cases.keys()
    result.update(planned=names,complete=False)
    def sync():
        tmp=run/'progress.tmp'
        tmp.write_text(json.dumps(result,ensure_ascii=False,indent=1),encoding='utf8')
        tmp.replace(run/'report.json')
    for name in names:
        mod,timeout,*opts=cases[name]
        command=[sys.executable,'-B','-X','utf8',str(ROOT/f'native/qa/{mod}.py'),'--src',str(src)]
        command+=['--id',args.batch+'-suite'] if mod=='suite' else ['--run',str(run/name)]
        command+=opts
        item=dict(name=name,start=stamp(),command=command[4:],timeout=timeout,passed=False)
        result['items'].append(item)
        sync()
        t=time.monotonic()
        print(stamp(),name,flush=True)
        with (run/(name+'.log')).open('xb') as log:
            try:
                proc=subprocess.run(command,stdout=log,stderr=subprocess.STDOUT,timeout=timeout,cwd=ROOT,
                    env={**os.environ,'PYTHONUTF8':'1','PYTHONDONTWRITEBYTECODE':'1'},creationflags=subprocess.CREATE_NO_WINDOW)
                item.update(code=proc.returncode,passed=proc.returncode==0)
            except (subprocess.TimeoutExpired,OSError) as err:item.update(error=str(err))
        item.update(end=stamp(),seconds=round(time.monotonic()-t,2))
        print(name,'PASS' if item['passed'] else 'FAIL',item['seconds'],flush=True)
        sync()
    result.update(end=stamp(),complete=True,passed=sum(x['passed'] for x in result['items']),unchanged=files()==result['sha256'])
    sync()
    return 0 if result['passed']==len(names) and result['unchanged'] else 1
if __name__=='__main__':raise SystemExit(main())
