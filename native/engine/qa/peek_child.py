"""T04 Observe the ownership of second links clicked inside Peek.
All pages and scripts here are synthetic and same-origin. No global input.
"""
from pathlib import Path
import argparse
import sys
import time

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT/'native/qa'))
from lifetime import Check, Site, state_json, tab_ready, wait, tool, sql

PAGE = """<!doctype html><meta charset="utf-8"><title>QA · 查阅页</title>
<style>body{font:18px "Microsoft YaHei";margin:0;color:#214160}
a{padding:10px 28px;display:block;line-height:40px;background:#d0e5fa}
p{margin:24px}</style><a href="%s" %s>%s</a>
<p>这是用于测试临时查阅与二次链接的本机合成页面。</p>
%s"""


def sample(target, kind, label, script=''):
    return ((PAGE % (target, kind, label, script)).encode(), 'text/html; charset=utf-8')


def test_click(app, tab):
    row = app.state(lambda s:s['lens'] and s['lens']['id']==tab and
                    any(p[0]==tab and p[8] for p in s['page_states']))
    assert row['layers'] == 0
    x,y,w,h = next(rect for t,rect in row['web'] if t==tab)
    assert w>100 and h>48
    child,px,py = app.child_at(x+90, y+30)
    assert child != app.hwnd
    app.report('web-link', tab=tab, hwnd=child)
    pos = (px&0xffff)|((py&0xffff)<<16)
    for msg,keys in ((512,0),(513,1),(514,0)):
        app.msg(msg, keys, pos, child)


def audit(app, site, auto):
    app.resize(1370, 860)
    app.ready(True)
    original = tab_ready(app)
    tool(app, 'Windows')
    app.nav('SpaceOp(OpenCopy(Peek))')
    lens = app.state(lambda s:s['lens'] and s['lens']['kind']=='Peek', 9)['lens']['id']
    app.shot('01-peek')
    test_click(app, lens)
    wait(lambda:any(e['path']=='/second-link' for e in site.events))
    time.sleep(1.25)
    app.shot('02-second')
    if not auto:
        test_click(app, lens)
    time.sleep(2)
    row = app.state()
    app.shot('03-child')
    added = [p[:5] for p in row['page_states'] if p[0]!=lens and
             all(x[0]!=p[0] for x in original['page_states'])]
    assert all(p[1]==original['ws'] and p[2]==original['env'] for p in added)
    app.report('second-link', added=added, origin=original['active'], lens=lens,
               mode='script' if auto else 'click', active=row['active'])
    if auto:
        assert not added and not any(e['path']=='/new-tab' for e in site.events)
    else:
        assert len(added)==1 and row['lens']['id']==added[0][0] and row['active']==added[0][0]
        assert sum(e['path']=='/new-tab' for e in site.events)==1
        assert not sql(app,'SELECT kind FROM records WHERE url=?',site.url+'/new-tab')
        app.nav('SpaceOp(Close)')
        back=app.state(lambda s:s['lens'] and s['lens']['id']==lens and s['active']==lens)
        assert not any(p[0]==added[0][0] for p in back['page_states'])
        assert sum(e['path']=='/second-link' for e in site.events)==1
        app.shot('03-back')
    app.nav('SpaceOp(Close)')
    row = app.state(lambda s:not s['lens'])
    assert row['active']==original['active']
    time.sleep(1.55)
    app.shot('04-return')
    db = state_json(app)
    saved = [t['id'] for t in db['tabs'] if t['url']==site.url+'/new-tab']
    records = sql(app, 'SELECT kind,workspace,environment,tab FROM records WHERE url=?',site.url+'/new-tab')
    requests = sum(e['path']=='/new-tab' for e in site.events)
    app.report('after-peek', visible_tabs=row['tabs'], original=original['tabs'],
               requests=requests, saved=saved, records=records)
    assert not any(t['id']==lens for t in db['tabs'])
    assert row['tabs']==original['tabs']
    assert not sql(app, 'SELECT kind FROM records WHERE url=?',site.url+'/second-link')
    assert not saved and not records, 'A temporary second link survived Peek'


def main():
    cli=argparse.ArgumentParser()
    cli.add_argument('--src', type=Path, required=True)
    cli.add_argument('--run', type=Path, required=True)
    cli.add_argument('--auto', action='store_true')
    args=cli.parse_args()
    assert not args.run.exists() and args.run.resolve().is_relative_to((ROOT/'tmp/v5').resolve())
    script = "<script>setTimeout(()=>window.open('/new-tab','_blank'),380)</script>" if args.auto else ''
    with Site('ALPHA') as site:
        site.files={'/origin':sample('/second-link','','站内正文'),
                    '/second-link':sample('/new-tab','target="_blank"','查看引文',script),
                    '/new-tab':sample('/origin','','引文来源')}
        with Check(args.src, args.run, args=[site.url+'/origin']) as app:
            audit(app, site, args.auto)
        assert not site.blocked


if __name__=='__main__':
    main()
