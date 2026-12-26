"""T07 / T43 / T49. Fixed editor clauses via GPUI on the QA build.
WM_IME_STARTCOMPOSITION tests the Windows candidate/caret handshake.
No SendInput, changes to OS keyboard state, clipboard or other applications.
The composition itself is synthetic; the separate ime.py test uses a real IME.
"""
from ime import *
import hashlib
from fixture import add_tabs
def step(app,i,field,style,row):
    def fn(n):
        vk=111+n
        sc=u.MapVirtualKeyW(vk,0)
        app.msg(256,vk,1|(sc<<16));app.msg(257,vk,0xc0000001|(sc<<16))
        time.sleep(.14)
    s=app.state(lambda s:s['focus'].startswith('Some('+field))
    name=s['focus']
    anchor=[s[k] for k in ('active','tabs','doc','ws','env','busy_tasks','focus','top')]
    area=next((h[2] for h in s['hits'] if h[1]=='Focus('+name[5:]),None)
    row.update(field=name,area=area,anchor=anchor)
    def probe(label,expected=lambda m:True):
        def check(s):
            m=s['ime']
            return m and m['live'] and expected(m)
        state=app.state(check,timeout=4)
        after=[state[k] for k in ('active','tabs','doc','ws','env','busy_tasks','focus','top')]
        assert anchor==after,(label,anchor,after)
        m=state['ime']
        row[label]=m
        return m
    fn(13)
    prior=probe('prior')
    assert not prior['composing']
    full=prior['live'][1]
    assert prior['live'][2:4]==[0,full]
    fn(14)
    marked=probe('marked',lambda m:m['composing'])
    assert marked['chars']==prior['chars'] and marked['live'][0:4]==[3,3,3,3]
    fn(15)
    updated=probe('changed',lambda m:m['live'][1]==7)
    assert updated['chars']==prior['chars'] and updated['live'][2:4]==[3,3]
    app.msg(0x10d)
    time.sleep(.2)
    # Schedule another draw with a real pointer message addressed to this HWND.
    app.msg(512,0,16|(16<<16))
    time.sleep(.19)
    here=probe('geometry')
    pos=here.get('candidate_position')
    if area and pos:
        x,y,w,h=area
        a,b=[v/s['scale'] for v in pos]
        row['near']=x-3<=a<=x+w+3 and y-3<=b<=y+h+3
    app.shot(f'{i:02}-{field}-composing')
    app.key('escape');app.key('enter');fn(20);fn(20);fn(18)
    after=probe('guard')
    assert after['composing'] and after['live']==updated['live'] and after['chars']==prior['chars']
    fn(17)
    cancelled=probe('cancelled',lambda m:not m['composing'])
    assert prior['live']==cancelled['live'] and prior['chars']==cancelled['chars']
    fn(14);fn(15);fn(16)
    confirmed=probe('confirmed',lambda m:not m['composing'] and m['han']==2)
    assert confirmed['chars']==3 and confirmed['live'][:4]==[3,4,4,4]
    app.shot(f'{i:02}-{field}-confirmed')
    fn(18)
    undo=probe('undo',lambda m:m['live'][1]==full)
    assert prior['live'][:5]==undo['live'][:5]
    fn(19)
    redo=probe('redo',lambda m:m['live'][1]==4)
    assert redo['live']==confirmed['live']
    fn(18)
    probe('restored',lambda m:m['live'][1]==full)
    row['pass']=True
    print(f'PASS {style} {field} native candidate position in field: {row.get("near")}',flush=True)
def address_selection(app):
    """Exercise native editor selections without depending on foreground UIA focus."""
    def blur():
        app.click('Focus(Search)',0)
        return app.state(lambda s:s['focus']=='Some(Search)')
    def sample(expected):
        def ready(s):
            live=(s['ime'] or {}).get('live')
            return s['focus']=='Some(Address)' and live and expected(*live[1:4])
        return app.state(ready,timeout=5)['ime']['live'][1:4]
    before=blur()
    initial=before['address_copies'][0]
    def copied(delta, length):
        actual=app.state()['address_copies']
        assert actual==[initial+delta,length],(actual,delta,length)
    x,y,w,h=next(r for _,a,r,d in before['hits'] if a=='Focus(Address)' and d==0)
    mid=y+h/2
    app.click('Focus(Address)',0)
    first=sample(lambda length,a,b:length>0 and a==0 and b==length)
    copied(1,first[0])
    # Change the point so this is a fresh click, not a double click.
    app.click_at(x+36,mid)
    second=sample(lambda length,a,b:0<a==b<length)
    copied(1,first[0])
    blur()
    app.drag((x+18,mid),(x+min(86,w-16),mid))
    drag=sample(lambda length,a,b:0<b-a<length)
    assert first[0]==second[0]==drag[0]
    copied(1,first[0])
    blur()
    app.click_at(x+w-3,mid)
    assert sample(lambda length,a,b:a==0 and b==length)==first
    copied(2,first[0])
    blur()
    app.drag((x+48,mid),(x+50,mid+1),steps=2)
    assert sample(lambda length,a,b:a==0 and b==length)==first
    copied(3,first[0])
    app.type('草稿abc')
    sample(lambda length,a,b:length==5 and a==b==5)
    blur()
    app.click_at(x+78,mid)
    sample(lambda length,a,b:length==5 and a==0 and b==length)
    copied(3,first[0])
    app.report('address-selection',first=first,second=second,drag=drag,
               copy_intents=3, draft_copies=0, clipboard='isolated sink')

def run(app,style,rows,site):
    app.resize(1440,872)
    app.state(lambda s:s['doc']>0 and not s['loading'] and s['web'],15)
    def trial(name):
        rows.append(dict(style=style,kind=name))
        step(app,len(rows),name,style,rows[-1])
    app.click('Show(Create)')
    trial('Name')
    app.clear_layers()
    address_selection(app)
    trial('Address')
    app.key('escape')
    for toolname,field in [('Note','Memo'),('Ai','Question'),('Find','Find')]:
        tool(app,toolname)
        if not app.state()['focus'].startswith('Some('+field):
            label=wait(lambda:visible(app,'Focus('+field),6,'field '+field)
            app.click(label)
        trial(field)
        app.clear_layers()
    assert site.count('owner:')==1 and site.count('click:')==0
    app.click('NewTab')
    app.state(lambda s:s['focus']=='Some(Address)' and not s['web'])
    app.click('Focus(Home)');trial('Home')
def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--only')
    a=p.parse_args()
    seed=Seed(a.src,a.run)
    data=dict(build=seed.build,start=stamp(),driver=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),rows=[],
        mode='GPUI simulated clauses; WM_IME_STARTCOMPOSITION and ImmGetCandidateWindow native only')
    try:
        for style in ([a.only] if a.only else ('Lumen','Elegant')):
            with Site('ALPHA') as site:
                def setup(d):
                    d['prefs'].update(style=style,system=False)
                    add_tabs(d,[site.url+'/first'])
                app=seed.prepare(style,setup,args=['--qa-ime','--qa-clauses'])
                app.trace=True
                with app:run(app,style,data['rows'],site)
                save(a.run/'report.json',data)
    except Exception:
        data['error']=traceback.format_exc()
        raise
    finally:
        data['end']=stamp()
        save(a.run/'report.json',data)
if __name__=='__main__':main()
