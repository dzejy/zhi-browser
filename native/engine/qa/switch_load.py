"""Pair the application's own HWND switch measurements with machine load.

The only extra observations are system CPU percentage, available memory
and QPC time. No global input, process names or desktop images are taken.
"""
from pathlib import Path
import argparse
import json
import statistics
import sys
import threading
import time
import psutil

ROOT=Path(__file__).resolve().parents[3]
sys.path.insert(0,str(ROOT/'native/qa'))
from switch import main as switches


def main():
    p=argparse.ArgumentParser(add_help=False)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--src',type=Path,required=True)
    args,_=p.parse_known_args()
    tmp=(ROOT/'tmp/v5').resolve()
    assert args.src.resolve().is_relative_to(tmp)
    assert args.run.resolve().is_relative_to(tmp) and not args.run.exists()
    assert psutil.virtual_memory().available>3*1024**3
    done=threading.Event()
    samples=[]

    def sample():
        while not done.is_set():
            begin=time.perf_counter_ns()
            cpu=psutil.cpu_percent(interval=.4)
            samples.append(dict(start=begin,end=time.perf_counter_ns(),cpu=cpu,
                                available_mib=psutil.virtual_memory().available//1024**2))
    thread=threading.Thread(target=sample,daemon=True)
    thread.start()
    try:
        switches()
    finally:
        done.set()
        thread.join(2)
        path=args.run/'report.json'
        if path.is_file():
            report=json.loads(path.read_text(encoding='utf8'))
            cases=report.get('switches',[])
            if cases:
                lo=cases[0]['request_ns']
                hi=cases[-1]['request_ns']+int(cases[-1].get('interactive_ms',0)*1e6)
                rows=[s for s in samples if lo<=s['end'] and s['start']<=hi]
                if rows:
                    load=dict(cpu_median=statistics.median(s['cpu'] for s in rows),
                              cpu_peak=max(s['cpu'] for s in rows),
                              available_min_mib=min(s['available_mib'] for s in rows),
                              samples=rows)
                    (args.run/'load.json').write_text(json.dumps(load,indent=2),encoding='utf8')


if __name__=='__main__':
    main()
