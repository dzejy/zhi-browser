"""Owned-window input checks. The first stage uses targeted window messages.
Optional native stage uses paired physical-key events only if the exact test
process and foreground focus still match. It stops on intervening input and
does not open language settings, install languages or read candidate text.
"""
from window import *
from desktop_guard import require_desktop
from accessible import Client,view
from fixture import Seed
from gallery import save,stamp
from flows import Site,tool,visible,PAGE
from contextlib import ExitStack
from wake import perf,ms
import re
class K(C.Structure):
    _fields_=[('key',W.WORD),('code',W.WORD),('flags',W.DWORD),('time',W.DWORD),('extra',C.c_size_t)]
class M(C.Structure):
    _fields_=[('dx',W.LONG),('dy',W.LONG),('data',W.DWORD),('flags',W.DWORD),('time',W.DWORD),('extra',C.c_size_t)]
class InputValue(C.Union):
    _fields_=[('keyboard',K),('mouse',M)]
class Input(C.Structure):
    _fields_=[('kind',W.DWORD),('data',InputValue)]
class Last(C.Structure):
    _fields_=[('size',W.UINT),('at',W.DWORD)]
class Focus(C.Structure):
    _fields_=[('size',W.DWORD),('flags',W.DWORD)]+[(n,W.HWND) for n in ('active','focus','capture','menu','moving','caret')]+[('r',W.RECT)]
u.GetGUIThreadInfo.argtypes=[W.DWORD,C.POINTER(Focus)]
u.GetLastInputInfo.argtypes=[C.POINTER(Last)]
u.GetKeyboardLayout.argtypes=[W.DWORD];u.GetKeyboardLayout.restype=W.HANDLE
u.GetKeyboardLayoutList.argtypes=[C.c_int,C.POINTER(W.HANDLE)]
u.GetAsyncKeyState.argtypes=[C.c_int];u.GetAsyncKeyState.restype=C.c_short
u.SendInput.argtypes=[W.UINT,C.POINTER(Input),C.c_int];u.SendInput.restype=W.UINT
u.GetAncestor.argtypes=[W.HWND,W.UINT];u.GetAncestor.restype=W.HWND
def recent():
    v=Last();v.size=C.sizeof(v)
    assert u.GetLastInputInfo(C.byref(v))
    return v.at
def age():
    return (C.windll.kernel32.GetTickCount()-recent())&0xffffffff
def focus(app):
    tid=u.GetWindowThreadProcessId(app.hwnd,None)
    f=Focus();f.size=C.sizeof(f)
    if not tid or not u.GetGUIThreadInfo(tid,C.byref(f)):return None
    h=f.focus
    if not h or not app.owns(h) or u.GetAncestor(h,2)!=app.hwnd:return None
    return h
def locale(h):
    return u.GetKeyboardLayout(u.GetWindowThreadProcessId(h,None))
def layouts():
    n=u.GetKeyboardLayoutList(0,None)
    assert 0<n<=128
    items=(W.HANDLE*n)()
    return list(items[:u.GetKeyboardLayoutList(n,items)])
def code(v):
    if isinstance(v,int):return v
    return ord(v.upper())
class Keyboard:
    def __init__(self,app,native):
        self.app=app
        self.native=native
        self.before=locale(app.hwnd)
        self.layout_changed=False
        self.previous=None
    def enter(self):
        require_desktop(real_input=True)
        app=self.app
        self.verify()
        self.previous=recent()
        if self.native and age()<12000:raise RuntimeError('active input. Not safe to run native sequence.')
        if u.GetForegroundWindow()!=app.hwnd:
            u.SetForegroundWindow(app.hwnd);time.sleep(.32)
        app.report('preflight',foreground=u.GetForegroundWindow()==app.hwnd,focus=focus(app)==app.hwnd,
            initial_lang=hex(self.before&65535),available=[hex(v&65535) for v in layouts()],native=self.native)
        if self.native:assert u.GetForegroundWindow()==app.hwnd,'requires foreground'
        if self.before&65535!=0x804:
            zh=next((k for k in layouts() if k&65535==0x804),None)
            if not zh:raise RuntimeError('Chinese input locale is not installed')
            self.layout_changed=True
            app.msg(0x50,0,zh)
            wait(lambda:locale(app.hwnd)&65535==0x804,5,'test window Chinese layout')
    def leave(self):
        if self.layout_changed and self.app.owns(self.app.hwnd):
            self.app.msg(0x50,0,self.before)
            wait(lambda:locale(self.app.hwnd)==self.before,5,'original input locale')
            self.layout_changed=False
    def verify(self):
        app=self.app
        assert app.owns(app.hwnd)
        assert app.profile.resolve().is_relative_to(TMP.resolve())
        proc=psutil.Process(app.proc.pid)
        assert Path(proc.exe()).samefile(app.bin)
        assert '--profile-root='+str(app.profile) in proc.cmdline() and '--qa-ime' in proc.cmdline()
    def chord(self,*vs,delay=.115,web=False):
        keys=[code(v) for v in vs]
        assert all(v in [8,13,16,17,27,32,46,112,113,114] or 65<=v<=90 for v in keys)
        app=self.app
        target=focus(app) if web else app.hwnd
        assert target and app.owns(target)
        sequence=[(v,False) for v in keys]+[(v,True) for v in keys[::-1]]
        if self.native:
            require_desktop(real_input=True)
            assert C.sizeof(Input)==40
            batch=(Input*len(sequence))()
            for i,(k,up) in enumerate(sequence):
                batch[i].kind=1
                batch[i].data.keyboard=K(k,u.MapVirtualKeyW(k,0),2 if up else 0,0,0x5a35494d)
            if recent()!=self.previous:raise RuntimeError('external physical input detected. Stopped.')
            if any(u.GetAsyncKeyState(v)&0x8000 for v in [1,2,4,16,17,18,91,92]):
                raise RuntimeError('modifier or mouse button in use')
            if u.GetForegroundWindow()!=app.hwnd or focus(app)!=target or not app.owns(target):
                raise RuntimeError('target lost input foreground')
            n=u.SendInput(len(sequence),batch,C.sizeof(Input))
            if n!=len(sequence):raise RuntimeError('native key injection was blocked')
            time.sleep(.035)
            self.previous=recent()
        else:
            if len(keys)!=1:raise ValueError('modified keys require native mode')
            for k,up in sequence:
                sc=u.MapVirtualKeyW(k,0)
                app.msg(257 if up else 256,k,(0xc0000001 if up else 1)|(sc<<16),target)
        time.sleep(delay)
    def text(self,s,web=False):
        for ch in s:self.chord(ch,web=web)
        time.sleep(.35)
def snapshot(app,tag,photo=False):
    s=app.state()
    assert s['ime'] is not None
    data=dict(style=s['style'],focus=s['focus'],active=s['active'],tabs=s['tabs'],
              layers=s['layers'],ime=s['ime'],top=s['top'],scope=s['env'],busy=s['busy_tasks'])
    app.report('ime-observation',tag=tag,**data)
    if photo:app.shot(tag)
    return data
def entered(app):
    return app.state()['ime']['composing']
def ime_trial(app,kb,field,tag,mode):
    step=app.state(lambda s:s['focus']==f'Some({field})')
    clock=[step['active'],step['tabs'],step['doc'],step['ws'],step['env']]
    def same():
        s=app.state()
        assert [s['active'],s['tabs'],s['doc'],s['ws'],s['env']]==clock
        assert s['focus']==f'Some({field})'
        assert s['busy_tasks']==step['busy_tasks']
        return s['ime']
    if kb.native:kb.chord(17,'a')
    start=snapshot(app,tag+'-before')
    kb.text('xue')
    active=snapshot(app,tag+'-preedit',True)
    if not active['ime']['composing']:return dict(composition=False,initial=start,active=active)
    assert same()['composing']
    h=active['ime']
    pos=h.get('candidate_position')
    near=None
    rect=next((r for _,name,r,d in step['hits'] if name==f'Focus({field})'),None)
    if pos and rect:
        x,y,w,high=rect
        ix,iy=[v/step['scale'] for v in pos]
        near=bool(x-12<=ix<=x+w+12 and y-18<=iy<=y+high+32)
    data=dict(initial=start,active=active,composition=True,near=near,field_bounds=rect)
    if mode=='peek':return data
    kb.chord(27,delay=.4)
    data['cancel']=snapshot(app,tag+'-cancel')
    assert not same()['composing'] and data['cancel']['ime']['chars']==start['ime']['chars']
    kb.text('xue')
    assert same()['composing']
    kb.chord(13,delay=.4)
    data['enter']=snapshot(app,tag+'-enter',True)
    assert not same()['composing']
    if not kb.native:return data
    kb.chord(17,'z',delay=.32)
    data['undo_enter']=snapshot(app,tag+'-undo-enter')
    assert same()['chars']==start['ime']['chars']
    kb.text('xueshan')
    assert same()['composing']
    kb.chord(32,delay=.45)
    data['confirmed']=snapshot(app,tag+'-confirmed',True)
    assert not same()['composing'] and same()['han']>0
    kb.chord(17,'z',delay=.32)
    data['undo']=snapshot(app,tag+'-undo',True)
    assert same()['chars']==start['ime']['chars']
    return data
def execute(app,a,result):
    app.resize(1340,822)
    if a.style=='Elegant':
        tool(app,'Style');app.click('Pick(Style)',2);app.clear_layers()
    app.click('Show(Create)')
    app.state(lambda s:s['focus']=='Some(Name)')
    kb=Keyboard(app,a.native)
    try:
        kb.enter()
        result['name']=ime_trial(app,kb,'Name','01-name','peek' if a.only else 'full')
        if not result['name']['composition'] and a.native and a.shift:
            kb.chord(17,'a');kb.chord(8)
            kb.chord(16,delay=.45)
            result['name']=ime_trial(app,kb,'Name','02-open','peek' if a.only else 'full')
        assert result['name']['composition'],'No preedit in the actual IME'
        if a.only:return
    finally:kb.leave()
def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--style',choices=['Lumen','Elegant'],default='Lumen')
    p.add_argument('--native',action='store_true')
    p.add_argument('--shift',action='store_true')
    p.add_argument('--only',action='store_true')
    a=p.parse_args()
    # Both paths use the system IME, change layout and request foreground.
    # For passive coverage use clauses.py's synthetic editing fixtures.
    require_desktop(real_input=True)
    if a.native:
        print('checking that the user is idle before requesting foreground',flush=True)
        wait(lambda:age()>=12000,90,'idle keyboard/mouse for the safe native input test')
    seed=Seed(a.src,a.run)
    data=dict(start=stamp(),build=seed.build,mode='SendInput' if a.native else 'window messages',style=a.style)
    app=seed.prepare('ime',args=['--qa-ime','--qa-foreground'])
    app.trace=True
    try:
        with app:execute(app,a,data)
        data.update(exit=app.proc.returncode,passed=True)
    except Exception:
        data.update(error=traceback.format_exc(limit=6),passed=False)
        raise
    finally:
        data['end']=stamp()
        save(a.run/'report.json',data)
if __name__=='__main__':main()
