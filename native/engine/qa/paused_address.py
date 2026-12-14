"""T03. An unavailable route must reject navigation without a stuck spinner.
Only the controlled test browser sees messages. Restored traffic goes to a
loopback listener that rejects every other authority and never forwards.
"""
from pathlib import Path
import argparse
import sys
import time

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT/'native/qa'))
from lifetime import Check, Site, tool, wait


def address(app,url):
    app.click('Focus(Address)',0)
    app.state(lambda s:s['focus']=='Some(Address)')
    # Simulate replacing the current text without shortcuts or a clipboard.
    # A click can put the caret in the middle instead of selecting all.
    app.key('end')
    for _ in range(48):
        app.key('back',.008)
    app.type(url)
    app.key('enter')


def check(app,site,proxy):
    app.resize(1390,846)
    app.ready(True)
    initial=app.state()
    env=initial['env']
    original=initial['active']
    tool(app,'Proxy')
    app.click(f'ChangeRoute({env}, pause)',2)
    app.state(lambda s:not s['route'] and not s['web'])
    app.clear_layers()
    address(app,site.url+'/requested')
    time.sleep(1)
    blocked=app.state()
    app.report('blocked',loading=blocked['loading'],route=blocked['route'],origin=original,
               active=blocked['active'],tabs=blocked['tabs'])
    app.shot('01-rejected')
    assert not blocked['route']
    assert not any(e['path']=='/requested' for e in site.events)
    app.clear_layers()
    tool(app,'Proxy')
    app.click('Net(To(Manual))',2)
    app.click('Focus(Line)',2)
    app.type(proxy.proxy)
    app.click(f'ApplyRoute({env})',2)
    app.state(lambda s:s['route'])
    app.clear_layers()
    time.sleep(1)
    online=app.state()
    app.shot('02-recovered')
    app.report('recovered',loading=online['loading'],active=online['active'],tabs=online['tabs'],
               attempted=sum(e['path']=='/requested' for e in proxy.events))
    address(app,site.url+'/retry')
    wait(lambda:any(e['path']=='/retry' for e in proxy.events))
    final=app.state(lambda s:s['route'] and not s['loading'] and s['web'])
    app.shot('03-user-retry')
    app.report('user-retry',active=final['active'],attempts=sum(e['path']=='/retry' for e in proxy.events))
    assert not any(e['path'] in ('/retry','/requested') for e in site.events)
    assert not any(e['path']=='/requested' for e in proxy.events)
    assert not blocked['loading'] and not online['loading']


def main():
    cli=argparse.ArgumentParser()
    cli.add_argument('--src',type=Path,required=True)
    cli.add_argument('--run',type=Path,required=True)
    args=cli.parse_args()
    assert not args.run.exists() and args.run.resolve().is_relative_to((ROOT/'tmp/v5').resolve())
    with Site('ALPHA') as site, Site('BRAVO',site.server_port) as proxy:
        with Check(args.src,args.run,args=[site.url+'/original']) as app:
            check(app,site,proxy)
        assert not proxy.blocked and not site.blocked


if __name__=='__main__':
    main()
