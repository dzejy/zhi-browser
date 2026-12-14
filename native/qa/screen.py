"""GPUI and CEF under a disposable identity. The fixture has distinct bands
and a tall final seam marker. No clipboard or desktop reading is necessary."""
from research import *
import hashlib
from PIL import Image

def inspect(app,field=True,**want):
    def match(s):
        v=s.get("studio")
        return v and not v["busy"] and (not field or s["top"]=="截图标注") and all(v[k]==value for k,value in want.items())
    return app.state(match,20)["studio"]

def click(app,key,d=2):
    app.click("Screen("+key+")",d)
def box(app):
    return next(row[2] for row in app.state()['hits'] if row[1]=='Screen(Picture)')
def drag(app,start,end):
    x,y,w,h=box(app)
    app.drag((x+w*start[0],y+h*start[1]),(x+w*end[0],y+h*end[1]))
def cleanup(app):
    app.clear_layers();tool(app,'Screenshot');click(app,'New');click(app,'Discard')
    inspect(app,False,size=None)
def verify(app,site):
    before=tab_ready(app)
    prior=len(site.events)
    tool(app,'Screenshot');click(app,'Region')
    v=inspect(app,choosing=True);assert v['owner']==[before['active'],before['doc']]
    drag(app,(.18,.13),(.86,.74));app.shot('01-region')
    click(app,'Confirm')
    selected=inspect(app,choosing=False,edits=0)
    for actual,expected in zip(selected['size'],(.68,.61)):
        assert actual>0
    assert abs(selected['size'][0]/v['size'][0]-.68)<.015
    assert abs(selected['size'][1]/v['size'][1]-.61)<.015
    click(app,'Brush(Mask)')
    drag(app,(.14,.12),(.47,.39));inspect(app,edits=1)
    click(app,'Brush(Pixel)');drag(app,(.50,.5),(.80,.86));inspect(app,edits=2)
    click(app,'Undo');inspect(app,edits=1)
    click(app,'Redo');inspect(app,edits=2)
    app.shot('02-edits')
    click(app,'Preview');inspect(app,proof=True)
    app.shot('03-proof')
    assert not [e for e in site.events[prior:] if e['path'] not in ('/favicon.ico',)]
    target=app.root/'Screenshots'
    assert not target.exists()
    target.write_text('qa reserved','utf-8')
    click(app,'Save')
    inspect(app,error=True,saved=False,edits=2)
    assert target.read_text('utf-8')=='qa reserved'
    target.rename(app.folder/'screenshots-error-fixture.txt')
    click(app,'Save');inspect(app,error=False,saved=True)
    path,=target.glob('*.png')
    with Image.open(path) as image:
        assert image.size==tuple(selected['size'])
        assert image.getpixel((image.width//4,image.height//4))==(29,33,43,255)
        assert not image.info
    click(app,'Note')
    entry=inspect(app)['note']
    assert entry
    width,height,sha,encoded=sql(app,'SELECT width,height,sha256,encoded FROM screenshots WHERE record=?',entry)[0]
    assert [width,height]==selected['size']
    assert encoded==path.read_bytes()
    app.report('recover-note-mask',size=selected['size'],sha256=hashlib.sha256(encoded).hexdigest(),entry=entry)
    click(app,'Pin')
    s=app.switch_window(2);assert s["studio"]["pin"]
    assert s['studio']['size']==selected['size']
    app.shot('04-pin')
    click(app,'Zoom(1)',0);click(app,'Close',0);app.switch_window(1)
    click(app,'Agent')
    assert inspect(app,False)['selected']
    cleanup(app)
    app.clear_layers();assert not app.state()['studio']['selected']
    tool(app,'Screenshot');click(app,'Long')
    size=inspect(app,edits=0)['size'];assert size[1]>2400
    click(app,'Preview');inspect(app,proof=True)
    assert not visible(app,'Screen(Agent)')
    app.shot('05-long')
    click(app,'Save');inspect(app,saved=True)
    long,=[p for p in target.glob('*.png') if p!=path]
    with Image.open(long) as image:
        assert image.height==size[1]
        expected=[(23,79,119),(34,131,99),(205,74,54)]
        for sample,color in zip([.07,.48,.96],expected):
            assert image.convert('RGB').getpixel((image.width//2,int(image.height*sample)))==color
    after=app.state()
    assert after['scroll']==before['scroll'] and after['doc']==before['doc']
    assert site.count("click:")==0 and site.count("wheel")==0
    app.report('long-bands',size=size,scroll=after['scroll'],doc=after['doc'])
    cleanup(app);app.clear_layers()

def main():
    cli=argparse.ArgumentParser()
    cli.add_argument('--run',type=Path,required=True)
    cli.add_argument('--src',type=Path,default=TMP/'dev')
    cli.add_argument('--osr',action='store_true')
    cli.add_argument('--style',default='Lumen')
    cli.add_argument('--flow',default='screen')
    a=cli.parse_args()
    with Site('ALPHA') as site:
        html="""<!doctype html><meta charset=utf-8><title>截图 · 样本页</title>
        <style>body{margin:0;font:24px sans-serif;color:white}article{height:1000px}</style>
        <article style="background:#174f77">核对左页 · 昵称</article>
        <article style="background:#228363">第二段</article>
        <article style="background:#cd4a36">页尾</article>
        <script>for(const k of ["click","wheel"])addEventListener(k,()=>fetch('/event?q='+k+':web'))</script>"""
        site.files={'/article':(html.encode(),'text/html;charset=utf-8')}
        with Session(a.src,a.run,a.osr,args=[site.url+'/article']) as app:
            app.resize(1320,760);top_change(app,a.style)
            try:verify(app,site)
            finally:record_site(app,[site])
if __name__=='__main__':main()
