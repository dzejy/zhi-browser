"""Two live views with independent cookies, forms and proxy decisions."""
from flows import *

def ready(app):
    return app.state(lambda s:s['doc']>0 and not s['loading'] and not s['popup'] and s['web'],13)

def line_switch(app,sites,owner):
    origin,bravo,charlie=sites
    ws=owner['ws'];env=owner['env'];tab=owner['active']
    app.click(f'Space({ws})',0)
    app.state(lambda s:s['active']==tab)
    q=lambda path:sum(e['path']==path for e in origin.events)
    prior=q('/first')
    tool(app,'Proxy')
    app.click(f'ChangeRoute({env}, pause)',2)
    app.state(lambda s:not s['route'] and not s['web'])
    app.clear_layers()
    app.shot('05-paused')
    app.click('Tool(Reload)',0)
    app.state(lambda s:not s['web'])
    assert q('/first')==prior
    assert not any(r['path']=='/first' and r['account']=='who=BRAVO' for r in origin.events)
    tool(app,'Proxy')
    app.click('Net(To(Manual))',2)
    app.click('Focus(Line)',2)
    app.type(charlie.proxy)
    app.click(f'ApplyRoute({env})',2)
    app.state(lambda s:s['route'])
    app.clear_layers()
    app.click('Tool(Reload)',0)
    wait(lambda:charlie.count('owner:BRAVO')>0,10)
    ready(app)
    assert any(r['path']=='/first' and r['account']=='who=BRAVO' for r in charlie.events)
    app.shot('06-rerouted')
    charlie.off=True
    app.click('Tool(Reload)',0)
    app.state(lambda s:bool(s['error']),16)
    app.shot('07-offline')
    assert q('/first')==prior
    charlie.off=False
    tool(app,'Proxy')
    app.click('Focus(Net(0))',2)
    app.type(str(bravo.proxy.split(':')[-1]))
    app.click(f'ChangeRoute({env}, local)',2)
    app.state(lambda s:s['route'])
    app.clear_layers()
    app.click(f'Retry({tab})',0)
    wait(lambda:bravo.count('owner:BRAVO')>=2,10)
    ready(app)
    app.shot('08-recovered')
    app.report('line-pass',workspace=ws,environment=env,no_direct_fallback=True,account='BRAVO')

def run(app,sites,small):
    origin,bravo,charlie=sites
    app.resize(1440,820)
    snapshots=[]
    for i,site in enumerate(sites):
        if i:
            app.click("Show(Create)");app.type("身份"+str(i+1))
            app.click("Focus(Line)",2);app.type(site.proxy);app.click("Create")
            app.state(lambda s:s['ws']!=snapshots[-1]['ws'] and not s['popup'])
            open_url(app,origin.url+'/first')
        row=ready(app)
        snapshots.append(row)
        wait(lambda:site.count("owner:"+site.zone),6)
        assert all(r['account']=='who='+site.zone for r in site.events if r['q'].startswith('owner:'))
        assert site.events[0]['account']==''
    assert len({r['env'] for r in snapshots})==3
    if not small:line_switch(app,sites,snapshots[1])
    app.click('Space(1)');app.state(lambda s:s['env']==1)
    tool(app,'Split')
    ids=[row['active'] for row in snapshots[:2]]
    app.click(f'SplitToggle({ids[1]})')
    pair=wait(lambda:visible(app,'Pair([',2))
    app.click(pair)
    s=app.state(lambda s:len(s['web'])==2)
    assert {p[0] for p in s['web']}==set(ids)
    original={p[0]:p[3] for p in s['page_states'] if p[0] in ids}
    app.shot('10-pair')
    def web_type(i,suffix,expected):
        tab=ids[i]
        child=app.web_click(tab,212,342)
        wait(lambda:sites[i].count('click:ordinary'),6)
        app.web_type(child,suffix)
        wait(lambda:sites[i].count('value:'+expected),5,'first input must belong to '+sites[i].zone)
        app.state(lambda s:s['active']==tab)
        app.report('typed',tab=tab,who=sites[i].zone,value=expected)
    web_type(0,"甲","甲")
    web_type(1,"乙","乙")
    app.shot('11-input')
    tool(app,'Style');app.click('Pick(Style)',2);app.clear_layers()
    app.state(lambda s:s['style']=='Elegant' and len(s['web'])==2)
    app.shot('12-elegant')
    web_type(0,"一","甲一")
    web_type(1,"二","乙二")
    app.resize(600,820)
    compact=app.state(lambda s:len(s['web'])==1)
    assert compact['active']==ids[1]
    app.shot('13-compact')
    app.click('Choose('+str(ids[0])+')',0)
    app.state(lambda s:s['active']==ids[0] and len(s['web'])==1)
    web_type(0,"三","甲一三")
    app.resize(1280,820)
    stable=app.state(lambda s:len(s['web'])==2)
    assert {p[0]:p[3] for p in stable['page_states'] if p[0] in ids}==original
    assert not bravo.count('value:甲') and not origin.count('value:乙')
    app.shot('14-restored')
    app.click('Unpair',0,0)
    app.state(lambda s:len(s['web'])==1)
    app.report('continuity',docs=original,restored=True)
    app.click('Exit',0)
    app.click('Accept(Exit)',2)
    assert app.proc.wait(10)==0

def main():
    p=argparse.ArgumentParser();p.add_argument('--run',type=Path);p.add_argument('--src',type=Path,default=TMP/'dev')
    p.add_argument('--osr',action='store_true')
    p.add_argument('--flow',choices=['full','views'],default='full')
    a=p.parse_args()
    with ExitStack() as ctx:
        origin=ctx.enter_context(Site('ALPHA'))
        sites=[origin]+[ctx.enter_context(Site(label,origin.server_port)) for label in ('BRAVO','CHARLIE')]
        with Session(a.src,a.run,a.osr,args=[origin.url+'/first']) as app:
            try:run(app,sites,a.flow=='views')
            finally:record_site(app,sites)
if __name__=='__main__':main()
