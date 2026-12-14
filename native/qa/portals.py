"""T47 transfers the same GPUI editor between two real native windows."""
from research import *

def check(app,expected,source,field,length):
    def ok(s):
        p=s.get('panel')
        return p and p['state']==expected and p['target']==source and any(f.startswith(field) and n==length for f,n in s['draft_lengths'])
    row=app.state(ok,8)
    app.report('surface',host=row['window'],mode=expected,source=source,editor=field,characters=length,scroll=row['panel']['scroll'])
    return row

def move(app,name,i,start,source,field,suffix):
    tool(app,name)
    if name=='Downloads':app.click('Transfer(Page(Downloads(List)))',2)
    focus='Focus('+field+')'
    if not app.state()['focus'].startswith('Some('+field):
        hit=wait(lambda:visible(app,'Focus('+field,2),4)
        app.click(hit,2)
    app.type(start)
    before=check(app,'Near',source,field,len(start))
    app.shot(f'{i}-1-{name}-near')
    app.click('Panel(Hold)',2)
    held=check(app,'Held',source,field,len(start))
    assert held['web']==before['web'] and not held['popup']
    app.click('Dock(Right)',1)
    docked=check(app,'Side',source,field,len(start))
    assert docked['web'][0][1][2]<before['web'][0][1][2]
    app.shot(f'{i}-2-{name}-dock')
    app.click('Float',1)
    parent=app.state(lambda s:not s['panel'] and s['web']==before['web'])
    assert not any(f.startswith(field) for f,n in parent['draft_lengths'])
    row=app.switch_window(i)
    assert row['form']=='Panel' and row['web']==[] and row['owner_window']==1
    check(app,'Child',source,field,len(start))
    focus=wait(lambda:visible(app,'Focus('+field,2))
    if not app.state()['focus'].startswith('Some('+field):app.click(focus,2)
    app.key('end');app.type(suffix)
    check(app,'Child',source,field,len(start+suffix))
    app.shot(f'{i}-3-{name}-window')
    app.switch_window(1);tool(app,name)
    assert not app.state()['panel']
    app.switch_window(i)
    app.click('Panel(Merge)',2)
    app.switch_window(1)
    check(app,'Side',source,field,len(start+suffix))
    app.click('Undock',1)
    result=check(app,'Near',source,field,len(start+suffix))
    assert result['web']==before['web']
    app.shot(f'{i}-4-{name}-merge')
    if name=='Note':
        app.click('SaveNote',2)
        stmt='SELECT workspace,environment,tab,document FROM records WHERE kind=3 and body=?'
        records=wait(lambda:sql(app,stmt,start+suffix),8)
        assert records==[tuple(source)]
    app.clear_layers()
    saved=wait(lambda:state_json(app),5)
    assert not saved['prefs']['layouts'][saved['prefs']['layout']].get('docks',{}).get(name) or wait(lambda:not state_json(app)['prefs']['layouts'][saved['prefs']['layout']].get('docks',{}).get(name),4)

def main():
    cli=argparse.ArgumentParser()
    cli.add_argument('--run',type=Path,required=True)
    cli.add_argument('--src',type=Path,default=TMP/'dev')
    cli.add_argument('--osr',action='store_true')
    cli.add_argument('--style',default='Lumen')
    cli.add_argument('--flow',default='portals')
    a=cli.parse_args()
    with Site('ALPHA') as site,Session(a.src,a.run,a.osr,args=[site.url+'/first']) as app:
        app.resize(1480,915);top_change(app,a.style)
        s=tab_ready(app);src=[s['ws'],s['env'],s['active'],s['doc']]
        try:
            move(app,'Note',2,'以同一份笔记',src,'Memo(','继续编辑。')
            move(app,'Ai',3,'不发送的原稿',src,'Question','，另一处续写。')
            move(app,'Downloads',4,'雪山',src,'Transfer(4)','-档案')
            assert site.count('click')==0 and site.count('owner:')==1
        finally:record_site(app,[site])
if __name__=='__main__':main()
