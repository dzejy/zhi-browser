"""Windows UIA + WGC tests. Use the public UI tree of the actual runtime,
including uninstrumented builds. No access to other processes or UIA edits.
"""
from window import *
import hashlib
PROBE=TMP/'tools/access.exe'
def snapshot(app,invoke=None):
    assert app.owns(app.hwnd)
    assert app.profile.resolve().is_relative_to(TMP.resolve())
    proc=psutil.Process(app.proc.pid)
    assert Path(proc.exe()).samefile(app.bin)
    assert '--profile-root='+str(app.profile) in proc.cmdline()
    cmd=[str(PROBE),str(app.hwnd),str(proc.pid)]
    if invoke:cmd.append(invoke)
    result=subprocess.run(cmd,capture_output=True,timeout=getattr(app,'uia_timeout',10),creationflags=subprocess.CREATE_NO_WINDOW)
    if result.returncode:
        raise AssertionError(('UIA',result.returncode,result.stderr[:180]))
    return json.loads(result.stdout)

def view(app,invoke=None):
    return snapshot(app,invoke)['nodes']

class Client(Session):
    def __init__(self,src,run,args=()):
        super().__init__(src,run,args=args,trace=False)
        self.last=[]
    def item(self,key,index=0,timeout=8,where=None):
        def ready():
            items=view(self)
            self.last=items
            candidates=[i for i in items if (i['id']==key or i['id'].startswith(key+'.')) and i['enabled'] and not i['off'] and min(i['r'][2:])>0 and (not where or where(i))]
            if len(candidates)>index:return candidates[index]
        try:return wait(ready,timeout,'Expected visible UIA node '+str(key))
        except Exception:
            self.save_access('last',self.last)
            self.report('uia-missing',nodes=len(self.last),key=key)
            raise
    def save_access(self,name,items=None):
        if items is None:items=view(self)
        (self.folder/(name+'.uia.json')).write_text(json.dumps(items,ensure_ascii=False,indent=1),encoding='utf8')
        return items
    def by_name(self,name,timeout=8,index=0):
        return self.item('zhi',index,timeout,lambda v:v['name'].strip().startswith(name))
    def point_for(self,node):
        x,y,w,h=node['r']
        scale=u.GetDpiForWindow(self.hwnd)/96
        assert self.owns(self.hwnd)
        size=W.RECT()
        assert u.GetClientRect(self.hwnd,C.byref(size))
        assert 0<=x+w/2<size.right and 0<=y+h/2<size.bottom,node
        return ((x+w/2)/scale,(y+h/2)/scale)
    def operate(self,item,pause=.21,button='left'):
        item=self.item(item) if isinstance(item,str) else item
        pt=self.point_for(item)
        self.click_at(*pt,button=button,pause=pause)
        self.report('control',key=item['id'],at=pt,button=button)
    def invoke_style(self):
        node=self.item('zhi.tool.Style.0')
        self.report('invoke',key=node['id'])
        view(self,node['id'])
        self.item('zhi.style.2')
    def clear(self):
        for i in range(8):
            items=view(self)
            close=next((v for v in items if v['id'].startswith('zhi.dismiss.2.')),None)
            if not close:return
            self.key('escape')
        raise RuntimeError('modal did not close')
    def no_dialog(self):
        return wait(lambda:not any(v['id'].startswith('zhi.dismiss.2.') for v in view(self)))
    def evidence(self):
        return {name:hashlib.file_digest((self.src/name).open('rb'),'sha256').hexdigest() for name in ['zhi5.exe','zhi5.dll','zhi_ui.dll','libcef.dll','zhi-bridge.exe','mihomo.exe'] if (self.src/name).is_file()}

def exercise(app):
    app.resize(1440,820)
    app.item('zhi.workspace-new')
    items=app.save_access('01-home')
    assert all(node['name'].strip() for node in items)
    assert len(set(node['id'] for node in items))==len(items)
    assert len([node for node in items if node['id'].startswith('zhi.link.')])==54
    for k in ('zhi.field.home','zhi.field.address','zhi.field.search','zhi.workspace.1','zhi.tab-new','zhi.tool.Proxy.0','zhi.tool.Style.0'):
        app.item(k)
    app.report('tree',nodes=len(items),program=app.evidence())
    app.shot('01-home')
    app.invoke_style()
    app.save_access('02-style')
    app.shot('02-style')
    app.key('tab')
    focused=app.save_access('03-tab')
    app.report('uia-focus',items=[i['id'] for i in focused if i['focus']])
    app.key('escape')
    app.no_dialog()
    app.operate('zhi.workspace-new')
    name=app.item('zhi.field.name')
    app.type('中文 AbC 123 日本語')
    app.shot('04-mixed')
    app.key('enter')
    app.item('zhi.workspace',where=lambda i:'日本語' in i['name'])
    app.shot('05-workspace')
    app.operate('zhi.workspace.1')
    app.operate('zhi.tool.Proxy.0')
    app.item('zhi.field.network-0')
    app.save_access('06-proxy')
    app.shot('06-proxy')
    app.key('escape')
    app.no_dialog()

def main():
    ap=argparse.ArgumentParser()
    ap.add_argument('--src',type=Path,required=True)
    ap.add_argument('--run',type=Path,required=True)
    args=ap.parse_args()
    with Client(args.src,args.run) as app:
        exercise(app)
if __name__=='__main__':main()
