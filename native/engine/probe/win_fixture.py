"""Send only per-HWND synthetic messages to the launched probe's own windows."""
import ctypes as C
from ctypes import wintypes as W
from pathlib import Path
import sys
import time

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'qa'))
from capture import grab


U=C.WinDLL('user32',use_last_error=True)
U.SetThreadDpiAwarenessContext(C.c_void_p(-4))
U.GetDlgItem.restype=W.HWND
U.GetParent.restype=W.HWND
U.WindowFromPoint.restype=W.HWND
U.WindowFromPoint.argtypes=[W.POINT]
U.ChildWindowFromPointEx.argtypes=[W.HWND,W.POINT,W.UINT]
U.ChildWindowFromPointEx.restype=W.HWND


def xy(x,y):
    return (x&65535)|((y&65535)<<16)


def classname(h):
    b=C.create_unicode_buffer(256)
    U.GetClassNameW(h,b,len(b))
    return b.value


def screen_point(h,x,y):
    p=W.POINT(x,y)
    assert U.ClientToScreen(h,C.byref(p))
    return p


def bounds(h):
    r=W.RECT()
    assert U.GetWindowRect(h,C.byref(r))
    return [r.left,r.top,r.right,r.bottom]


def process(h):
    pid=W.DWORD()
    U.GetWindowThreadProcessId(h,C.byref(pid))
    return pid.value


class HitTest:
    def __init__(self,d,w,report):
        self.d=d
        self.parents=w['parents']
        self.parent=self.parents[0]
        self.dpi=w['dpi']
        self.pid=d.proc.pid
        self.surfaces=[d.wait('created',tab)['data']['hwnd'] for tab in (1,2,3)]
        assert all(U.GetParent(h)==self.parents[i//2] for i,h in enumerate(self.surfaces))
        self.report=report
        report['hits']=[]
        report['bounds']=[bounds(h) for h in self.surfaces]

    def assert_owner(self,h):
        assert h and process(h)==self.pid and U.IsWindow(h),('not fixture window',h)

    def send(self,h,msg,wp=0,lp=0):
        self.assert_owner(h)
        if not U.PostMessageW(h,msg,wp,lp):
            raise C.WinError(C.get_last_error())

    def image(self,name,parent=None):
        if self.report.get('skip_wgc'):
            return None
        h=parent or self.parent
        self.assert_owner(h)
        img=grab(h)
        img.save(self.d.run/(name+'.png'))
        return img

    def hit(self,x,y,window=None):
        window=window or self.parent
        self.assert_owner(window)
        pt=screen_point(window,x,y)
        h=U.WindowFromPoint(pt)
        physical=bool(h and process(h)==self.pid and (h==window or U.IsChild(window,h)))
        if not physical:
            # Another app may be in front. Never activate or send it any input.
            h=window
            while True:
                local=W.POINT(pt.x,pt.y)
                assert U.ScreenToClient(h,C.byref(local))
                child=U.ChildWindowFromPointEx(h,local,7)
                if not child or child==h:
                    break
                h=child
        self.assert_owner(h)
        assert U.ScreenToClient(h,C.byref(pt))
        self.report['hits'].append(dict(x=x,y=y,window=h,kind=classname(h),physical=physical))
        return h,pt.x,pt.y

    def click(self,x,y,drag=0,window=None):
        h,cx,cy=self.hit(x,y,window)
        self.send(h,0x200,0,xy(cx,cy))
        self.send(h,0x201,1,xy(cx,cy))
        if drag:
            for n in range(1,5):
                self.send(h,0x200,1,xy(cx+drag*n//4,cy+5*n))
        self.send(h,0x202,0,xy(cx+drag,cy+(20 if drag else 0)))
        return h

    def wheel(self,x,y):
        h,_,_=self.hit(x,y)
        p=screen_point(self.parent,x,y)
        self.send(h,0x20A,(-120&65535)<<16,xy(p.x,p.y))

    def web_click(self,tab,x,y,drag=0):
        return self.click((tab-1)*590+round(x*self.dpi/96),80+round(y*self.dpi/96),drag)

    def select_menu(self,id):
        d=self.d
        d.read()
        first=len(d.events)
        if id:
            button=U.GetDlgItem(self.parent,id)
            self.send(button,0xf5) # BM_CLICK, routed to the probe WM_COMMAND
        else:
            self.click(180,240)
        for tab in (1,2):
            d.wait('clipped',tab,lambda e:e['data']['blocked']==bool(id),start=first,timeout=5)
            assert bool(U.IsWindowEnabled(self.surfaces[tab-1]))!=bool(id)
        assert self.report['bounds']==[bounds(h) for h in self.surfaces]

    def run_menus(self):
        d=self.d
        self.image('00-panes')
        for i,(id,x,name) in enumerate([(1,95,'left'),(2,980,'right'),(3,532,'more')],1):
            self.select_menu(id)
            time.sleep(.08)
            self.image(f'0{i}-menu-{name}')
            first=len(d.events)
            self.click(x,60)
            self.click(x,224,drag=34)
            self.wheel(x,227)
            d.wait('control',match=lambda e:e['action']=='inside',start=first,timeout=5)
            d.wait('control',match=lambda e:e['action']=='wheel',start=first,timeout=5)
        first=len(d.events)
        self.select_menu(0)
        d.wait('control',match=lambda e:e['action']=='outside',start=first)
        self.click(150,57)
        d.wait('control',match=lambda e:e['action']=='bookmark',start=first)
        time.sleep(.1)
        d.read()
        assert [e['action'] for e in d.events if e['kind']=='control']==[
            'menu','inside','inside','wheel','menu','inside','inside','wheel',
            'menu','inside','inside','wheel','outside','bookmark']
        for tab in (1,2):
            current=d.page(tab,'capture',event='capture')
            assert current['title'].endswith('|0|0|') and current['scroll']==0,current['title']
        self.image('04-closed')
        self.report['checks'].append('menu left/right/more over bookmarks and both pages, no click/drag/wheel leak, no resize')

    def input(self):
        d=self.d
        for i,name in [(1,'左栏中文'),(2,'右栏中文')]:
            first=len(d.events)
            doc=d.wait('document',i)['doc']
            d.command('grant',tab=i,doc=doc,lease=500+i,ttl_ms=30000,write=True)
            d.wait('granted',i,start=first)
            seen=d.page(i,'observe',lease=500+i,event='observe')
            target=next(el['element'] for el in seen['elements'] if el['tag']=='input')
            h=self.web_click(i,80,94)
            d.wait('title',i,lambda e:e['data']['title'].endswith('|1|0|'),start=first,timeout=5)
            d.wait('takeover',i,start=first,timeout=5)
            d.page(i,'fill',element=target,text='拒绝旧队列',lease=500+i,event='error')
            for ch in name:
                self.send(h,0x102,ord(ch),1)
            d.wait('title',i,lambda e:e['data']['title'].endswith('|1|0|'+name),start=first,timeout=5)
            d.wait('activity',i,lambda e:e['data']['dirty'],start=first,timeout=5)
            self.send(h,0x100,0x70,1)
            self.send(h,0x101,0x70,0xc0000001)
            d.wait('shortcut',i,lambda e:e['data']['key']=='f1',start=first,timeout=5)
            first=len(d.events)
            d.command('shortcuts',tab=i,keys=['f2','ctrl+k','ctrl+alt+1','x','shift+q','f13'])
            active=d.wait('shortcuts',i,start=first)['data']
            assert active==dict(ok=False,custom=True,count=3,skipped=3),active
            self.send(h,0x100,0x71,0x003c0001)
            self.send(h,0x100,0x71,0x403c0001)
            self.send(h,0x101,0x71,0xc03c0001)
            d.wait('shortcut',i,lambda e:e['data']['key']=='f2',start=first,timeout=5)
            d.command('shortcuts',tab=i,keys=[])
            reset=d.wait('shortcuts',i,lambda e:not e['data']['custom'],start=first)['data']
            assert reset['ok'] and not reset['skipped'],reset
            assert [e['data']['key'] for e in d.events[first:]
                    if e['kind']=='shortcut' and e['tab']==i]==['f2']
        self.image('05-typing')
        self.report['checks'].append('two accounts, targeted Chinese WM_CHAR, F1, custom F2, invalid chord rejection, repeat suppression, takeover while queue pending')
