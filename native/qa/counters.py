"""OS counters for owned fixtures. Each sample contains aggregate values
and role counts for one subprocess tree. No process command lines, user
profiles, remote endpoints, outside PIDs or URLs are retained.
"""
from __future__ import annotations
import ctypes as C, ctypes.wintypes as W, time, os, json, psutil, threading
from collections import Counter
from pathlib import Path
MB=1024*1024
pdh=C.WinDLL('pdh',use_last_error=True)
def sig(dll,func,args,result=C.c_uint32):
    call=getattr(dll,func)
    call.argtypes=args;call.restype=result
    return call
class Data(C.Structure):
    _fields_=[("status",W.DWORD),("value",C.c_longlong)]
class Item(C.Structure):
    _fields_=[("name",C.c_void_p),("data",Data)]
H=C.c_void_p
PD=C.POINTER(W.DWORD)
pdh_open=sig(pdh,'PdhOpenQueryW',[W.LPCWSTR,C.c_size_t,C.POINTER(H)])
pdh_add=sig(pdh,'PdhAddEnglishCounterW',[H,W.LPCWSTR,C.c_size_t,C.POINTER(H)])
pdh_collect=sig(pdh,'PdhCollectQueryData',[H])
pdh_values=sig(pdh,'PdhGetFormattedCounterArrayW',[H,W.DWORD,PD,PD,H])
pdh_close=sig(pdh,'PdhCloseQuery',[H])

def gpu_usage(pids):
    query=H();counter=H()
    if pdh_open(None,0,C.byref(query)):return None
    try:
        if pdh_add(query,r"\GPU Process Memory(*)\Dedicated Usage",0,C.byref(counter)) or pdh_collect(query):return None
        size=W.DWORD();count=W.DWORD()
        if pdh_values(counter,0x400,C.byref(size),C.byref(count),None)!=0x800007d2:return None
        if not 0<size.value<8*MB:return None
        buf=C.create_string_buffer(size.value)
        if pdh_values(counter,0x400,C.byref(size),C.byref(count),buf):return None
        if count.value*C.sizeof(Item)>len(buf):return None
        rows=C.cast(buf,C.POINTER(Item))
        found={}
        for i in range(count.value):
            row=rows[i];ptr=row.name
            if row.data.status not in (0,1) or not ptr:continue
            pos=ptr-C.addressof(buf)
            if pos%2 or pos<0 or pos>=len(buf):continue
            name=C.wstring_at(ptr,min((len(buf)-pos)//2,180)).split('\0',1)[0].split('_')
            if len(name)>1 and name[0]=='pid' and name[1].isdigit():
                pid=int(name[1])
                if pid in pids:found[pid]=found.get(pid,0)+max(row.data.value,0)
        return sum(found.values())/MB if found else None
    finally:pdh_close(query)

iph=C.WinDLL('iphlpapi',use_last_error=True)
tcp=sig(iph,'GetExtendedTcpTable',[H,PD,W.BOOL,W.DWORD,C.c_int,W.DWORD])
def sockets(pids):
    # IPv4 only. Check counts, never collect outside connection details.
    size=W.DWORD(0)
    for _ in range(4):
        if size.value>32*MB:return None
        a=(W.DWORD*max(128,(size.value+3)//4))()
        size.value=C.sizeof(a)
        code=tcp(a,C.byref(size),False,2,5,0)
        if code==122:continue
        if code or a[0]>(len(a)-1)//6:return None
        d=Counter()
        for i in range(a[0]):
            if a[6*i+6] not in pids:continue
            state=a[6*i+1]
            if state==2:
                d['listen']+=1
                if a[6*i+2]&255!=127:d['outside']+=1
            if state==5:d['established']+=1
        return {k:d[k] for k in ('listen','outside','established')}
    return None
class Power(C.Structure):
    _fields_=[("ac",W.BYTE),("flags",W.BYTE),("charge",W.BYTE),("save",W.BYTE),("left",W.DWORD),("full",W.DWORD)]
power=sig(C.windll.kernel32,'GetSystemPowerStatus',[C.POINTER(Power)],W.BOOL)
def condition():
    status=Power()
    ok=power(C.byref(status))
    return dict(logical=psutil.cpu_count(),physical=psutil.cpu_count(logical=False),total_mib=psutil.virtual_memory().total//MB,
        ac=status.ac if ok else None,low_power=status.save if ok else None)
def role(process,top):
    n=process.name().lower()
    if top:return 'browser'
    if n in ('mihomo.exe','zhi-bridge.exe','ollama.exe','llama-server.exe'):return n[:-4]
    try:parts=process.cmdline()
    except (psutil.AccessDenied,OSError):return 'unknown'
    kind=next((arg[7:] for arg in parts if arg.startswith('--type=')),None)
    if kind=='renderer' and '--extension-process' in parts:return 'extension'
    return {'renderer':'renderer','gpu-process':'gpu','utility':'service','crashpad-handler':'diagnostics'}.get(kind,'other')
class Sample:
    def __init__(self,app,raw=True):
        self.app=app
        self.proc=psutil.Process(app.proc.pid)
        self.start=time.perf_counter()
        self.previous={}
        self.time=self.start
        self.max={}
        self.errors=[]
        self.file=app.folder/'resources.ndjson' if raw else None
        self.cpus=psutil.cpu_count()
        psutil.cpu_percent()
    def system(self,phase,detail=True):
        assert self.app.proc.poll() is None and self.proc.is_running()
        t=time.perf_counter()
        d={'t':round(t-self.start,3),'at':time.time(),'phase':phase}
        current={}
        cpu=0.;roles=Counter();private=Counter();total=Counter()
        working=Counter()
        missed=0
        children=[self.proc]+self.proc.children(recursive=True)
        for p in children:
            try:
                with p.oneshot():
                    ct=p.create_time()
                    if ct<self.proc.create_time()-.01:continue
                    info=p.memory_info()
                    tick=p.cpu_times()
                    item=(p.pid,ct)
                    # No process outside this tree contributes to its group.
                    before=self.previous.get(item)
                    used=tick.user+tick.system
                    if before:cpu+=max(0.,used-before[0])
                    current[item]=(used,before[1] if before else role(p,p==self.proc))
                    r=current[item][1];roles[r]+=1
                    private[r]+=info.private
                    working[r]+=info.rss
                    total['handles']+=p.num_handles()
                    total['threads']+=p.num_threads()
            except (psutil.Error,OSError,ValueError):
                missed+=1
        pids={pid for pid,_ in current}
        d.update(group_cpu=round(100*cpu/self.cpus/max(.001,t-self.time),3) if self.previous else None,
             processes=len(current),missed=missed,roles=dict(roles),private_mib=round(sum(private.values())/MB,3),
             resident_mib=round(sum(working.values())/MB,3),by_role={k:round(v/MB,3) for k,v in private.items()},
             threads=total['threads'],handles=total['handles'])
        self.previous=current;self.time=t
        if detail:
            v=gpu_usage(pids);d.update(gpu_mib=None if v is None else round(v,3),tcp4=sockets(pids))
        ram=psutil.virtual_memory()
        d.update(ram_percent=ram.percent,free_mib=round(ram.available/MB,1),machine_cpu=psutil.cpu_percent())
        if self.app.trace:
            state=self.app.read()
            if state:
                d.update(tabs=state['tabs'],shown=len(state['web']),tasks=state['busy_tasks'],waiting=state['network']['waiting'],
                    grants=state['grants'],engine=state.get('resources'),pending=state.get('pending'))
        d.update(sample_ms=round((time.perf_counter()-t)*1000,2))
        for k,v in d.items():
            if type(v) in (int,float):self.max[k]=max(v,self.max.get(k,0))
        if self.file:
            with self.file.open('a',encoding='utf8') as f:f.write(json.dumps(d,ensure_ascii=False)+'\n')
        return d
def peak(samples):
    return {k:max((row[k] for row in samples if row.get(k)!=None),default=None) for k in
        ('processes','private_mib','resident_mib','threads','handles','gpu_mib','group_cpu','machine_cpu','ram_percent','sample_ms')}
