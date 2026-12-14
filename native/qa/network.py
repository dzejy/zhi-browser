"""Controlled proxy services. Each HTTP server can answer one synthetic authority only."""
from flows import *
import hashlib

def route(row,env):
    return next(v for v in row['network']['routes'] if v['id']==env)

def edit(app,key,value):
    app.panel_click('Focus('+key+')')
    app.type(value)

def servers(args):
    with ExitStack() as stack:
        site=stack.enter_context(Site('ALPHA'))
        b=stack.enter_context(Site('BRAVO',site.server_port))
        c=stack.enter_context(Site('CHARLIE',site.server_port))
        for endpoint in (b,c):
            endpoint.tunnel=True
            endpoint.tunnels=0
        def feed(members):
            entries=', '.join(json.dumps(x.zone) for x in members)
            content='proxies:\n'+''.join('  - {name: %s, type: http, server: 127.0.0.1, port: %d}\n'%(r.zone,r.server_port) for r in members)
            content+='proxy-groups:\n  - {name: checks, type: select, proxies: ['+entries+']}\n'
            for server in site,b,c:
                server.files={'/feed':(content.encode(),'application/yaml'),'/ip':(b'192.0.2.34','text/plain'),'/ok':(b'ok','text/plain')}
        feed([b,c])
        sentinel='QA_ONLY_PRIVATE_SOURCE_VALUE_757841'
        with Session(args.src,args.run) as app:
            app.resize(1440,886)
            if args.elegant:
                tool(app,'Style');app.click("Pick(Style)");app.clear_layers()
            opening=app.state()
            assert not opening['route'] and opening['resources']['routes']==0,opening['resources']
            tool(app,'Proxy')
            app.state(lambda s:s['route'])
            app.panel_click('Net(To(Sources))')
            edit(app,'Net(1)','内部验证')
            edit(app,'Subscription',site.url+'/feed?key='+sentinel)
            app.panel_click('Net(Import(false))')
            app.state(lambda s:s['network']['sources']==1 and s['network']['nodes']==2,25)
            app.shot('01-import')
            app.clear_layers()
            ids={};pids=[]
            for i,s in enumerate([b,c]):
                if i:
                    app.click('Show(Create)');app.type('分站乙');app.click('Create');app.state(lambda s:s['ws']!=1)
                before=app.state();env=before['env'];ws=before['ws']
                ids[ws]=env
                tool(app,'Proxy')
                app.state(lambda s:s['route'])
                app.click('Net(Filter(2))',2)
                app.state(lambda s:len([v for v in s['hits'] if v[1].startswith('Net(Pick(Node(')])==2)
                nodes=[v[1] for v in app.state()['hits'] if v[1].startswith('Net(Pick(Node(')]
                app.click(nodes[i],2)
                after=app.state(lambda q:route(q,env)['pid'] and route(q,env)['ready'],22)
                pid=route(after,env)['pid']
                owned=psutil.Process(pid)
                assert owned.ppid()==app.proc.pid and Path(owned.exe()).samefile(app.src/'mihomo.exe')
                assert owned.cmdline()[-2:]==['-f','-']
                assert sentinel not in ' '.join(owned.cmdline())
                assert pid not in pids
                pids.append(pid)
                app.shot(f'02-{i}-line')
                app.clear_layers()
                try:row=open_url(app,site.url+'/first')
                finally:app.report('wire',proxies=[[v.zone,v.tunnels,v.blocked,len(v.events)] for v in (b,c)])
                wait(lambda:s.count('owner:'+s.zone)>0)
                assert next(e for e in s.events if e['path']=='/first')['account']==''
                app.report('active',ws=ws,env=env,pid=pid,tab=row['active'],doc=row['doc'],rss=owned.memory_info().rss)
            assert not [v for v in site.events if v['path']=='/first']
            app.shot('03-live')
            for path in [app.root/'library.sqlite3',app.root/'local-sealed.sqlite3',app.root/'qa-window-1.json']:
                assert sentinel.encode() not in path.read_bytes()
            assert not list((app.root/'Network').rglob('*.yaml'))
            # Fault injection is limited to the child just proved to be the
            # actual fixture service under this session's browser process.
            ws1,ws2=ids
            env1,env2=ids.values()
            app.click(f'Space({ws1})')
            app.state(lambda s:s['env']==env1)
            child=psutil.Process(pids[0])
            assert child.ppid()==app.proc.pid and Path(child.exe()).samefile(app.src/'mihomo.exe')
            child.kill()
            child.wait(5)
            failed=app.state(lambda s:route(s,env1)['fault'] and not s['web'],9)
            assert route(failed,env2)['pid']==pids[1] and route(failed,env2)['ready']
            app.shot('04-protected')
            app.click(f'Space({ws2})')
            app.click('Tool(Reload)',0)
            wait(lambda:c.count('owner:CHARLIE')>1)
            app.click(f'Space({ws1})')
            app.click(f'Net(Retry({env1}))',0)
            restarted=app.state(lambda s:route(s,env1)['ready'] and s['web'],20)
            assert route(restarted,env1)['pid']!=pids[0]
            app.click('Tool(Reload)',0);wait(lambda:b.count('owner:BRAVO')>1)
            app.shot('05-recovered')
            app.click(f'Space({ws2})')
            tool(app,'Proxy')
            app.panel_click('Net(To(Settings))')
            app.panel_click('Net(To(Sources))')
            source=visible(app,'Net(To(Source(')
            assert source
            key=re.search(r'Source\((\d+)\)',source)[1]
            app.panel_click(source)
            feed([c])
            app.panel_click(f'Net(Refresh({key}))')
            changed=app.state(lambda s:s['network']['nodes']==1 and route(s,env1)['fault'] and route(s,env2)['ready'],32)
            assert not route(changed,env1)['ready']
            app.shot('06-node-removed')
            for _ in range(2):app.panel_click(f'Net(Rollback({key}))')
            back=app.state(lambda s:s['network']['nodes']==2 and route(s,env1)['ready'] and route(s,env2)['ready'],28)
            app.shot('07-rollback')
            assert not [v for v in site.events if v['path']=='/first']
            app.report('isolated',before=pids,restored=back['network'],no_direct=True)
            app.clear_layers()
            record_site(app,[site,b,c])
        with Session(args.src,args.run) as app:
            app.state(lambda s:s['route'] and s['network']['sources']==1,25)
            app.click(f'Space({ws1})')
            verified=app.state(lambda s:s['env']==env1 and s['route'] and s['web'] and not s['loading'],20)
            assert route(verified,env1)['pid'] and route(verified,env2)['pid']
            wait(lambda:b.count('owner:BRAVO')>=3)
            assert not [v for v in site.events if v['path']=='/first']
            app.shot('08-restart')
            app.report('restored',routes=verified['network'])
            record_site(app,[site,b,c])

if __name__=='__main__':
    ap=argparse.ArgumentParser()
    ap.add_argument('--src',type=Path,required=True)
    ap.add_argument('--run',type=Path,required=True)
    ap.add_argument('--elegant',action='store_true')
    servers(ap.parse_args())
