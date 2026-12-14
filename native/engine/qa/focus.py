"""Per-thread focus diagnostics for GPUI split views on the local QA build."""
import argparse,ctypes as C,sys,time
from contextlib import ExitStack
from ctypes import wintypes as W
from pathlib import Path

ROOT=Path(__file__).resolve().parents[3]
sys.path.insert(0,str(ROOT/'native/qa'))
import flows,split
from window import Session,u


class ThreadState(C.Structure):
    _fields_=[('size',W.DWORD),('flags',W.DWORD)]+[
        (name,W.HWND) for name in ('active','focus','capture','menu','move','caret')]+[('rect',W.RECT)]


u.GetGUIThreadInfo.argtypes=[W.DWORD,C.POINTER(ThreadState)]
u.GetClassNameW.argtypes=[W.HWND,W.LPWSTR,C.c_int]
u.GetParent.argtypes=[W.HWND]
u.GetParent.restype=W.HWND


class Trace(Session):
    delay=0.
    click_delay=offset=0
    packet=burst=reverse=False
    def web_click(self,tab,x,y):
        time.sleep(self.click_delay)
        if tab!=2:x+=self.offset
        if self.reverse:
            self.reverse=False
            other=next(i for i,r in self.state()['web'] if i!=tab)
            h=super().web_click(other,x,y)
            time.sleep(.28)
            self.web_type(h,'乙')
            time.sleep(.5)
        return super().web_click(tab,x,y)
    def lineage(self,h):
        result=[]
        while h and len(result)<10 and self.owns(h):
            name=C.create_unicode_buffer(128)
            u.GetClassNameW(h,name,len(name))
            result.append([h,name.value])
            if h==self.hwnd:break
            h=u.GetParent(h)
        return result
    def report_focus(self,h,phase):
        pid=W.DWORD()
        tid=u.GetWindowThreadProcessId(h,C.byref(pid))
        assert self.owns(h) and pid.value==self.proc.pid and tid
        info=ThreadState()
        info.size=C.sizeof(info)
        if not u.GetGUIThreadInfo(tid,C.byref(info)):raise C.WinError()
        self.report('focus',phase=phase,target=self.lineage(h),focus=self.lineage(info.focus),
                    capture=self.lineage(info.capture),active=self.state()['active'])
    def web_type(self,h,text):
        self.report_focus(h,'after_click')
        if self.delay:
            time.sleep(self.delay)
            self.report_focus(h,'settled')
        if self.burst and text=='乙':text+='甲A乙学1'
        for ch in text:
            if self.packet:self.msg(256,0xe7,1,h)
            super().web_type(h,ch)
            if self.packet:self.msg(257,0xe7,0xc0000001,h)
        self.report_focus(h,'sent')


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--src',type=Path,required=True)
    parser.add_argument('--run',type=Path,required=True)
    parser.add_argument('--osr',action='store_true')
    parser.add_argument('--delay',type=float,default=0.)
    parser.add_argument('--click-delay',type=float,default=0.)
    parser.add_argument('--offset',type=int,default=0)
    parser.add_argument('--packet',action='store_true')
    parser.add_argument('--burst',action='store_true')
    parser.add_argument('--reverse',action='store_true')
    args=parser.parse_args()
    if not __debug__ or not args.src.resolve().is_relative_to((ROOT/'tmp/v5').resolve()):
        raise RuntimeError('QA build only')
    Trace.delay=args.delay
    Trace.click_delay=args.click_delay
    Trace.offset=args.offset
    Trace.packet=args.packet
    Trace.burst=args.burst
    Trace.reverse=args.reverse
    flows.PAGE=flows.PAGE.replace('</script>',"""
    for(const name of ['focus','blur','keypress','keydown','beforeinput']) {
      document.addEventListener(name,event=>send('diagnostic:'+name+':'+(event.target.id||'other')
        +':'+document.hasFocus()+':'+event.keyCode+':'+event.defaultPrevented),true);
    }
    document.addEventListener('click',event=>{
      const el=document.activeElement;
      send('diagnostic:click:'+event.detail+':'+el.id+':'+document.hasFocus()+':'+el.selectionStart+':'+el.selectionEnd+':'+document.getSelection().type);
      setTimeout(()=>send('diagnostic:clicked:'+el.id+':'+document.hasFocus()+':'+el.selectionStart+':'+el.selectionEnd+':'+document.getSelection().type),160)
    })
    document.addEventListener('keypress',e=>setTimeout(()=>{
      const input=document.querySelector('input');
      send('diagnostic:default:'+e.defaultPrevented+':'+document.visibilityState+
        ':'+input.selectionStart+':'+input.selectionEnd+':'+input.readOnly+':'+document.getSelection().type)
    },120))
    </script>""")
    with ExitStack() as ctx:
        origin=ctx.enter_context(flows.Site('ALPHA'))
        sites=[origin]+[ctx.enter_context(flows.Site(label,origin.server_port))
            for label in ('BRAVO','CHARLIE')]
        with Trace(args.src,args.run,args.osr,args=[origin.url+'/first']) as app:
            try:split.run(app,sites,True)
            finally:flows.record_site(app,sites)


if __name__=='__main__':main()
