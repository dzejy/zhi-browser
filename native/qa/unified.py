"""One unmodified installation, disposable profiles, GPUI UIA actions, WGC, loopback only."""
from pathlib import Path
from installed import tool,view,saved,wait,find,has,Site,scale
from fixture import Seed,add_tabs,record
from gallery import stamp,save
import time,argparse,traceback

def row(app,needle,click=True,which=0):
    for _ in range(15):
        items=view(app)
        hits=[n for n in items if n['id'].startswith('zhi.action.2.') and n['enabled'] and not n['off'] and needle in n['name'] and n['r'][3]>=24]
        if len(hits)>which:
            if click:app.operate(hits[which])
            return hits[which]
        close=find(items,'zhi.dismiss.2')
        if not close:break
        x,y=app.point_for(close)
        app.wheel(x-75,y+90,-2,pause=.25)
    app.save_access('missing')
    raise AssertionError(('row',needle,which))

def exercise(seed,style,case,site):
    def edit(s):
        s['prefs']['style']=style
        add_tabs(s,[site.url+'/first?i='+str(i) for i in range(4)])
        for i,t in enumerate(s['tabs']):
            t['label']='样本甲乙丙丁'[2+i]+'资料'
            if case=='folders':
                t.update(tier='Pinned',folder=['项目/设计','项目/开发','日志','其他'][i],start=t['url'])
            elif case=='apps' and i==0:
                t.update(tier='Favorite',start=t['url'])
            elif case=='sources':
                if i in (0,2): t['label']='同一标题'
                else:t['source']=i
    app=seed.prepare(style+'-'+case,edit)
    with app:
        try:
            app.resize(1400,950)
            app.item('zhi.tab.1.0')
            if case=='grid':
                for ids,action in [([1],"左右对照"),([2,3],"四格 · 横向")]:
                    tool(app,'Split')
                    for ix in ids:row(app,'甲乙丙丁'[ix]+'资料')
                    row(app,action)
                    app.no_dialog()
                    saved(app,lambda d:len(d['workspaces'][0]['split'])==ids[-1]+1,'add pages')
                time.sleep(1)
                def surfaces():
                    children=[app.child_at(x,y)[0] for y in (320,749) for x in (325,1050)]
                    return children if len(set(children))==4 and all(children) else None
                wait(surfaces,8,'four distinct browser children')
                app.shot('01-four')
                app.resize(600,800)
                app.shot('02-narrow')
                app.resize(1400,950)
                wait(surfaces,8,'restored four children')
                app.shot('03-back')
            elif case=='probe':
                tool(app,'Filter')
                row(app,'编辑与导入规则')
                app.operate('zhi.field.site-0')
                app.type('||sample.invalid^')
                app.operate('zhi.field.site-9')
                app.type('cdn.sample.invalid')
                row(app,'试算一次，不联网')
                app.shot('01-trial')
                app.save_access('trial')
                app.clear()
            elif case=='apps':
                tab=app.item('zhi.tab.1.0')
                x,y=app.point_for(tab); k=scale(app)
                app.msg(512,0,round(x*k)|(round(y*k)<<16))
                app.by_name('切到应用',timeout=5)
                app.shot('01-preview')
                app.key('escape');app.no_dialog()
                assert saved(app,lambda d:len(d['tabs'])==4,'hover')['workspaces'][0]['active']==1
            elif case=='sources':
                tool(app,'Tabs')
                row(app,'来源 1 · 同一标题',False)
                row(app,'来源 3 · 同一标题',False)
                row(app,'乙资料',False)
                app.shot('01-distinct')
                row(app,'来源 1 · 同一标题')
                assert not any('乙资料' in v['name'] and v['id'].startswith('zhi.action.2.') for v in view(app))
                row(app,'丁资料',False)
                app.shot('02-folded')
                app.clear()
            else:
                tool(app,'Tabs')
                row(app,'项目',False)
                app.shot('01-folders')
                row(app,'项目')
                assert not any('甲资料' in v['name'] and v['id'].startswith('zhi.action.2.') for v in view(app))
                app.operate('zhi.field.query')
                app.type('设计')
                row(app,'甲资料',False)
                row(app,'保存搜索为动态文件夹')
                saved(app,lambda s:s['workspaces'][0].get('smart')==['设计'],'saved search')
                app.shot('02-smart')
                row(app,'项目')
                row(app,'管理文件夹与子页',which=2)
                app.operate('zhi.field.folder')
                app.key('end');app.type('组')
                row(app,'保存修改')
                saved(app,lambda s:len([t for t in s['tabs'] if t['folder'].startswith('项目组/')])==2,'atomic rename')
                app.clear()
                tool(app,'Tabs')
                app.shot('03-renamed')
                app.clear()
        except Exception:
            app.save_access('failed')
            raise
    state=record(app.root/'library.sqlite3')
    assert len(state['tabs'])==4
    if case=='folders':
        assert state['workspaces'][0]['smart']==['设计']
        assert set(t['folder'] for t in state['tabs'])=={'项目组/设计','项目组/开发','日志','其他'}
    if case=='probe':assert 'sample.invalid' not in str(state)
    if case=='grid':assert state['workspaces'][0]['split']==[1,2,3,4]
    return app.proc.returncode==0

if __name__=='__main__':
    ap=argparse.ArgumentParser()
    ap.add_argument('--src',type=Path,required=True)
    ap.add_argument('--run',type=Path,required=True)
    ap.add_argument('--cases',nargs='+',default=['sources','folders','apps','grid','probe'])
    a=ap.parse_args()
    seed=Seed(a.src,a.run)
    result=dict(start=stamp(),build=seed.build,items=[])
    for case in a.cases:
        for style in ['Lumen','Elegant']:
            item=dict(case=case,style=style,passed=False)
            result['items'].append(item)
            try:
                with Site('ALPHA') as site:item['passed']=exercise(seed,style,case,site)
            except Exception:
                item['error']=traceback.format_exc()
            print(case,style,item['passed'],item.get('error','')[-320:],flush=True)
            result['end']=stamp()
            save(a.run/'report.json',result)
    assert all(i['passed'] for i in result['items'])
