"""Window-specific GPUI tests. Runs a local QA executable, never a user's profile.
The 'qa' feature exposes a write-only layout/identity snapshot. This driver uses
real HWND events and per-window capture, with no in-process command channel.
"""
from __future__ import annotations
import argparse, ctypes as C, json, os, subprocess, sys, time, tempfile, traceback
from pathlib import Path
from ctypes import wintypes as W
import psutil
from desktop_guard import DesktopBlocked, require_desktop
import qa_cleanup
ROOT=Path(__file__).resolve().parents[2]
TMP=ROOT/'tmp/v5'
sys.path.insert(0,str(ROOT/'native/engine/qa'))
import capture
u=C.WinDLL('user32',use_last_error=True)
u.SetProcessDpiAwarenessContext(C.c_void_p(-4))
u.GetForegroundWindow.restype=W.HWND
u.GetFocus.restype=W.HWND
u.PostMessageW.argtypes=[W.HWND,W.UINT,W.WPARAM,W.LPARAM]
u.SendMessageTimeoutW.argtypes=[W.HWND,W.UINT,W.WPARAM,W.LPARAM,W.UINT,W.UINT,C.POINTER(C.c_size_t)]
u.GetClientRect.argtypes=[W.HWND,C.POINTER(W.RECT)]
u.GetWindowRect.argtypes=[W.HWND,C.POINTER(W.RECT)]
u.GetWindowThreadProcessId.argtypes=[W.HWND,C.POINTER(W.DWORD)]
u.GetDpiForWindow.argtypes=[W.HWND]
u.SetWindowPos.argtypes=[W.HWND,W.HWND,C.c_int,C.c_int,C.c_int,C.c_int,W.UINT]
u.ShowWindowAsync.argtypes=[W.HWND,C.c_int]
u.SetForegroundWindow.argtypes=[W.HWND]
u.IsWindowVisible.argtypes=[W.HWND]
u.IsWindow.argtypes=[W.HWND]
u.ClientToScreen.argtypes=[W.HWND,C.POINTER(W.POINT)]
u.ScreenToClient.argtypes=[W.HWND,C.POINTER(W.POINT)]
u.ChildWindowFromPointEx.argtypes=[W.HWND,W.POINT,W.UINT]
u.ChildWindowFromPointEx.restype=W.HWND
u.IsWindowEnabled.argtypes=[W.HWND]
u.IsWindowEnabled.restype=W.BOOL

def wait(fn,timeout=10,what='condition'):
    t=time.monotonic()
    while time.monotonic()-t<timeout:
        val=fn()
        if val:return val
        time.sleep(.045)
    raise TimeoutError(what)

def winlist(pid):
    wins=[]
    @C.WINFUNCTYPE(W.BOOL,W.HWND,W.LPARAM)
    def cb(h,_):
        p=W.DWORD();u.GetWindowThreadProcessId(h,C.byref(p))
        if p.value==pid:
            cls=C.create_unicode_buffer(240);title=C.create_unicode_buffer(240)
            u.GetClassNameW(h,cls,240);u.GetWindowTextW(h,title,240)
            if u.IsWindowVisible(h): wins.append((h,cls.value,title.value))
        return True
    u.EnumWindows(cb,0)
    return wins

class Session:
    def __init__(self,src=TMP/'dev',folder=None,osr=False,args=(),trace=True):
        self.folder=Path(folder or tempfile.mkdtemp(prefix='ui-',dir=TMP)).resolve()
        if not self.folder.is_relative_to(TMP.resolve()) or self.folder == TMP.resolve():
            raise DesktopBlocked('BLOCKED: dedicated folder required under tmp/v5')
        self.folder.mkdir(exist_ok=True,parents=True)
        self.profile=self.folder/'profile'
        # Several flows intentionally reopen the same profile before exit.
        # Only its original creator owns disposal, never a later invocation.
        if not self.profile.exists():
            qa_cleanup.make_scratch(self.profile)
        self.root=self.profile/'Default'
        self.src=Path(src).resolve()
        self.bin=self.src/'zhi5.exe'
        self.osr=osr
        self.args=[self.bin, '--profile-root='+str(self.profile)]+(['--osr'] if osr else [])+list(args)
        self.trace=trace
        self.id=1
        self.hwnd=None
        self.proc=None
        self.t0=time.perf_counter()
        self.file=self.folder/'events.ndjson'
    def report(self,name,**data):
        row={'time':round(time.perf_counter()-self.t0,3),'name':name,**data}
        print(json.dumps(row,ensure_ascii=False),flush=True)
        with self.file.open('a',encoding='utf-8') as f:f.write(json.dumps(row,ensure_ascii=False)+'\n')
    def read(self):
        file=self.root/f'qa-window-{self.id}.json'
        try:
            row=json.loads(file.read_text('utf8'))
            if not row.get('hwnd') or not self.owns(row['hwnd']):return None
            return row
        except (FileNotFoundError,PermissionError,ValueError,OSError):return None
    def owns(self,h):
        pid=W.DWORD();u.GetWindowThreadProcessId(h,C.byref(pid))
        return pid.value==self.proc.pid and self.proc.poll() is None
    def start(self):
        mode = require_desktop(real_input='--qa-foreground' in self.args)
        profile = '--profile-root=' + str(self.profile)
        if (self.profile.resolve() != self.folder / 'profile' or self.args[:2] != [self.bin, profile]
                or any(str(arg).startswith('--profile-root') for arg in self.args[2:])):
            raise DesktopBlocked('BLOCKED: isolated QA profile required')
        self.t0=time.perf_counter()
        with (self.folder/'app.log').open('ab') as log:
            self.proc=subprocess.Popen(self.args,cwd=self.bin.parent,stdout=log,stderr=log,
                                       stdin=subprocess.DEVNULL,creationflags=subprocess.CREATE_NO_WINDOW)
        qa_cleanup.watch_process(self.profile, self.proc)
        self.report('start',pid=self.proc.pid,folder=str(self.folder),desktop=mode)
        def ready():
            if (code:=self.proc.poll()) is not None:
                raise RuntimeError(f'early exit {code}, {hex(code&0xffffffff)}')
            wins=winlist(self.proc.pid)
            if self.trace:
                row=self.read()
                return row['hwnd'] if row else None
            return next((h for h,c,t in wins if '智浏览器' in t),None)
        self.hwnd=wait(ready,28,'No native window')
        require_desktop(hwnd=self.hwnd)
        self.report('ready',hwnd=self.hwnd,wins=winlist(self.proc.pid),dpi=u.GetDpiForWindow(self.hwnd))
        return self
    def state(self,cond=lambda x:True,timeout=5):
        def test():
            row=self.read()
            if row and cond(row):return row
            if self.proc.poll() is not None:raise RuntimeError(f'window exited {self.proc.returncode}')
        return wait(test,timeout,'window snapshot for '+str(cond))
    def resize(self,w,h):
        require_desktop(hwnd=self.hwnd)
        if not self.owns(self.hwnd):raise DesktopBlocked('BLOCKED: not our window')
        if u.IsZoomed(self.hwnd):u.ShowWindowAsync(self.hwnd,4)
        time.sleep(.24)
        dpi=u.GetDpiForWindow(self.hwnd)/96
        wr=W.RECT();cr=W.RECT()
        u.GetClientRect(self.hwnd,C.byref(cr));u.GetWindowRect(self.hwnd,C.byref(wr))
        dx=wr.right-wr.left-cr.right;dy=wr.bottom-wr.top-cr.bottom
        assert u.SetWindowPos(self.hwnd,None,32,35,round(w*dpi)+dx,round(h*dpi)+dy,0x14)
        time.sleep(.5)
        if self.trace:self.report('resize',size=self.state()['size'],target=[w,h])
    def shot(self,name):
        assert self.owns(self.hwnd)
        time.sleep(.18)
        for attempt in range(3):
            try:
                im=capture.grab(self.hwnd)
                break
            except (subprocess.TimeoutExpired,RuntimeError) as err:
                self.report("capture-retry",reason=str(err))
                if attempt==2:raise
                time.sleep(.32)
        path=self.folder/(name+'.png')
        im.save(path)
        self.report('shot',file=path.name,size=im.size)
        return im
    def msg(self,m,wp=0,lp=0,h=None):
        h=h or self.hwnd
        if not self.owns(h):raise DesktopBlocked('BLOCKED: not our window')
        if m != 16:require_desktop(hwnd=h)  # Always permit WM_CLOSE on our disposable process.
        if not u.PostMessageW(h,m,wp,lp):raise C.WinError(C.get_last_error())
    def hit(self,label,depth=None,index=0):
        def find():
            s=self.read()
            if not s:return None
            items=[(r,d) for _,a,r,d in s['hits'] if label==a and (depth is None or d==depth)]
            if len(items)>index:
                (x,y,w,h),d=items[index];return x+w/2,y+h/2,d
        try:return wait(find,4,f'No visible {label}')
        except TimeoutError:
            s=self.read()
            if s:self.report('visible',items=[a for _,a,r,d in s['hits'] if d>0])
            raise
    def click_at(self,x,y,button='left',pause=.24):
        dpi=u.GetDpiForWindow(self.hwnd)/96
        pos=round(x*dpi)|round(y*dpi)<<16
        down,up,button={'left':(513,514,1),'right':(516,517,2),'middle':(519,520,16)}[button]
        # Send the click as one ordered pair. A synthetic press has no
        # OS-wide key state and must not depend on a real cursor's position.
        self.msg(512,0,pos);self.msg(down,button,pos);self.msg(up,0,pos)
        time.sleep(pause)
    def drag(self,start,end,steps=9,pause=.2):
        dpi=u.GetDpiForWindow(self.hwnd)/96
        def packed(t):
            x,y=(round((a+(b-a)*t)*dpi) for a,b in zip(start,end))
            assert 0<=x<=32767 and 0<=y<=32767
            return x|(y<<16)
        self.msg(512,0,packed(0));time.sleep(.05)
        self.msg(513,1,packed(0))
        for i in range(1,steps+1):
            time.sleep(.027)
            self.msg(512,1,packed(i/steps))
        self.msg(514,0,packed(1));time.sleep(pause)
    def switch_window(self,id):
        self.id=id
        row=self.state(timeout=12)
        self.hwnd=row['hwnd']
        self.report('switch-window',id=id,hwnd=self.hwnd)
        return row
    def click(self,label,depth=None,index=0,button='left',pause=.24):
        x,y,d=self.hit(label,depth,index);self.report('click',target=label,at=[x,y],depth=d,button=button)
        self.click_at(x,y,button,pause)
    def child_at(self,x,y):
        assert self.owns(self.hwnd)
        dpi=u.GetDpiForWindow(self.hwnd)/96
        screen=W.POINT(round(x*dpi),round(y*dpi))
        assert u.ClientToScreen(self.hwnd,C.byref(screen))
        h=self.hwnd
        for _ in range(12):
            assert self.owns(h)
            p=W.POINT(screen.x,screen.y)
            assert u.ScreenToClient(h,C.byref(p))
            child=u.ChildWindowFromPointEx(h,p,7)
            if not child or child==h:
                assert self.owns(h) and u.IsWindowEnabled(h)
                return h,p.x,p.y
            h=child
        raise AssertionError('unexpected nesting')
    def web_click(self,tab,x,y):
        state=self.state(lambda s:any(p[0]==tab for p in s['web']))
        sx,sy,sw,sh=next(r for t,r in state['web'] if t==tab)
        assert not state['popup'] and 0<=x<sw and 0<=y<sh
        h,px,py=self.child_at(sx+x,sy+y)
        assert h!=self.hwnd,'expected a live web surface'
        self.report('web-click',tab=tab,client=[x,y],hwnd=h)
        pos=(px&0xffff)|((py&0xffff)<<16)
        self.msg(512,0,pos,h);self.msg(513,1,pos,h);self.msg(514,0,pos,h)
        return h
    def web_type(self,h,text):
        assert h!=self.hwnd
        for ch in text:
            assert ord(ch)<65536 and u.IsWindowEnabled(h)
            self.msg(258,ord(ch),1,h);time.sleep(.025)
    def wheel(self,x,y,ticks,pause=.19):
        dpi=u.GetDpiForWindow(self.hwnd)/96
        p=W.POINT(round(x*dpi),round(y*dpi))
        assert u.ClientToScreen(self.hwnd,C.byref(p))
        self.msg(512,0,round(x*dpi)|round(y*dpi)<<16)
        self.msg(522,(120*ticks&0xffff)<<16,(p.x&0xffff)|((p.y&0xffff)<<16))
        time.sleep(pause)
    def panel_click(self,label,depth=2,limit=24):
        for i in range(limit):
            s=self.state(lambda s:s.get('popup') and s['hits'])
            if any(a==label and d==depth for _,a,r,d in s['hits']):
                self.click(label,depth);return
            x,y,w,h=s['popup'];self.wheel(x+w*.4,y+h*.6,-3)
        raise AssertionError('out of reach '+label)
    def clear_layers(self):
        for _ in range(9):
            s=self.state()
            if not s['popup']:return
            before=(s.get('layers'),s.get('top'),s.get('popup'))
            self.key('escape')
            # A queued style transaction can delay a frame. Do not fire a
            # sequence of escapes through the panel into the document.
            def advanced():
                v=self.read()
                return v and (v.get('layers'),v.get('top'),v.get('popup'))!=before
            try:wait(advanced,.68,'layer state change')
            except TimeoutError:pass
        self.state(lambda s:not s.get('popup'),2)
    def plain_input(self):
        # Windows can sample physical modifiers during posted test messages.
        # A plain Enter must never become Shift+Enter (Little Zhi). Do not
        # release or change any system key, just wait for a clear sample.
        def clear():
            return not any(u.GetAsyncKeyState(k)&0x8000 for k in (16,17,18,91,92))
        if not clear():
            self.report('waiting-for-plain-input')
            # A held modifier in a different application can last several
            # seconds. Require a quiet interval before posting to this HWND.
            def stable():
                if not clear():return False
                time.sleep(.12)
                return clear()
            wait(stable,45,'physical modifier still active')
    def key(self,key,delay=.17):
        self.plain_input()
        vk={'enter':13,'escape':27,'tab':9,'up':38,'down':40,'left':37,'right':39,'space':32,'end':35,'home':36,'pageup':33,'pagedown':34,'delete':46,'back':8,'f11':122,'f5':116}[key]
        sc=u.MapVirtualKeyW(vk,0)
        self.msg(256,vk,1|(sc<<16));self.msg(257,vk,0xc0000001|(sc<<16))
        time.sleep(delay)
    def type(self,text):
        for ch in text:
            assert ord(ch)<65536
            self.msg(258,ord(ch),1);time.sleep(.015)
        time.sleep(.175)
    def close(self):
        if not self.proc:return
        if self.proc.poll() is None:
            for h,cls,title in winlist(self.proc.pid):
                if '智浏览器' in title:self.msg(16,h=h)
            try:self.proc.wait(9)
            except subprocess.TimeoutExpired:
                self.report('abnormal-close',wins=winlist(self.proc.pid))
                # Kill only the exact subprocess created by this invocation.
                self.proc.kill();self.proc.wait(5)
        self.report('exit',code=self.proc.returncode)
    def __enter__(self):
        try:return self.start()
        except Exception:
            if self.proc:self.report('failed',wins=winlist(self.proc.pid))
            self.close()
            raise
    def __exit__(self,*err):
        if err[0] and self.proc.poll() is None:
            try:self.shot('failure')
            except Exception:pass
        self.close()
        if not err[0]:assert self.proc.returncode==0

def main():
    ap=argparse.ArgumentParser()
    ap.add_argument('--src',type=Path,default=TMP/'dev')
    ap.add_argument('--run',type=Path)
    ap.add_argument('--osr',action='store_true')
    ap.add_argument('--simple',action='store_true')
    ap.add_argument('--url')
    a=ap.parse_args()
    with Session(a.src,a.run,a.osr,[a.url] if a.url else []) as app:
        time.sleep(1)
        app.shot('00-first')
        if a.simple:return
        app.resize(1440,780)
        app.shot('01-lumen')
        app.click('Tool(Style)')
        app.shot('02-style')
        app.click('Pick(Style)')
        app.key('escape')
        app.shot('03-elegant')
        app.click('Show(Create)')
        app.type('资料研究甲')
        app.shot('04-create')
        app.key('enter')
        app.state(lambda s:s['ws']!=1)
        app.shot('05-switched')
        app.click('Space(1)')
        app.state(lambda s:s['ws']==1)
        app.click('ToggleHome')
        app.shot('06-focus')
        app.click('ToggleHome')
        app.shot('07-return')

if __name__=='__main__':main()
