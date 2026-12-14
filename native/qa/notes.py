"""An entirely local T47 / T49 check for protected editing and review.
Input is addressed only to the test application's own window. No shortcuts
involving global keyboard state or the clipboard are required."""
from research import *

def choose(app,prefix):
    command=wait(lambda:visible(app,prefix,2),5,prefix)
    app.click(command,2)
def lengths(app):
    return sorted(n for f,n in app.state()['draft_lengths'] if n and f.startswith('Memo('))
def notes(app):
    return sql(app,'SELECT workspace,environment,tab,document,body FROM records WHERE kind=3 ORDER BY id')
def read(app):
    base=app.state()['web']
    tool(app,'Read')
    wait(lambda:visible(app,'Book(ReadMode(3))',2),8,'reader')
    app.click('Book(ReadMode(3))',2)
    wait(lambda:visible(app,'Book(Font(Size(1)))',2),6,'reading controls')
    app.panel_click('Book(Font(Size(1)))')
    app.panel_click('Book(Font(Tint(1)))')
    app.panel_click('Book(ReadMode(0))')
    app.click('OpenAll',2)
    app.state(lambda s:s.get('panel') and s['panel']['state']=='Page')
    def paragraph():
        areas=[r for _,a,r,d in app.state()['hits'] if a.startswith('Paragraph(') and d==2]
        return max(areas,key=lambda r:r[2]*r[3],default=None)
    x,y,w,h=wait(paragraph)
    app.drag((x+18,y+13),(x+w*.66,y+max(15,h-13)))
    row=app.state(lambda s:s.get('panel') and s['panel']['selection']>0)
    app.shot('01-reading-selection')
    app.report('retained-text',bytes=row['panel']['selection'])
    app.key('escape')
    app.state(lambda s:s.get('panel') and s['panel']['selection']==0)
    app.click('Panel(Back)',2)
    app.clear_layers()
    app.state(lambda s:s['web']==base and not s['popup'])

def write(app,left,right):
    current=tab_ready(app);tool(app,'Note')
    app.state(lambda s:s['focus'].startswith('Some(Memo('))
    app.type(left);app.key('enter');app.type(right)
    value=left+'\n'+right
    wait(lambda:len(value) in lengths(app))
    app.clear_layers()
    return tuple(current[k] for k in ('ws','env','active','doc'))+(value,)

def run(app,site):
    tab_ready(app)
    read(app)
    a=write(app,'这次阅读从第一条引文开始。','本条不发送到外部。')
    open_url(app,site.url+'/second')
    b=write(app,'第二条引文','跨页以后仍然能找到第一条。')
    assert a[2:4]!=b[2:4] and len(lengths(app))==2
    tool(app,'Note')
    app.panel_click('Show(Notes(Choose))')
    app.state(lambda s:s['top']=='未保存的笔记')
    choose(app,'Show(Notes(Edit(Memo(')
    app.state(lambda s:s['top']=='继续编辑草稿')
    app.shot('02-source-locked')
    app.clear_layers()
    app.msg(16)
    app.state(lambda s:s['top']=='退出前保存笔记')
    app.shot('03-review')
    choose(app,'Show(Notes(Discard(')
    app.state(lambda s:s['top']=='确认放弃临时内容')
    app.key('escape')
    assert len(lengths(app))==2 and notes(app)==[]
    db=lock(app)
    try:
        choose(app,'Draft(All(')
        time.sleep(1)
        assert len(lengths(app))==2 and not notes(app)
        app.shot('04-writer-busy')
        app.report('transaction-busy',count=2)
    finally:
        db.rollback();db.close()
    app.state(lambda s:s['top']=='退出前保存笔记')
    choose(app,'Draft(All(')
    app.proc.wait(timeout=14)
    assert app.proc.returncode==0 and sorted(notes(app))==sorted([a,b])
    app.report('committed-on-exit',count=2)
    assert site.count('click')==0

if __name__=='__main__':
    cli=argparse.ArgumentParser()
    cli.add_argument('--run',type=Path,required=True)
    cli.add_argument('--src',type=Path,default=TMP/'dev')
    cli.add_argument('--style',default='Lumen')
    cli.add_argument('--flow',default='notes')
    a=cli.parse_args()
    with Site('ALPHA') as site,Session(a.src,a.run,args=[site.url+'/first']) as app:
        app.resize(1440,930);top_change(app,a.style)
        try:run(app,site)
        finally:record_site(app,[site])
