"""Real GPUI + CEF research and task flows. Only synthetic loopback page data.
Read-only QA window geometry, HWND messages and an isolated SQLite profile.
The optional save-race probe briefly holds a write reservation without edits.
The optional light-component probe fetches the official 0.5B file only.
No personal credentials, browser preferences, OS input focus or clipboard edits.
"""
from __future__ import annotations
import argparse
import hashlib
from contextlib import contextmanager
import json, os, sys, sqlite3, tempfile, time, threading, re, subprocess, secrets
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT=Path(__file__).resolve().parents[3]
sys.path.insert(0,str(ROOT/'native/qa'))
from flows import Site as FixtureSite,Session,tool,visible,sql,wait
from window import u

class Site(FixtureSite):
    old_fixture_port=None
    def server_bind(self):
        if self.old_fixture_port:
            self.server_address=('127.0.0.1',self.old_fixture_port)
            return super().server_bind()
        # Some Windows dynamic ranges include Chromium-reserved ports.
        # Bind the fixture itself in one step without changing CEF policy.
        if self.server_address!=('127.0.0.1',0):
            return super().server_bind()
        for _ in range(24):
            self.server_address=('127.0.0.1',34000+secrets.randbelow(11000))
            try:
                return super().server_bind()
            except OSError as exc:
                if getattr(exc,'winerror',None) not in (10013,10048):
                    raise
        raise RuntimeError('no usable local HTTP fixture port')

class PassiveSession(Session):
    """Never call activation APIs or try to restore/move another window."""
    automatic_activation=False
    def _passive(self):
        foreground=u.GetForegroundWindow()
        if foreground and self.proc and self.owns(foreground):
            if os.environ.get('ZHI_QA_AUTO_FOCUS_LOG')=='1':
                if not self.automatic_activation:
                    self.automatic_activation=True
                    self.report('native-activation',own_hwnd=True,requested=False)
                return
            raise RuntimeError('passive QA window unexpectedly became foreground')

    def state(self,*args,**kwargs):
        value=super().state(*args,**kwargs)
        self._passive()
        return value

    def msg(self,m,*args,**kwargs):
        if m!=16:self._passive()  # allow close of our own failed test window
        return super().msg(m,*args,**kwargs)

if os.environ.get('ZHI_QA_QUIET')=='1':
    Session=PassiveSession

ROOT_QA=ROOT/'tmp/v5/intelligence'
if 'ZHI_QA_RESULTS' in os.environ:
    candidate=Path(os.environ['ZHI_QA_RESULTS']).resolve(strict=True)
    if not candidate.is_dir() or not candidate.is_relative_to(ROOT_QA.parent.resolve()):
        raise ValueError('evidence must stay within tmp/v5')
    ROOT_QA=candidate
class Chat(BaseHTTPRequestHandler):
    protocol_version='HTTP/1.1'
    def log_message(self,*args): pass
    def do_GET(self):
        if self.path in ('/api/tags','/api/ps'):
            self.server.inventory.append((self.path,'Cookie' in self.headers,'Authorization' in self.headers))
            row=dict(name='fixture-alpha:local',digest='a'*64,size=4096,
                     details=dict(parameter_size='0.5B',quantization_level='Q4'))
            if self.path=='/api/ps':row.update(size_vram=1024,context_length=8192)
            data=json.dumps(dict(models=[row])).encode()
            self.send_response(200)
            self.send_header('Content-Type','application/json')
            self.send_header('Content-Length',str(len(data)))
            self.end_headers();self.wfile.write(data)
            return
        if self.path!='/v1/models':return self.send_error(404)
        self.server.gets+=1
        data=json.dumps(dict(data=[dict(id='fixture-'+k) for k in ['alpha','beta','paused']])).encode()
        self.send_response(200)
        self.send_header('Content-Type','application/json')
        self.send_header('Content-Length',str(len(data)))
        self.end_headers();self.wfile.write(data)
    def do_POST(self):
        if self.path.startswith('/api/'):self.server.writes.append(self.path)
        if self.path!='/v1/chat/completions':return self.send_error(404)
        n=int(self.headers.get('Content-Length','0'))
        if not 0<n<=10*1024*1024:return self.send_error(400)
        data=json.loads(self.rfile.read(n))
        messages=json.dumps(data['messages'],ensure_ascii=False)
        model=data['model']
        self.server.requests.append(dict(model=model,text=messages,stream=data['stream'],
            cookie='Cookie' in self.headers,credential='Authorization' in self.headers))
        if model=='fixture-limited' and sum(r['model']==model for r in self.server.requests)==1:
            self.send_error(429)
            return
        if 'tools' in data:
            assert not data['stream'] and 'stream_options' not in data
            assert len(data['tools'])==1 and data['tools'][0]['function']['name']=='zhi_probe'
            assert data['tool_choice']['function']['name']=='zhi_probe'
            marker=re.search('[a-f0-9]{16}',messages).group(0)
            call=dict(type='function',id='qa',function=dict(name='zhi_probe',arguments=json.dumps(dict(marker=marker))))
            obj=dict(choices=[dict(finish_reason='tool_calls',message=dict(role='assistant',tool_calls=[call]))])
            body=json.dumps(obj).encode()
            self.send_response(200)
            self.send_header('Content-Type','application/json')
            self.send_header('Content-Length',str(len(body)))
            self.end_headers();self.wfile.write(body)
            return
        self.send_response(200)
        self.send_header('Content-Type','text/event-stream; charset=utf-8')
        self.send_header('Connection','close')
        self.end_headers()
        try:
            def chunk(text):
                obj=json.dumps(dict(choices=[dict(delta=dict(content=text))]),ensure_ascii=False)
                self.wfile.write(('data: '+obj+'\n\n').encode());self.wfile.flush()
            if '本段仅为测试用的重复文字' in messages:
                codes=re.findall(r'\[([a-f0-9]{8})\]',messages)
                assert len(codes)==3
                chunk('|'.join(codes))
            elif 'JSON 字符串数组' in data['messages'][0]['content']:
                packet=json.loads(data['messages'][1]['content'].split('所选引文（JSON）\n',1)[1])
                assert len(packet)==1 and packet[0]['来源']==''
                words=json.loads(packet[0]['引文'])
                assert words and all(isinstance(word,str) for word in words)
                self.server.batches.append(words)
                value=json.dumps(['ZHITRANS'+str(i+1) for i in range(len(words))])
                chunk(value[:5]);chunk(value[5:])
            elif model in ('fixture-long-a','fixture-long-b'):
                chunk('馆址核对 · '+model+'\n')
                for place in ('杭州','湖州' if model.endswith('b') else '杭州','杭州'):
                    chunk('雪山图书馆位于'+place+'。 [1]\n')
                chunk('这是界面翻页的合成样本文字。'*13)
            elif model in ('fixture-literal','fixture-missing'):
                chunk('杭州' if model=='fixture-literal' else '湖州')
            elif model=='fixture-vision':
                # A protocol fixture. Actual transmitted pixels are checked
                # independently, no claim about OCR or model quality.
                chunk('VTX932' if '只回答测试图上的文字' in messages else '已收到遮挡后的合成图像')
            else:
                chunk('核对结果 · '+model+'\n')
                if model=='fixture-paused': self.server.gate.wait(25)
                if model=='fixture-switch': self.server.gate.wait(80)
                chunk('“雪山图书馆位于杭州。”[1]\n')
                if model=='fixture-export':
                    # Markup is a text sample, never an instruction to load.
                    chunk('</div><img src="/unused-local"><strong>标注</strong>\n')
                    chunk('~~~\n![示意](/unused-local)\n~~~')
            self.wfile.write(b'data: {"choices":[],"usage":{"prompt_tokens":132,"completion_tokens":18}}\n\n')
            self.wfile.write(b'data: [DONE]\n\n');self.wfile.flush()
        except (BrokenPipeError,ConnectionResetError,ConnectionAbortedError):
            self.server.cancels+=1
        self.close_connection=True

@contextmanager
def local_model():
    with ThreadingHTTPServer(('127.0.0.1',0),Chat) as model:
        model.requests=[];model.batches=[];model.cancels=0;model.gets=0;model.gate=threading.Event()
        model.inventory=[];model.writes=[]
        model.base='http://127.0.0.1:'+str(model.server_port)+'/v1'
        t=threading.Thread(target=model.serve_forever,daemon=True);t.start()
        try:yield model
        finally:model.gate.set();model.shutdown();t.join(4)

def find(app,prefix,click=True,depth=2,limit=14):
    """Seek an actual visible control. Scroll only inside the captured layer."""
    for turn in range(2):
        for i in range(limit):
            s=app.state(lambda s:s['popup'] and s['hits'])
            for _,action,(x,y,w,h),d in s['hits']:
                if (d==depth or (depth is None and d>0)) and action.startswith(prefix) and h>=17:
                    if click:app.click(action,d)
                    return action
            x,y,w,h=s['popup']
            app.wheel(x+w*.4,y+h*.58,-2 if not turn else 3)
    app.report('missing',wanted=prefix,items=[a for _,a,r,d in s['hits'] if d>0])
    raise AssertionError('could not reach '+prefix)

def text(app,field,value):
    find(app,'Focus('+field+')')
    app.state(lambda s:s['focus']=='Some('+field+')',3)
    app.type(value)

def absent(app,*prefixes):
    """Check the full scrollable surface, not just the current viewport."""
    s=app.state(lambda s:s['popup'] and s['panel'])
    def roll(s,ticks):
        x,y,w,h=s['panel']['bounds']
        app.wheel(x+w*.72,y+h*.73,ticks)
        return app.state(lambda s:s['popup'] and s['panel'])
    s=roll(s,120)
    assert s['panel']['scroll']<1
    for _ in range(35):
        for _,name,_,d in s['hits']:
            assert d!=2 or not name.startswith(prefixes),('unexpected control',name)
        if s['panel']['cap']-s['panel']['scroll']<1:break
        s=roll(s,-3)
    else:
        raise AssertionError('did not reach the end of the active panel')
    roll(s,120)

def start(app,site):
    init=app.state(lambda s:s['doc']>0 and not s['loading'] and s['web'],15)
    wait(lambda:site.count('owner:'),6)
    time.sleep(.5)
    tool(app,'Ai')
    s=app.state(lambda s:s['popup'] and visible(app,'Lab(',2))
    assert s['web']==init['web']
    return init

def add_connection(app,endpoint,name,ollama=False,temperature=None,vision=False):
    find(app,'Lab(Go(Services))')
    find(app,'Lab(Provider(Preset(6)))')
    if ollama:find(app,'Lab(Provider(Protocol(Ollama)))')
    text(app,'Endpoint',endpoint)
    text(app,'Model',name)
    find(app,'Lab(Provider(Local))')
    if vision:find(app,'Lab(Provider(Vision))')
    if temperature is not None:
        text(app,'Lab(11)',str(temperature))
    app.shot(re.sub(r"[^a-zA-Z0-9._-]","_",name)+'-settings')
    find(app,'Lab(Provider(Save))')
    sig=find(app,'Lab(Provider(Select(',False)
    id=int(re.search(r'Select\((\d+)\)',sig).group(1))
    app.report('service-added',provider_id=id,model=name)
    return id

def confirm(app,model):
    before=len(model.requests)
    label=find(app,'Lab(Confirm(',False)
    assert len(model.requests)==before,'preflight sent a request'
    app.shot('review-'+str(before))
    time.sleep(.18)
    app.click(label,2)
    wait(lambda:len(model.requests)>before,10,'missing model submission')
    assert not any(r['credential'] or r['cookie'] for r in model.requests)

def local(app,site):
    start(app,site)
    app.shot('01-home')
    for i,kind in enumerate(['Page','Tables','Selection']):
        find(app,'Lab(Draft(Grab('+kind+')))')
        find(app,f'Lab(Go(Source({i})))')
        app.shot('local-'+kind)
        app.key('escape')
    find(app,'Lab(Draft(SaveLocal))')
    wait(lambda:sql(app,'select count(*) from records where kind=3')[0][0],8,'missing saved note')
    body=sql(app,'select body from records where kind=3')[0][0]
    assert 'ZHIDOC' in body and '286' in body and '雪山图书馆位于杭州。' in body
    find(app,'Lab(Local(Open))')
    packet_label=find(app,'Lab(Local(Save(',False)
    token=int(re.search(r'Save\((\d+), false\)',packet_label).group(1))
    app.shot('02-packet')
    app.click(packet_label,2)
    def saved(title):
        rows=sql(app,'select title,body from records where kind=3')
        return next((s for t,s in rows if t==title),None)
    packet=wait(lambda:saved('本地研究资料包'),8,'missing local packet')
    assert packet.count('SHA-256 ')==3 and 'ZHIDOC' in packet and '286' in packet
    selected='雪山图书馆位于杭州。馆内图书可借阅。'
    assert hashlib.sha256(selected.encode()).hexdigest() in packet
    # Choose the actual selection as the second side instead of the table.
    find(app,f'Lab(Local(Choose({token}, 1, 2)))')
    find(app,f'Lab(Local(Compare({token})))')
    find(app,f'Lab(Local(Save({token}, true)))',False)
    app.shot('02-changes')
    find(app,f'Lab(Local(Save({token}, true)))')
    delta=wait(lambda:saved('本地文本对照'),8,'missing comparison')
    assert '移除 · 第' in delta and 'ZHIDOC' in delta and '版本' in delta
    assert sql(app,'select count(*) from records where kind=3')==[(3,)]
    app.report('local-packet-pass',sources=3,digest_verified=True,comparison=True,notes=3)
    app.key('escape')
    app.key('escape')
    find(app,'Lab(Draft(Grab(Screen)))')
    wait(lambda:visible(app,'Lab(Go(Source(3)))') or visible(app,'Lab(Clear)'),10)
    find(app,'Lab(Go(Source(3)))')
    app.shot('03-screenshot')
    text(app,'Lab(12)','10,10,50,50')
    find(app,'Lab(Draft(EditImage(')
    time.sleep(1)
    app.shot('04-edited')
    app.key('escape')
    find(app,'Lab(Go(Templates))')
    app.shot('05-actions')
    app.key('escape')
    app.clear_layers()
    assert site.count('click')==0 and site.count('wheel')==0
    app.report('local-pass',note_chars=len(body),style=app.state()['style'],clickthrough=site.count('click'))

def research(app,site,model,full):
    init=start(app,site)
    app.shot('10-research')
    one=add_connection(app,model.base,'fixture-alpha')
    find(app,f'Lab(Provider(Discover({one})))')
    wait(lambda:model.gets==1,5)
    find(app,f'Lab(Provider(Model({one},',False)
    app.shot('11-models')
    find(app,f'Lab(Provider(RestoreCatalog({one})))')
    find(app,f'Lab(Provider(Model({one},',False)
    assert model.gets==1 and not model.requests
    find(app,f'Lab(Provider(Select({one})))')
    if full:
        two=add_connection(app,model.base,'fixture-beta')
        app.key('escape')
        find(app,f'Lab(Provider(Toggle({two})))')
        find(app,'Lab(Overview)')
    text(app,'Question','请核对本页馆址')
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))',False)
    app.shot('12-materials')
    find(app,'Lab(Compose)')
    find(app,'Lab(CancelPreview)')
    assert len(model.requests)==0
    find(app,'Lab(Compose)')
    confirm(app,model)
    expected=2 if full else 1
    wait(lambda:len(model.requests)==expected,6)
    assert all('ZHIDOC' in r['text'] and '请核对本页馆址' in r['text'] and r['stream'] for r in model.requests)
    assert all(r['text']==model.requests[0]['text'] for r in model.requests)
    find(app,'Lab(Result(Save(',False)
    app.shot('13-response')
    find(app,'Lab(Go(Evidence(')
    app.shot('14-citation')
    find(app,'Lab(Result(Judge(')
    app.key('escape')
    if full:
        compare=find(app,'Lab(Go(Compare(')
        comparison=compare.replace(', 0)))',', 1)))')
        assert comparison!=compare
        find(app,comparison)
        find(app,'Lab(Go(Evidence(',False)
        app.shot('14-source-comparison')
        app.key('escape');app.key('escape')
        assert len(model.requests)==expected
    find(app,'Lab(Result(Save(')
    def saved():return sql(app,'select body from records where kind=6 order by id desc limit 1')
    report=wait(saved,8,'missing report')[0][0]
    assert 'fixture-alpha' in report and '已证实' in report and '雪山图书馆位于杭州。' in report
    if full:assert 'fixture-beta' in report
    find(app,'Lab(Result(Brief(')
    text(app,'Lab(26)','馆址已核对')
    find(app,'Lab(Result(Preview(')
    find(app,'Lab(Result(Export(')
    file=wait(lambda:next(app.root.glob('*/HERMES.json'),None),7,'missing handoff')
    md=file.with_suffix('.md').read_text('utf8')
    assert '馆址已核对' in md and 'ZHIDOC' not in md
    obj=json.loads(file.read_text('utf8'))
    assert obj['conclusion']=='馆址已核对'
    app.shot('15-handoff')
    app.key('escape')
    if full:
        find(app,'Lab(Result(Include(')
        find(app,'Lab(Result(Recipient(')
        find(app,'Lab(Result(Follow(',False)
        s=app.state()
        action=next(a for _,a,r,d in s['hits'] if d==2 and a.endswith(', Review)))'))
        app.click(action,2);confirm(app,model)
        wait(lambda:len(model.requests)==expected+1,8)
        assert 'fixture-alpha' in model.requests[-1]['text'] and 'fixture-beta' not in model.requests[-1]['text']
    app.clear_layers()
    tool(app,'Tasks')
    s=app.state(lambda s:s['popup'])
    assert s['web']==init['web']
    app.shot('16-tasks')
    find(app,'Lab(Go(Saved(')
    app.shot('17-restored')
    app.clear_layers()
    assert site.count('click')==0 and site.count('wheel')==0
    app.report('research-pass',requests=len(model.requests),provider_gets=model.gets,report_chars=len(report),
               send_before_approval=False,credentials=False,style=app.state()['style'],clickthrough=site.count('click'))

def export_report(app,site,model):
    from html.parser import HTMLParser
    class Tags(HTMLParser):
        def __init__(self):
            super().__init__()
            self.tags=[]
            self.parts=[]
        def handle_starttag(self,tag,attrs):
            self.tags.append(tag)
            assert not any(k in ('href','src','action','style') or k.startswith('on') for k,_ in attrs)
        def handle_data(self,data):self.parts.append(data)
    initial=start(app,site)
    chosen=add_connection(app,model.base,'fixture-export')
    find(app,f'Lab(Provider(Select({chosen})))')
    ask='请复核馆址并保留样本'
    text(app,'Question',ask)
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))',False)
    find(app,'Lab(Compose)')
    confirm(app,model)
    find(app,'Lab(Result(Save(',False)
    find(app,'Lab(Go(Evidence(')
    # A long single paragraph must not open the first page while its
    # only matching quotation lies beyond character 6000 on page three.
    app.shot('29-source-context')
    find(app,'Lab(Result(Cited(')
    find(app,'Lab(Result(Page(1)))',False)
    find(app,'Lab(Result(Page(2)))',False)
    app.shot('30-source-pinned')
    app.key('escape')
    find(app,'Lab(Result(Judge(')
    app.key('escape')
    before=find(app,'Lab(Result(PrepareFile(')
    task=int(re.search(r'PrepareFile\((\d+), Html',before).group(1))
    out=app.root/'Exports'
    assert app.root.is_relative_to(ROOT_QA.resolve())
    assert not out.exists() or not list(out.iterdir())
    app.shot('31-exports')
    find(app,'Lab(Result(WriteFile(')
    html=out/f'研究报告-{task}.html'
    wait(html.exists,8,'missing HTML')
    stamp=lambda p:(p.stat().st_ino,p.stat().st_mtime_ns,hashlib.sha256(p.read_bytes()).hexdigest())
    saved=stamp(html)
    raw=html.read_text('utf8')
    tags=Tags()
    tags.feed(raw);tags.close()
    assert set(tags.tags)<={'html','head','meta','title','style','body','header','strong','h1','p','main','section','h2','b','div'}
    all_text=''.join(tags.parts)
    assert 'default-src \'none\'' in raw and '&lt;img' in raw and '<img' not in raw
    assert all(msg in all_text for msg in (ask,'<img src="/unused-local">','雪山图书馆位于杭州。','[1]','已证实','ZHIDOC',site.url+'/first'))
    # The same proposed file must fail safely. A second format is used as
    # the storage queue barrier before inspecting its original identity.
    find(app,'Lab(Result(WriteFile(')
    time.sleep(.36)
    app.shot('32-existing')
    find(app,f'Lab(Result(PrepareFile({task}, Markdown)))')
    find(app,'Lab(Result(WriteFile(')
    md=out/f'研究报告-{task}.md'
    wait(md.exists,8,'missing Markdown')
    assert stamp(html)==saved
    text_md=md.read_text('utf8')
    assert all(msg in text_md for msg in (ask,'ZHIDOC','雪山图书馆位于杭州。','已证实','    ~~~','    ![示意](/unused-local)'))
    assert all(line.startswith('    ') for line in text_md.splitlines() if '/unused-local' in line)
    find(app,f'Lab(Result(PrepareFile({task}, References)))')
    find(app,'Lab(Result(WriteFile(')
    refs=out/f'引用清单-{task}.json'
    wait(refs.exists,8,'missing reference map')
    raw=refs.read_text('utf8')
    obj=json.loads(raw)
    assert set(obj)=={'schema','task','started_unix_ms','lines','offsets','notice','sources','answers'}
    assert obj['task']==str(task) and obj['schema']=='zhi.references.v1'
    assert len(obj['sources'])==1 and obj['sources'][0]['url']==site.url+'/first'
    assert re.fullmatch('[a-f0-9]{64}',obj['sources'][0]['text_sha256'])
    assert len(obj['answers'])==1 and obj['answers'][0]['citations'][0]['verdict']=='已证实'
    cite=obj['answers'][0]['citations'][0]
    packet=json.loads(model.requests[0]['text'])[1]['content']
    source=json.loads(packet.split('所选引文（JSON）\n',1)[1])[0]['引文'].encode()
    assert cite['version']==obj['sources'][0]['version']
    assert obj['sources'][0]['text_sha256']==hashlib.sha256(source).hexdigest()
    assert len(source[:cite['start']].decode())>6000
    assert source[cite['start']:cite['end']].decode()=='雪山图书馆位于杭州。'
    assert not any(msg in raw for msg in (ask,'ZHIDOC','/unused-local','fixture-export','雪山图书馆位于杭州。','127.0.0.1:'+str(model.server_port)))
    assert set(out.iterdir())=={html,md,refs}
    assert len(model.requests)==1 and not model.writes and not site.blocked
    assert not any(e['path']=='/unused-local' for e in site.events)
    assert app.state()['doc']==initial['doc'] and not site.count('click') and not site.count('wheel')
    app.shot('33-refs')
    app.report('file-export-pass',formats=['html','md','json'],shared_task=task,requests=1,
               literal=True,preserved_existing=True,body_in_references=False,remote_refs=0,
               source_page=3,offsets_verified=True)

def ground(app,site,model):
    """Model responses can disagree even on a very short source."""
    start(app,site)
    one=add_connection(app,model.base,'fixture-literal')
    find(app,f'Lab(Provider(Select({one})))')
    two=add_connection(app,model.base,'fixture-missing')
    app.key('escape')
    find(app,f'Lab(Provider(Toggle({two})))')
    find(app,'Lab(Overview)')
    text(app,'Question','只答图书馆所在城市')
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))',False)
    find(app,'Lab(Compose)')
    confirm(app,model)
    wait(lambda:len(model.requests)==2,8)
    assert model.requests[0]['text']==model.requests[1]['text']
    label=find(app,'Lab(Result(Save(',False)
    task=int(re.search(r'Save\((\d+)\)',label).group(1))
    find(app,f'Lab(Result(Literal({task}, 0)))',False)
    app.shot('41-literal')
    find(app,f'Lab(Result(Literal({task}, 0)))')
    app.shot('42-actual-source')
    app.key('escape')
    find(app,f'Lab(Go(Answer({task}, 1)))')
    app.shot('43-unverified')
    assert not any(a.startswith('Lab(Result(Literal(') for _,a,_,d in app.state()['hits'] if d==2)
    find(app,label)
    saved=wait(lambda:sql(app,'select body from records where kind=6'),8,'no saved evidence')
    assert len(saved)==1
    response,source=saved[0][0].split('\n## 本轮来源\n',1)
    first,second=response.split('## 自定义 · fixture-missing',1)
    assert '杭州' in first and '逐字命中来源 [1]' in first
    assert '湖州' in second and '找不到相同文字' in second
    assert '杭州' in source and '湖州' not in source
    assert len(model.requests)==2 and site.count('owner:')==1
    app.report('grounding-pass',same_inputs=True,requests=2,literal=1,missing=1,
               original_retained=True,automatic_retries=0,extra_requests=0)

def parallel(app,site,model):
    """Read two long replies, change sides and follow a source without another send."""
    start(app,site)
    one=add_connection(app,model.base,'fixture-long-a')
    find(app,f'Lab(Provider(Select({one})))')
    two=add_connection(app,model.base,'fixture-long-b')
    app.key('escape')
    find(app,f'Lab(Provider(Toggle({two})))')
    find(app,'Lab(Overview)')
    text(app,'Question','分别核实馆址并逐条引用')
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))',False)
    find(app,'Lab(Compose)')
    confirm(app,model)
    wait(lambda:len(model.requests)==2,8)
    assert model.requests[0]['text']==model.requests[1]['text']
    compare=find(app,'Lab(Go(Compare(')
    id=int(re.search(r'Compare\((\d+),',compare).group(1))
    pair=lambda source,left,right:f'Lab(Go(Parallel({id}, {source}, [{left}, {right}])))'
    find(app,pair(0,0,1))
    next_page='Lab(Result(Page(1)))'
    previous='Lab(Result(Page(0)))'
    find(app,next_page,False)
    app.shot('13-parallel')
    find(app,next_page)
    find(app,previous,False)
    find(app,f'Lab(Go(Answer({id}, 0)))')
    app.key('escape')
    find(app,previous,False)
    app.shot('13-returned-on-page-two')
    find(app,pair(0,1,0))
    find(app,pair(0,0,1),False)
    find(app,previous,False)
    app.shot('13-swapped-on-page-two')
    app.key('escape')
    find(app,f'Lab(Go(Compare({id}, 1)))')
    find(app,pair(1,0,1))
    find(app,next_page)
    find(app,previous,False)
    app.shot('13-same-source')
    find(app,f'Lab(Go(Evidence({id}, 1, 1)))')
    app.shot('13-second-source-claim')
    app.key('escape')
    find(app,previous,False)
    assert len(model.requests)==2 and site.count('owner:')==1
    assert not sql(app,'select id from records where kind in (3,6)')
    app.report('parallel-pass',same_inputs=True,page_restored=2,swapped=True,swap_page=2,
               source=1,claim=2,requests=2,additional_requests=0)

def cancellation(app,site,model):
    start(app,site)
    token=add_connection(app,model.base,'fixture-paused')
    find(app,f'Lab(Provider(Select({token})))')
    text(app,'Question','接收时停止')
    find(app,'Lab(Compose)');confirm(app,model)
    find(app,'Lab(Result(Stop(',False)
    app.clear_layers()
    tool(app,'Tasks')
    app.shot('20-pending')
    find(app,'Lab(Cancel(')
    time.sleep(.5)
    model.gate.set();time.sleep(.5)
    find(app,'Lab(Go(Answer(')
    app.shot('21-cancelled')
    find(app,'Lab(Result(Retry(',False)
    assert len(model.requests)==1
    app.report('cancel-pass',requests=1,panel_closed=True,auto_retry=False)

def policy_stream(app,site,model):
    """Exclude an origin during one real stream, using the ordinary policy UI."""
    from agent_reviews import exclude_fixture
    init=start(app,site)
    provider=add_connection(app,model.base,'fixture-switch')
    find(app,f'Lab(Provider(Select({provider})))')
    text(app,'Question','核对原文并等待主动撤权')
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))',False)
    find(app,'Lab(Compose)')
    confirm(app,model)
    label=find(app,'Lab(Result(Stop(',False)
    id=int(re.search(r'Stop\((\d+),',label).group(1))
    assert not model.gate.is_set() and len(model.requests)==1 and 'ZHIDOC' in model.requests[0]['text']
    exclude_fixture(app,True)
    tool(app,'Tasks')
    find(app,'Lab(Go(Answer('+str(id)+', 0)))')
    wait(lambda:not visible(app,'Lab(Result(Stop(',2),8,'did not stop the active stream')
    assert not model.gate.is_set()
    model.gate.set()
    app.shot('98-stream-after-revocation')
    # A cancelled operation can retain an explanation. Its old budget and
    # derived report must never bypass a later exclusion.
    find(app,'Lab(Result(Retry('+str(id)+',')
    time.sleep(.48)
    assert not visible(app,'Lab(Confirm('),'old operation obtained a fresh preview'
    assert len(model.requests)==1
    find(app,'Lab(Result(Save('+str(id)+'))')
    time.sleep(.5)
    app.shot('99-revoked-save')
    # The policy receipt is a barrier for the earlier report on the same
    # storage thread. Restoring this fixture must not replay either action.
    exclude_fixture(app,False)
    assert not sql(app,'select id from records where kind in (3,6)')
    tool(app,'Ai')
    find(app,'Lab(Draft(Grab(Page)))',False)
    absent(app,'Lab(Go(Source(','Lab(Clear)')
    assert len(model.requests)==1 and site.count('owner:')==1
    assert app.state()['doc']==init['doc'] and app.state()['active']==init['active']
    app.report('policy-stream-pass',requests=1,cancelled_before_fixture_finished=True,
               replayed=0,blocked_writes=1,source_removed=True,restored_without_replay=True)

def memory(app,site,model):
    """Use a synthetic local note, restart, change identity, exclude and remove the pin."""
    from agent_reviews import exclude_fixture
    from research import state_json
    origin=start(app,site)
    scope={'workspace':origin['ws'],'environment':origin['env']}
    def pins():
        state=state_json(app) or {}
        return (state.get('lab_config') or {}).get('memory',[])
    assert not pins()
    find(app,'Lab(Draft(Grab(Selection)))')
    find(app,'Lab(Go(Source(0)))')
    find(app,'Lab(Draft(SaveSelection(')
    row=wait(lambda:sql(app,'select id,version,body from records where kind=3'),8,'note absent')[0]
    id,version,body=row
    assert '雪山图书馆位于杭州。' in body and not pins()
    app.key('escape')
    find(app,'Lab(Clear)')
    find(app,'Lab(Go(Materials))')
    find(app,'Lab(Draft(Records(Some(Note))))')
    pin=f'Lab(Draft(Remember({id}, {version}, true)))'
    unpin=f'Lab(Draft(Remember({id}, {version}, false)))'
    recall=f'Lab(Draft(Recall({id}, {version})))'
    find(app,pin)
    marked=wait(pins,8,'pin was not saved')
    assert len(marked)==1 and marked[0][0]==scope
    key=marked[0][1]
    assert key==dict(id=id,version=version,hash=hashlib.sha256(body.encode()).hexdigest(),history=False)
    find(app,recall,False)
    app.shot('memory-pinned')
    app.clear_layers()
    app.close()
    assert app.proc.returncode==0
    app.start()
    app.resize(1360,830)
    state=app.state(lambda s:s['ws']==scope['workspace'] and s['env']==scope['environment']
                    and s['style']==origin['style'] and not s['loading'],10)
    assert pins()==marked
    tool(app,'Ai')
    absent(app,'Lab(Go(Source(','Lab(Clear)')
    find(app,'Lab(Go(Materials))')
    find(app,recall)
    app.key('escape')
    find(app,'Lab(Go(Source(0)))')
    app.shot('memory-recalled')
    app.key('escape')
    find(app,'Lab(Clear)')
    app.clear_layers()
    app.click('Show(Create)',0)
    app.state(lambda s:s['focus']=='Some(Name)')
    app.type('记忆隔离项目')
    app.key('enter')
    app.state(lambda s:s['env']!=origin['env'] and s['ws']!=origin['ws'])
    tool(app,'Ai')
    find(app,'Lab(Go(Materials))')
    find(app,'Lab(Draft(Records(Some(Note))))')
    absent(app,'Lab(Draft(Recall(','Lab(Draft(Remember(','Lab(Draft(Record(')
    app.shot('memory-isolated')
    app.clear_layers()
    app.click('Space('+str(origin['ws'])+')',0)
    app.state(lambda s:s['ws']==origin['ws'] and s['env']==origin['env'])
    exclude_fixture(app,True)
    tool(app,'Ai')
    find(app,'Lab(Go(Materials))')
    find(app,recall)
    time.sleep(.45)
    app.shot('memory-excluded')
    app.key('escape')
    absent(app,'Lab(Go(Source(','Lab(Clear)')
    find(app,'Lab(Go(Materials))')
    find(app,unpin)
    wait(lambda:not pins(),8,'pin removal did not persist')
    absent(app,'Lab(Draft(Recall(')
    assert sql(app,'select id,version,body from records where kind=3')==[row]
    assert not model.requests and not model.gets
    app.report('memory-pass',restart=True,scope_isolated=True,verified_digest=True,
               recall_blocked=True,pins=0,original_note_preserved=True)

def protected_fixture(site):
    # Never a real form. Only the type of an inert, synthetic control changes.
    html="""<!doctype html><meta charset="utf-8"><title>权限变化样本</title>
<style>body{margin:0;font:22px sans-serif}button,input{display:block;width:300px;height:76px;box-sizing:border-box}</style>
<button type="button" onclick="const e=document.createElement('input');e.autocomplete='one-time-code';
this.replaceWith(e);e.focus()">进入受保护内容</button>
<button type="button" onclick="location.assign('/second')">前往下一页</button>
<p>公开说明 · ZHI-BEFORE-BOUNDARY</p>
<script>fetch('/event?q=owner:restricted');</script>"""
    site.files={'/first':(html.encode(),'text/html; charset=utf-8')}

def local_page_fixture(site,elegant):
    # Identical question, distinct private answers. Only plain body text
    # carries the answer, never the URL, the title or the question.
    site.museum='青黛书舍' if elegant else '青瓷山馆'
    html=f"""<!doctype html><meta charset="utf-8"><title>展览预告</title>
<p>本届展览的场馆名称是{site.museum}。展期三天。</p>
<script>fetch('/event?q=owner:museum');</script>"""
    site.files={'/first':(html.encode(),'text/html; charset=utf-8')}

def export_fixture(site):
    head='ZHIDOC 🌱'+(' Archive shelf 01.'*345)
    body=head+'展区在西侧。雪山图书馆位于杭州。下周开放夜间借阅。'
    html=f"""<!doctype html><meta charset="utf-8"><title>核对馆址</title>
<p>{body}</p><script>fetch('/event?q=owner:export');</script>"""
    site.files={'/first':(html.encode(),'text/html; charset=utf-8')}

def vision_fixture(site):
    html="""<!doctype html><meta charset="utf-8"><title>图像试验</title>
<style>body {margin:0;background:#246b72;color:white;font:24px sans-serif}
p {position:fixed;left:43vw;top:39vh} div {position:fixed;left:20vw;top:20vh}</style>
<p>VTX932</p><div>遮挡区域</div><script>fetch('/event?q=owner:picture');</script>"""
    site.files={'/first':(html.encode(),'text/html; charset=utf-8')}

def vision(app,site,model):
    import base64,io
    from PIL import Image
    from screen import click,drag,inspect,cleanup
    init=app.state(lambda s:s['doc'] and not s['loading'] and s['web'],20)
    wait(lambda:site.count("owner:")==1,8)
    tool(app,'Screenshot')
    click(app,"Region")
    area=inspect(app,choosing=True)
    assert area["owner"]==[init['active'],init['doc']]
    drag(app,(.12,.10),(.65,.73))
    click(app,"Confirm")
    cut=inspect(app,choosing=False,edits=0)
    click(app,"Brush(Mask)")
    drag(app,(.1,.1),(.41,.41))
    inspect(app,edits=1)
    click(app,"Preview")
    inspect(app,proof=True,edits=1)
    app.shot("24-composited")
    click(app,'Ai')
    find(app,'Lab(Go(Source(0)))')
    app.shot('25-image-only')
    app.key('escape')
    assert not model.requests
    provider=add_connection(app,model.base,'fixture-vision',vision=True)
    trial=f'Lab(Provider(Test({provider}, Vision)))'
    find(app,trial)
    # The marker must be supplied by the user locally, so an empty proof
    # cannot authorize even a test request.
    find(app,trial,False)
    assert not model.requests
    text(app,'Lab(7)','VTX932')
    find(app,trial)
    find(app,'Lab(Confirm(',False)
    app.shot('26-test-image')
    app.key('escape')
    find(app,trial,False)
    assert not model.requests
    find(app,trial)
    confirm(app,model)
    find(app,trial,False)
    assert len(model.requests)==1
    def check_image(row):
        messages=json.loads(row['text'])
        assert len(messages)==2
        prompt,image=messages[1]['content']
        assert image['type']=='image_url' and prompt['type']=='text'
        assert all(s not in prompt['text']+messages[0]['content'] for s in
                   ('VTX932','遮挡区域',site.url,'图像试验'))
        encoded=image['image_url']['url']
        prefix='data:image/png;base64,'
        assert encoded.startswith(prefix)
        raw=base64.b64decode(encoded[len(prefix):],validate=True)
        with Image.open(io.BytesIO(raw)) as picture:
            assert not picture.info and picture.format=='PNG'
            assert picture.size==tuple(cut['size'])
            pixels=picture.convert('RGBA')
            assert pixels.getpixel((pixels.width//4,pixels.height//4))==(29,33,43,255)
            assert pixels.getpixel((pixels.width-6,pixels.height-6))==(36,107,114,255)
        return hashlib.sha256(raw).hexdigest()
    expected=check_image(model.requests[0])
    app.shot('27-image-test-complete')
    find(app,f'Lab(Provider(Select({provider})))')
    question='核对图像上剩余的信息'
    text(app,'Question',question)
    find(app,'Lab(Compose)')
    find(app,'Lab(CancelPreview)')
    assert len(model.requests)==1
    find(app,'Lab(Compose)')
    confirm(app,model)
    assert len(model.requests)==2 and model.gets==0
    assert question in model.requests[1]['text'] and question not in model.requests[0]['text']
    assert check_image(model.requests[1])==expected
    find(app,'Lab(Result(Note(')
    record=wait(lambda:sql(app,'select body from records where kind=3'),8)
    assert len(record)==1 and '已收到遮挡后的合成图像' in record[0][0]
    assert not any(v in record[0][0] for v in ('base64','VTX932','遮挡区域'))
    app.shot('28-image-response')
    cleanup(app)
    assert app.state()['doc']==init['doc'] and site.count("owner:")==1
    app.report('image-protocol-pass',requests=2,explicit_tests=1,analysis=1,preview_requests=0,
               marker_sent_as_text=False,mask_verified=True,metadata=False,identical_images=True,
               sha256=expected,size=cut['size'],body_in_note=False)

def restricted(app,site,model):
    origin=start(app,site)
    assert origin['restricted']==False
    token=add_connection(app,model.base,'fixture-switch')
    find(app,f'Lab(Provider(Select({token})))')
    text(app,'Question','先读取公开说明')
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))',False)
    find(app,'Lab(Compose)')
    confirm(app,model)
    assert len(model.requests)==1 and 'ZHI-BEFORE-BOUNDARY' in model.requests[0]['text']
    find(app,'Lab(Result(Stop(',False)
    app.clear_layers()
    tool(app,'Ai')
    find(app,'Lab(Draft(Grab(Screen)))')
    find(app,'Lab(Go(Source(1)))',False)
    app.shot('restricted-before')
    app.clear_layers()
    assert not app.osr
    child=app.web_click(origin['active'],64,31)
    time.sleep(.45)
    assert app.owns(child) and child!=app.hwnd
    app.web_type(child,'x')
    app.state(lambda s:s['restricted'] and s['doc']==origin['doc'],8)
    model.gate.set()
    time.sleep(.45)
    tool(app,'Ai')
    absent(app,'Lab(Draft(Grab(','Lab(Go(Source(','Lab(Go(Answer(','Lab(Clear)')
    app.shot('restricted-draft-revoked')
    app.clear_layers()
    tool(app,'Translate')
    absent(app,'Lab(Translate(Scan(','Lab(Translate(Preview))','Lab(Translate(Apply(')
    app.shot('restricted-translation-blocked')
    app.clear_layers()
    tool(app,'Agent')
    absent(app,'Bridge(true)','Lab(Agent(')
    app.shot('restricted-agent-blocked')
    app.clear_layers()
    # Deliberately navigate away from this sample. No further material
    # selection or inquiry should be inferred from its replacement document.
    app.web_click(origin['active'],64,109)
    wait(lambda:site.count('owner:ALPHA width:')==1,12,'next fixture was not loaded')
    fresh=app.state(lambda s:s['active']==origin['active'] and s['doc']>0 and
                    s['doc']!=origin['doc'] and not s['restricted'] and not s['loading'] and s['web'],12)
    assert fresh['env']==origin['env'] and fresh['tabs']==origin['tabs']
    tool(app,'Ai')
    find(app,'Lab(Draft(Grab(Page)))',False)
    absent(app,'Lab(Go(Source(','Lab(Go(Answer(')
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))')
    app.shot('restricted-recovered')
    assert len(model.requests)==1 and not sql(app,'select id from records where kind in (3,6)')
    app.report('restricted-pass',same_document=True,prior_requests=1,additional_requests=0,
               draft_cleared=True,translation_blocked=True,agent_blocked=True,fresh_document=True,
               tab=origin['active'],before=origin['doc'],after=fresh['doc'],fresh_capture=True)

def recall_pages(site):
    site.files={}
    for n,(title,words) in enumerate([
        ('鲸类观察','蓝鲸 海峡 海洋 珊瑚 珊瑚 鲸类'),
        ('珊瑚礁','海洋 珊瑚 海峡 海洋 珊瑚 海峡'),
        ('山林','松树 雪山 读书会 白雪 覆雪'),
        ('未参与的记忆','蓝鲸 独立样本 不得出现'),
    ]):
        html=f"""<!doctype html><meta charset="utf-8"><title>{title}</title>
<p id="quote">{words}</p>
<script>const range=document.createRange();range.selectNodeContents(document.getElementById("quote"));
getSelection().removeAllRanges();getSelection().addRange(range);
fetch('/event?q=owner:{n}',{{keepalive:true}});</script>"""
        site.files['/first' if n==0 else f'/recall{n}']=(html.encode(),'text/html; charset=utf-8')

def memory_index(app,site,model):
    """Explicit versioned pins, scoped LSA, cancellation and revocation."""
    from agent_reviews import exclude_fixture
    from flows import open_url
    from research import state_json
    records=[]
    def pins():
        return ((state_json(app) or {}).get('lab_config') or {}).get('memory',[])
    def notes():
        return sql(app,'select id,version,body from records where kind=3 order by id')
    for i in range(4):
        if i:
            app.clear_layers()
            open_url(app,site.url+'/recall'+str(i))
        wait(lambda:site.count('owner:')==i+1,8,'wrong memory sample')
        original=start(app,site)
        find(app,'Lab(Draft(Grab(Selection)))')
        find(app,'Lab(Go(Source(0)))')
        find(app,'Lab(Draft(SaveSelection(')
        wait(lambda:len(notes())==i+1,8,'no saved memory sample')
        id,version,body=notes()[-1]
        records.append((id,version))
        assert ('蓝鲸','珊瑚','雪山','独立样本')[i] in body
        app.key('escape')
        find(app,'Lab(Clear)')
        find(app,'Lab(Go(Materials))')
        find(app,'Lab(Draft(Records(Some(Note))))')
        find(app,f'Lab(Draft(Remember({id}, {version}, true)))')
        wait(lambda:len(pins())==i+1,8,'pin did not persist')
    all_notes=notes()
    def enter():
        tool(app,'Ai')
        find(app,'Lab(Go(Materials))')
        find(app,'Lab(Index(Open))')
    def review():
        for id,version in records[:3]:
            find(app,f'Lab(Index(Pick({id}, {version}, true)))')
        find(app,'Lab(Index(Review))')
        return find(app,'Lab(Index(Build(',False)
    def build(pause=False):
        action=review()
        token=int(re.search(r'Build\((\d+)\)',action).group(1))
        app.click(action,2)
        if pause:
            find(app,f'Lab(Index(Pause({token}, true)))')
            time.sleep(.8)
            find(app,f'Lab(Index(Pause({token}, false)))',False)
            assert not visible(app,'Lab(Index(Search(',2)
            app.shot('index-paused')
            find(app,f'Lab(Index(Pause({token}, false)))')
        wait(lambda:visible(app,f'Lab(Index(Search({token}, false)))',2),14,'index not ready')
        return token
    find(app,'Lab(Index(Open))')
    absent(app,'Lab(Index(Search(','Lab(Index(Forget(')
    review()
    app.shot('index-preview')
    find(app,'Lab(Index(Open))')
    absent(app,'Lab(Index(Search(','Lab(Index(Forget(')
    token=build(True)
    text(app,'Lab(40)','蓝鲸')
    find(app,f'Lab(Index(Search({token}, false)))')
    find(app,f'Lab(Index(Recall({token}, 0)))',False)
    absent(app,*[f'Lab(Index(Recall({token}, {i})))' for i in (1,2,3)])
    app.shot('index-exact')
    find(app,f'Lab(Index(Search({token}, true)))')
    find(app,f'Lab(Index(Recall({token}, 1)))',False)
    absent(app,f'Lab(Index(Recall({token}, 2)))',f'Lab(Index(Recall({token}, 3)))')
    app.shot('index-related')
    find(app,f'Lab(Index(Recall({token}, 1)))')
    app.key('escape')
    app.key('escape')
    find(app,'Lab(Go(Source(0)))')
    app.shot('index-selected')
    app.key('escape')
    find(app,'Lab(Clear)')
    app.clear_layers()
    enter()
    find(app,f'Lab(Index(Forget({token})))')
    absent(app,'Lab(Index(Search(','Lab(Index(Forget(')
    token=build()
    app.clear_layers()
    app.click('Show(Create)',0)
    app.state(lambda s:s['focus']=='Some(Name)')
    app.type('相近记忆隔离')
    app.key('enter')
    app.state(lambda s:s['env']!=original['env'] and s['ws']!=original['ws'])
    tool(app,'Ai')
    find(app,'Lab(Go(Materials))')
    absent(app,'Lab(Index(','Lab(Draft(Recall(')
    app.clear_layers()
    app.click('Space('+str(original['ws'])+')',0)
    app.state(lambda s:s['ws']==original['ws'] and s['env']==original['env'])
    enter()
    absent(app,'Lab(Index(Search(','Lab(Index(Forget(')
    token=build()
    app.clear_layers()
    exclude_fixture(app,True)
    enter()
    absent(app,'Lab(Index(Search(','Lab(Index(Forget(')
    denied=review()
    app.click(denied,2)
    wait(lambda:not visible(app,'Lab(Index(Pause(',2),8,'excluded index still running')
    time.sleep(.7)
    absent(app,'Lab(Index(Search(','Lab(Index(Forget(')
    app.shot('index-excluded')
    assert len(pins())==4 and notes()==all_notes
    assert not model.requests and not model.gets and not model.writes
    app.report('memory-index-pass',pinned=4,selected=3,paused=True,exact=1,related=1,
               excluded_pins=1,cleared=True,scope_revoked=True,blocked=True,
               notes_preserved=True,network_model_requests=0)

def switch_stream(app,site,model):
    """T43: inspect the real preview, apply, undo, and finish one active stream."""
    init=start(app,site)
    initial=init['style']
    other='Elegant' if initial=='Lumen' else 'Lumen'
    question='中途切换风格，保留中文问题与所选原文'
    provider=add_connection(app,model.base,'fixture-switch')
    find(app,f'Lab(Provider(Select({provider})))')
    text(app,'Question',question)
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))',False)
    find(app,'Lab(Compose)')
    confirm(app,model)
    stop=find(app,'Lab(Result(Stop(',False)
    study=int(re.search(r'Stop\((\d+),',stop).group(1))
    assert 'ZHIDOC' in model.requests[0]['text'] and question in model.requests[0]['text']
    app.clear_layers()
    def unchanged():
        state=app.state()
        for key in ('ws','active','env','doc','tabs'):
            assert state[key]==init[key],key
        assert len(model.requests)==1 and not model.cancels
        assert site.count('owner:')==1
    def tasks(style):
        tool(app,'Tasks')
        find(app,f'Lab(Cancel({study}))',False)
        assert app.state()['style']==style
        unchanged()
        app.shot('90-task-'+style)
        app.clear_layers()
    def theme(cmd):
        tool(app,'Theme')
        find(app,'Decor('+cmd+')')
    theme('Style')
    app.state(lambda s:s['theme']['unsaved'] and s['trial'] and s['theme']['style']==other)
    unchanged()
    app.shot('91-stream-preview')
    find(app,'Decor(Discard)')
    app.clear_layers()
    app.state(lambda s:not s['trial'] and s['style']==initial)
    tasks(initial)
    theme('Style')
    find(app,'Decor(Commit)')
    app.state(lambda s:not s['trial'] and not s['writing_prefs'] and s['style']==other)
    app.clear_layers()
    tasks(other)
    theme('Undo')
    app.state(lambda s:not s['trial'] and not s['writing_prefs'] and s['style']==initial)
    app.clear_layers()
    tool(app,'Ai')
    find(app,'Lab(Go(Source(0)))',False)
    assert dict(app.state()['draft_lengths']).get('Question')==len(question)
    find(app,f'Lab(Go(Answer({study}, 0)))')
    find(app,stop,False)
    unchanged()
    model.gate.set()
    find(app,f'Lab(Result(Note({study}, 0)))')
    saved=wait(lambda:sql(app,'select body from records where kind=3'),8,'lost streamed result')
    assert len(saved)==1 and 'fixture-switch' in saved[0][0] and '雪山图书馆位于杭州。' in saved[0][0]
    unchanged()
    app.shot('92-stream-finished')
    app.report('switch-stream-pass',start=initial,visited=other,restored=True,
               cancelled_preview=True,same_study=True,query_length=len(question),
               requests=len(model.requests),saved_notes=len(saved),page_loads=site.count('owner:'))

def save_race(app,site,model):
    start(app,site)
    provider=add_connection(app,model.base,'fixture-alpha')
    find(app,f'Lab(Provider(Select({provider})))')
    text(app,'Question','核对仅保存一次')
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))',False)
    find(app,'Lab(Compose)')
    confirm(app,model)
    label=find(app,'Lab(Result(Note(',False)
    database=(app.root/'library.sqlite3').resolve(strict=True)
    # Do not hold a lock on anything except this run's just-created
    # synthetic database, and never apply any edits from the test process.
    assert database.parent==app.root.resolve() and database.is_relative_to(ROOT_QA.resolve())
    assert database.is_relative_to(app.folder.resolve()) and not database.is_symlink()
    assert not sql(app,'select id from records where kind=3')
    guard=sqlite3.connect(database.as_uri()+'?mode=rw',uri=True,timeout=1,isolation_level=None)
    try:
        guard.execute('BEGIN IMMEDIATE')
        start_time=time.monotonic()
        app.click(label,2,pause=.092)
        app.click(label,2,pause=.094)
        assert not guard.execute('select id from records where kind=3').fetchall()
    finally:
        guard.rollback()
        guard.close()
    elapsed=time.monotonic()-start_time
    assert elapsed<.380,'timing no longer inside the application write timeout'
    wait(lambda:sql(app,'select id from records where kind=3'),5,'no committed answer')
    app.shot('93-one-answer')
    # A saved answer must not masquerade as a saved full research task.
    # The archive receipt also proves all earlier storage jobs have finished.
    assert not sql(app,'select id from records where kind=6')
    find(app,'Lab(Result(Save(')
    wait(lambda:sql(app,'select id from records where kind=6'),5,'no committed task')
    notes=sql(app,'select id from records where kind=3')
    app.report('save-race',attempts=2,committed=len(notes),millis=round(1000*elapsed),
               requests=len(model.requests))
    assert len(notes)==1 and len(model.requests)==1
    assert len(sql(app,'select id from records where kind in (3,6)'))==2
    app.report('save-race-pass',answers=1,tasks=1,requests=len(model.requests))

def narrow_portal(app,site):
    """Transfer a real source and its unsent question into the smallest tool window."""
    init=start(app,site)
    target=[init['ws'],init['env'],init['active'],init['doc']]
    question='待核对的中文草稿'
    suffix='，独立窗口续写。'

    def check(mode,expected):
        def matches(s):
            p=s.get('panel')
            return (p and p['state']==mode and p['target']==target
                and any(field=='Question' and n==len(expected) for field,n in s['draft_lengths']))
        s=app.state(matches,8)
        app.report('draft-surface',mode=mode,window=s['window'],target=target,size=s['size'],
                   scroll=s['panel']['scroll'],characters=len(expected))
        return s

    text(app,'Question',question)
    find(app,'Lab(Draft(Grab(Page)))')
    find(app,'Lab(Go(Source(0)))',False)
    before=check('Near',question)
    app.click('Panel(Hold)',2)
    assert check('Held',question)['web']==before['web']
    app.click('Dock(Right)',1)
    assert check('Side',question)['web'][0][1][2]<before['web'][0][1][2]
    app.click('Float',1)
    parent=app.state(lambda s:not s['panel'] and s['web']==before['web'])
    assert not any(name=='Question' for name,_ in parent['draft_lengths'])
    try:
        child=app.switch_window(2)
        assert child['form']=='Panel' and child['web']==[] and child['owner_window']==1
        check('Child',question)
        app.shot('94-research-window')
        app.resize(374,342)
        small=check('Child',question)
        assert all(abs(a-b)<2 for a,b in zip(small['size'][2:],[374,342],strict=True))
        app.shot('95-research-small')
        visible_inputs={a:r[3] for _,a,r,d in small['hits'] if d==2 and a.startswith('Lab(Draft(Grab(')}
        app.report('small-research-inputs',heights=visible_inputs)
        assert all(visible_inputs.get('Lab(Draft(Grab('+name+')))',0)>=31
                   for name in ('Page','Selection','Tables','Screen'))
        find(app,'Focus(Question)')
        app.state(lambda s:s['focus']=='Some(Question)')
        app.key('end')
        app.type(suffix)
        check('Child',question+suffix)
        find(app,'Lab(Go(Source(0)))')
        app.shot('96-source-small')
        find(app,'Lab(Back)')
        check('Child',question+suffix)
        app.click('Panel(Merge)',2)
    finally:
        app.switch_window(1)
    check('Side',question+suffix)
    app.click('Undock',1)
    assert check('Near',question+suffix)['web']==init['web']
    find(app,'Lab(Go(Source(0)))',False)
    app.shot('97-research-merged')
    assert site.count('owner:')==1 and not sql(app,'select id from records where kind in (3,6)')
    app.report('portal-pass',target=target,sites=1,model_calls=0)

def capabilities(app,site,model):
    start(app,site)
    identity=add_connection(app,model.base,'fixture-alpha')
    for kind in ['ToolCall','LongContext']:
        find(app,f'Lab(Provider(Test({identity}, {kind})))')
        if kind=='LongContext':
            find(app,'Lab(Draft(Page(1)))')
        confirm(app,model)
        find(app,f'Lab(Provider(Test({identity}, {kind})))',False)
        app.shot('probe-'+kind)
    assert len(model.requests)==2 and model.gets==0
    assert [r['stream'] for r in model.requests]==[False,True]
    assert not any('ZHIDOC' in r['text'] for r in model.requests)
    assert len(model.requests[1]['text'])>16000
    app.report('capability-delivery',declaration_only=True,synthetic_only=True,requests=len(model.requests))

def web_shortcuts(app,site):
    start(app,site)
    find(app,'Lab(Go(Websites))')
    find(app,'Lab(Provider(SiteEdit(None)))')
    text(app,'Lab(38)','测试网页')
    text(app,'Lab(39)','https://example.invalid/')
    find(app,'Lab(Provider(SiteSave))')
    find(app,'Lab(Provider(SiteOpen(',False)
    app.shot('web-shortcut')
    find(app,'Lab(Provider(SiteEdit(Some(')
    find(app,'Lab(Provider(SiteRemove(')
    find(app,'Lab(Draft(Grab(Selection)))')
    find(app,'Lab(Go(Source(0)))')
    find(app,'Lab(Draft(SaveSelection(')
    wait(lambda:sql(app,'select count(*) from records where kind=3')[0][0],8,'missing selected answer')
    body=sql(app,'select body from records where kind=3')[0][0]
    assert '雪山图书馆位于杭州。' in body
    app.report('web-shortcut-pass',edited=True,removed=True,selected_answer_chars=len(body),clipboard_write=False)

def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--flow',choices=['local','research','compare','cancel','translate','rules','workflow','watch','packages','local-model','local-page','capabilities','web','study30','switch','save-race','portal','policy','memory','parallel','light-component','memory-index','restricted','export','ground','vision'],default='research')
    p.add_argument('--elegant',action='store_true')
    p.add_argument('--osr',action='store_true')
    p.add_argument('--resume-paused')
    a=p.parse_args()
    folder=Path(tempfile.mkdtemp(prefix='lab-'+a.flow+'-',dir=ROOT_QA))
    recovery=None
    if a.resume_paused:
        import psutil
        from research import state_json
        from verify_once import checked
        assert a.flow=='light-component' and ROOT_QA.name=='light-component'
        style='elegant' if a.elegant else 'lumen'
        assert re.fullmatch('lab-'+style+'-[a-z0-9_]{8}',a.resume_paused)
        base=ROOT_QA.parent.parent
        prior=(base/a.resume_paused).resolve(strict=True)
        assert prior.parent==base and prior!=ROOT_QA.parent
        old=json.loads((prior/'evidence.ndjson').read_text(encoding='utf8').splitlines()[0])
        assert old['hashes']['zhi_ui.dll']==checked(a.src/'zhi_ui.dll')
        [recovery]=(prior/'light-component').glob('lab-light-component-*')
        assert recovery.resolve(strict=True)==recovery
        previous=[json.loads(r) for r in (recovery/'events.ndjson').read_text(encoding='utf8').splitlines()]
        assert any(x['name']=='component-paused' and x['bytes']>0 for x in previous)
        assert previous[-1]['name']=='exit'
        previous_pid=next(x['pid'] for x in reversed(previous) if x['name']=='start')
        assert not psutil.pid_exists(previous_pid)
        if previous[-1]['code']!=0:
            assert previous[-2]['name']=='abnormal-close'
            assert any(x.get('file')=='component-resume-error.png' for x in previous)
        profile=recovery/'profile'/'Default'
        assert profile.resolve(strict=True)==profile
        assert (profile/'library.sqlite3').resolve(strict=True).parent==profile
        config=state_json(Session(a.src,recovery,a.osr))
        assert not config['providers'] and len(config['workspaces'])==1
        addresses={t['url'] for t in config['tabs']}-{'zhi://newtab'}
        [address]=addresses
        Site.old_fixture_port=int(re.fullmatch(r'http://127\.0\.0\.1:(\d{5})/first',address).group(1))
        assert 34000<=Site.old_fixture_port<45000
    with Site('ALPHA') as site,local_model() as model:
        if a.flow in ('translate','watch'):fixture(site)
        if a.flow=='study30':batch_pages(site)
        if a.flow=='memory-index':recall_pages(site)
        if a.flow=='restricted':protected_fixture(site)
        if a.flow=='local-page':local_page_fixture(site,a.elegant)
        if a.flow=='export':export_fixture(site)
        if a.flow=='vision':vision_fixture(site)
        session=Session(a.src,recovery or folder,a.osr,args=[site.url+'/first'])
        if recovery:
            session.folder=folder
            session.file=folder/'events.ndjson'
            session.paused_root=recovery/'profile'/'Default'
            session.report('resume-owned-profile',prior=a.resume_paused)
        with session as app:
            run(a,app,site,model)

def activate_elegant(app):
    # The style switch is painted after the first CEF surface. Under a cold
    # build and high load the default four-second button wait can lapse on
    # the very same frame that exposes the popup.
    app.state(lambda s:s["doc"]>0 and not s["loading"] and s["web"],23)
    if app.state()["style"]!="Elegant":
        app.click("Tool(Style)")
        ready=app.state(lambda s:s["style"]=="Elegant" or any(
            a=="Pick(Style)" and d>0 for _,a,_,d in s["hits"]),15)
        if ready["style"]!="Elegant":app.click("Pick(Style)")
        app.state(lambda s:s["style"]=="Elegant",15)
    app.clear_layers()

def run(a,app,site,model):
        app.resize(1360,830)
        if a.elegant:
            activate_elegant(app)
        if a.flow=='local':local(app,site)
        elif a.flow=='cancel':cancellation(app,site,model)
        elif a.flow=='translate':translation(app,site,model)
        elif a.flow=='rules':rules(app,site)
        elif a.flow=='workflow':workflow(app,site)
        elif a.flow=='watch':monitor(app,site)
        elif a.flow=='packages':packages(app,site,model)
        elif a.flow=='light-component':light_component(app,site,model)
        elif a.flow=='local-model':real_model(app,site,model)
        elif a.flow=='local-page':real_page_model(app,site,model)
        elif a.flow=='capabilities':capabilities(app,site,model)
        elif a.flow=='study30':study30(app,site,model)
        elif a.flow=='switch':switch_stream(app,site,model)
        elif a.flow=='policy':policy_stream(app,site,model)
        elif a.flow=='memory':memory(app,site,model)
        elif a.flow=='memory-index':memory_index(app,site,model)
        elif a.flow=='restricted':restricted(app,site,model)
        elif a.flow=='parallel':parallel(app,site,model)
        elif a.flow=='export':export_report(app,site,model)
        elif a.flow=='ground':ground(app,site,model)
        elif a.flow=='vision':vision(app,site,model)
        elif a.flow=='portal':narrow_portal(app,site)
        elif a.flow=='save-race':save_race(app,site,model)
        elif a.flow=='web':web_shortcuts(app,site)
        else:research(app,site,model,a.flow=='compare')
        app.clear_layers()
        if a.flow in ('rules','workflow','watch','local','packages','local-model','local-page','web','portal','light-component'):
            assert not model.requests and not model.gets
        assert not model.writes
        assert not site.count('click') and not site.count('wheel')
        app.report('completed',flow=a.flow,style=app.state()['style'],model_calls=len(model.requests),
                   document_clicks=site.count('click')+site.count('open:'),document_scrolls=site.count('wheel'))

def batch_pages(site):
    """Thirty distinct, same-origin CEF pages. No account or remote URL."""
    site.files={}
    for i in range(1,31):
        path='/first' if i==1 else '/sample'+str(i)
        link=(f'<a href="/sample{i+1}" target="_blank" rel="noopener">打开下一份资料</a>'
              if i<30 else '<p>最后一份资料</p>')
        html=f"""<!doctype html><meta charset="utf-8"><title>馆藏样本 {i:02}</title>
<style>body{{font:20px Microsoft YaHei UI;margin:0}}a{{display:block;width:260px;height:94px;
background:#175269;color:white;padding:18px}} p,h1{{margin:24px}}</style>
{link}<h1>馆藏样本 {i:02}</h1><p>雪山图书馆位于杭州。</p><p>ZHISOURCE_{i:02}</p>
<script>
function eventMark(k){{ fetch('/event?q='+k+':{i}',{{keepalive:true}}).catch(()=>{{}}); }}
eventMark('owner');
addEventListener('click',e=>eventMark(e.target.tagName==='A'?'open':'click'));
addEventListener('wheel',()=>eventMark('wheel'));
</script>"""
        site.files[path]=(html.encode(),"text/html; charset=utf-8")

def study30(app,site,model):
    from verify_once import available_memory
    def ready():return app.state(lambda s:s['doc']>0 and not s['loading'] and s['web'],15)
    state=ready()
    tabs={state['active']}
    for i in range(1,30):
        if available_memory()<1024**3:raise RuntimeError('insufficient room for another page')
        wait(lambda:site.count('owner:')==i,6,'missing page '+str(i))
        app.web_click(state['active'],64,39)
        state=app.state(lambda s:s['active'] not in tabs and s['doc']>0 and
            not s['loading'] and any(p[0]==s['active'] for p in s['web']),14)
        tabs.add(state['active'])
    wait(lambda:site.count('owner:')==30,6,'missing final page')
    assert len(tabs)==30 and site.count('open:')==29
    start(app,site)
    first=add_connection(app,model.base,'fixture-alpha')
    find(app,f'Lab(Provider(Select({first})))')
    second=add_connection(app,model.base,'fixture-limited')
    app.key('escape')
    find(app,f'Lab(Provider(Toggle({second})))')
    find(app,'Lab(Overview)')
    text(app,'Question','核对三十份馆藏样本的馆址')
    find(app,'Lab(Go(Materials))')
    chosen=set()
    for _ in range(75):
        s=app.state()
        option=next((a for _,a,r,d in s['hits'] if a.startswith('Lab(Draft(Toggle(')
                     and a not in chosen and d==2 and r[3]>=23),None)
        if option:
            app.click(option,2)
            chosen.add(option)
            if len(chosen)==30:break
        else:
            x,y,w,h=s['popup']
            app.wheel(x+w*.45,y+h*.59,-2)
    app.report('page-selection',opened=len(tabs),selected=len(chosen))
    assert len(chosen)==30
    find(app,'Lab(Draft(Batch))',limit=45)
    find(app,'Lab(Go(Source(29)))',False,limit=55)
    assert not model.requests
    app.shot('80-thirty-selected')
    find(app,'Lab(Compose)',limit=48)
    def send():
        n=len(model.requests)
        label=find(app,'Lab(Confirm(',False,limit=52)
        assert len(model.requests)==n
        app.shot('81-batch-'+str(n))
        app.click(label,2)
    send()
    wait(lambda:len(model.requests)==2,10,'missing one recipient')
    expected={f'ZHISOURCE_{i:02}' for i in range(1,31)}
    assert {r['model'] for r in model.requests}=={'fixture-alpha','fixture-limited'}
    assert all(set(re.findall(r'ZHISOURCE_\d{2}',r['text']))==expected for r in model.requests)
    assert all(r['text']==model.requests[0]['text'] for r in model.requests)
    find(app,'Lab(Go(Evidence(',False)
    app.shot('82-original')
    switch=next(a for _,a,r,d in app.state()['hits'] if d==2 and
                a.startswith('Lab(Go(Answer(') and a.endswith(', 1)))'))
    app.click(switch,2)
    find(app,'Lab(Result(Retry(',False)
    app.shot('83-limited')
    assert len(model.requests)==2
    find(app,'Lab(Result(Retry(')
    send()
    wait(lambda:len(model.requests)==3,10,'missing explicit retry')
    find(app,'Lab(Go(Evidence(',False)
    assert [r['model'] for r in model.requests].count('fixture-alpha')==1
    assert model.requests[-1]['model']=='fixture-limited'
    assert all(r['text']==model.requests[0]['text'] and not r['cookie'] and not r['credential']
               for r in model.requests)
    app.shot('84-recovered')
    assert not site.blocked and site.count('owner:')==30
    app.report('batch-pass',sources=30,retries=1,same_input=True,
               user_opened_links=29,other_actions=0,other_recipient_retries=0)

def fixture(site,edition='第一版',locked=False):
    """HTML and the DOM observer are owned by this isolated loopback site."""
    page="""<!doctype html><meta charset=utf-8><title>受控文字样本</title>
<style>body{font:20px 'Microsoft YaHei UI';margin:36px 64px}p{line-height:1.6}</style>
<main><p id="one">雪山图书馆位于杭州。</p><p id="two">更新说明 · %EDITION%</p>
<form><label>ZHIFIELD <input value="ZHIVALUE"></label>%LOCK%</form>
<code>ZHICODE</code><span hidden>ZHIHIDDEN</span></main>
<script>
const emit=q=>fetch('/event?q='+encodeURIComponent(q)).catch(()=>{});
const n=document.getElementById('one'),other=document.getElementById('two');
const orig=n.textContent;
const range=document.createRange();
range.selectNodeContents(n);
getSelection().removeAllRanges();getSelection().addRange(range);
new MutationObserver(()=>{
 if(n.textContent===orig && other.textContent.startsWith('更新说明'))emit('restored');
 else if(n.textContent.startsWith(orig)&&n.textContent.includes('ZHITRANS'))emit('bilingual');
 else if(n.textContent.startsWith('ZHITRANS')&&other.textContent.startsWith('ZHITRANS'))emit('translated');
 else emit('unexpected');
}).observe(document.querySelector('main'),{subtree:true,characterData:true});
document.addEventListener('click',()=>emit('click'));
document.addEventListener('wheel',()=>emit('wheel'));
emit('owner:%EDITION%');
</script>"""
    page=page.replace('%EDITION%',edition).replace('%LOCK%','<input type=password>' if locked else '')
    site.files={'/first':(page.encode(),'text/html; charset=utf-8')}

def translation(app,site,model):
    start(app,site)
    token=add_connection(app,model.base,'fixture-alpha')
    find(app,f'Lab(Provider(Select({token})))')
    app.clear_layers()
    tool(app,'Translate')
    find(app,'Lab(Translate(Language(2)))')
    find(app,'Lab(Translate(Preview))')
    find(app,'Lab(CancelPreview)')
    assert model.batches==[]
    find(app,'Lab(Translate(Preview))')
    confirm(app,model)
    apply=find(app,'Lab(Translate(Apply(',False)
    assert apply.endswith(', true)))')
    assert model.batches==[['雪山图书馆位于杭州。']]
    assert not site.count('bilingual')
    app.click(apply,2)
    wait(lambda:site.count('bilingual')==1,5,'selected range not updated')
    app.shot('30-bilingual')
    find(app,'Lab(Translate(Restore))')
    wait(lambda:site.count('restored')==1,5,'failed to restore selected text')
    find(app,'Lab(Translate(Scan(false)))')
    find(app,'Lab(Translate(Preview))')
    confirm(app,model)
    find(app,'Lab(Translate(Apply(',False)
    apply=next(a for _,a,r,d in app.state()['hits']
               if a.startswith('Lab(Translate(Apply(') and a.endswith(', false)))') and d==2)
    assert model.batches[1]==['雪山图书馆位于杭州。','更新说明 · 第一版']
    assert all(x not in r['text'] for r in model.requests
               for x in ['ZHIFIELD','ZHIVALUE','ZHIHIDDEN','ZHICODE','127.0.0.1'])
    app.click(apply,2)
    wait(lambda:site.count('translated')==1,5,'body was not translated')
    app.shot('31-translated')
    find(app,'Lab(Translate(Restore))')
    wait(lambda:site.count('restored')==2,5,'failed to restore body')
    assert len(model.requests)==2 and site.count('unexpected')==0
    app.report('translate-pass',selected=1,body=2,restores=2,sensitive_sent=False)

def monitor(app,site):
    start(app,site)
    app.clear_layers()
    tool(app,'Tasks')
    prefix='Lab(Activity(Watch('
    find(app,prefix+'Open')
    find(app,prefix+'New(60)')
    find(app,prefix+'Preview')
    assert not sql(app,'select body from records where kind=5')
    app.shot('40-baseline-preview')
    find(app,prefix+'Start')
    def source():
        return sql(app,'select body,version from records where kind=5 order by id desc limit 1')
    body,version=wait(source,8,'watch baseline missing')[0]
    assert '第一版' in body and version==1
    find(app,'Lab(Go(WatchDetail(')
    find(app,prefix+'Baseline(')
    app.shot('41-baseline')
    app.key('escape')
    def reload(edition,locked=False):
        before=app.state()['doc']
        fixture(site,edition,locked)
        find(app,prefix+'Reload(')
        wait(lambda:site.count('owner:'+edition)==1,8,'expected one refresh')
        app.state(lambda s:s['doc']!=before and not s['loading'],8)
        time.sleep(1.8)
        app.clear_layers()
        tool(app,'Tasks')
        find(app,'Lab(Go(WatchDetail(')
    reload('第二版')
    find(app,prefix+'SaveDelta(')
    def notes():return sql(app,'select body from records where kind=3 order by id desc limit 1')
    note=wait(notes,5,'change note missing')[0][0]
    assert '第一版' in note and '第二版' in note and source()[0]==(body,version)
    app.shot('42-delta')
    find(app,prefix+'Accept(')
    wait(lambda:source()[0][1]==2,5,'new baseline not accepted')
    assert '第二版' in source()[0][0]
    reload('验证页面',True)
    find(app,prefix+'Check(',False)
    assert not visible(app,prefix+'Accept(')
    assert '第二版' in source()[0][0] and source()[0][1]==2
    app.shot('43-login-required')
    find(app,prefix+'Unfollow(')
    assert source()[0][1]==2
    assert len([e for e in site.events if e['path']=='/first'])==3
    app.report('watch-pass',manual_refreshes=2,first_version=1,last_version=2,
               login_changed_source=False,baseline_preserved=True,diff_note=True)

def rules(app,site):
    start(app,site)
    app.clear_layers()
    tool(app,'Rules')
    prefix='Lab(Activity(Rule('
    find(app,prefix+'New')
    find(app,prefix+'Flip')
    find(app,prefix+'Save')
    find(app,'Lab(Go(RuleTrial))')
    find(app,prefix+'ThisPage',False)
    app.shot('50-trial')
    assert not visible(app,prefix+'Restore')
    find(app,prefix+'ThisPage')
    app.shot('51-applied')
    app.key('escape');app.key('escape')
    find(app,prefix+'Restore')
    find(app,'Lab(Activity(Pause))')
    find(app,'Lab(Go(RuleTrial))')
    app.shot('52-paused')
    assert not visible(app,prefix+'ThisPage')
    app.key('escape')
    find(app,'Lab(Activity(Pause))')
    fixture_path=app.folder/'rules-v4.json'
    fixture_path.write_text(json.dumps({'version':1,'paused':False,'items':[
        {'id':'first','name':'另一条缩放','kind':'zoom','match':'127.0.0.1','enabled':True,
         'priority':100,'value':'125'}]},ensure_ascii=False),encoding='utf-8')
    text(app,'Lab(13)',str(fixture_path))
    find(app,prefix+'Import')
    app.shot('53-disabled-import')
    find(app,prefix+'ConfirmImport')
    find(app,prefix+'Enable(',False)
    toggles=[a for _,a,r,d in app.state()['hits'] if d==2 and a.startswith(prefix+'Enable(')]
    assert len(toggles)==2 and any(a.startswith(prefix+'Enable(true,') for a in toggles)
    find(app,prefix+'Undo')
    find(app,prefix+'Enable(',False)
    assert sum(a.startswith(prefix+'Enable(') for _,a,r,d in app.state()['hits'] if d==2)==1
    assert site.count('owner:')==1
    app.report('rules-pass',applied_once=True,restore=True,paused=True,imported_enabled=False)

def workflow(app,site):
    init=start(app,site)
    app.clear_layers()
    tool(app,'Tasks')
    find(app,'Lab(Go(Workflows))')
    prefix='Lab(Activity(Flow('
    find(app,prefix+'Start')
    text(app,'Lab(37)',site.url+'/next')
    find(app,prefix+'Pair')
    find(app,prefix+'Trial')
    app.shot('60-plan')
    find(app,prefix+'Save(')
    assert site.count('owner:')==1 and app.state()['tabs']==init['tabs']
    find(app,prefix+'Dispatch(')
    app.state(lambda s:len(s['web'])==2 and s['tabs']==init['tabs']+1,10)
    wait(lambda:site.count('owner:')==2,8,'second page absent')
    app.shot('61-paired')
    app.clear_layers()
    tool(app,'Tasks')
    find(app,'Lab(Go(Workflows))')
    find(app,prefix+'Saved(')
    find(app,prefix+'Dispatch(')
    find(app,prefix+'Continue(',False)
    assert app.state()['tabs']==init['tabs']+1 and site.count('owner:')==2
    app.key('escape')
    for i,title in enumerate(['Weekly','Release']):
        find(app,prefix+title)
        find(app,prefix+'SaveReport(')
        wait(lambda:len(sql(app,'select body from records where kind=3'))==i+1,6,'report missing')
        app.shot('62-'+title)
        find(app,'Lab(Go(Workflows))')
    reports=sql(app,'select title,body from records where kind=3 order by id')
    assert reports[0][0]=='每周收藏整理' and reports[1][0]=='项目发布前检查'
    assert '检查 2 页' in reports[1][1] and site.count('owner:')==2
    app.report('workflow-pass',trial_page_requests=0,saved=True,repeated_open=0,
               separate_pages=2,local_reports=len(reports))

def packages(app,site,model):
    """Read-only inventory. Review and dismiss a package without fetching it."""
    start(app,site)
    base=model.base.removesuffix('/v1')
    identity=add_connection(app,base,'fixture-alpha:local',True)
    app.key('escape')
    find(app,'Lab(Package(Open))')
    for name in ['Light','Standard','Large']:
        find(app,'Lab(Go(PackageDetails('+name+')))')
        app.shot('70-package-'+name)
        app.key('escape')
    inventory=f'Lab(Package(Review(Light, Inventory({identity}))))'
    find(app,inventory)
    find(app,'Lab(Package(Confirm(',False)
    app.key('escape')
    assert model.inventory==[] and model.writes==[]
    find(app,inventory)
    find(app,'Lab(Package(Confirm(')
    wait(lambda:len(model.inventory)==2,8,'missing local inventory')
    find(app,'Lab(Go(Service('+str(identity)+')))',False)
    app.shot('71-inventory')
    find(app,'Lab(Go(Service('+str(identity)+')))')
    find(app,f'Lab(Provider(Model({identity}, 0,',False)
    assert model.inventory==[('/api/tags',False,False),('/api/ps',False,False)]
    assert not model.writes and not model.requests and not model.gets
    app.report('inventory-pass',models=1,review_cancel_calls=0,
               calls=[row[0] for row in model.inventory],writes=0,credentials=False)

@contextmanager
def managed_ollama(private_empty=False):
    """Opt-in only. No external endpoint, cache downloads or shared daemon."""
    from codex_probe import FLAGS
    from fetch_model import MODEL
    helper=Path(__file__).with_name('ollama_probe.py')
    process=subprocess.Popen([sys.executable,'-X','utf8',str(helper),'--serve','240',
                              *(['--private-empty'] if private_empty else [])],
        cwd=helper.parent,creationflags=FLAGS,stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,text=True,encoding='utf-8')
    owned=None
    try:
        for line in process.stdout:
            event=json.loads(line)
            if event.get('phase')=='start':
                folder=(ROOT_QA/event['run']).resolve()
                if folder.parent!=ROOT_QA.resolve() or not folder.name.startswith('ollama-'):
                    raise RuntimeError('unexpected QA fixture directory')
                owned=folder
            if event.get('phase')=='ready':
                if not owned or event['run']!=owned.name or event['model']!=(None if private_empty else MODEL):
                    raise RuntimeError('unexpected service identity')
                if not re.fullmatch(r'http://127\.0\.0\.1:[0-9]{2,5}',event['endpoint']):
                    raise RuntimeError('expected isolated loopback service')
                yield event
                return
        raise RuntimeError('isolated model did not start')
    finally:
        if owned:(owned/'STOP').touch()
        try:
            out,_=process.communicate(timeout=18)
        except subprocess.TimeoutExpired:
            # Closing this exact helper also closes its kill-on-close job.
            process.terminate()
            process.wait(5)
            raise
        if process.returncode!=0:raise RuntimeError('isolated model did not close cleanly')
        if owned:
            events=[json.loads(s) for s in (owned/'evidence.ndjson').read_text(encoding='utf-8').splitlines()]
            assert any(e.get('phase')=='stopped' and e.get('port_closed') for e in events)
            assert events[-1]['phase']=='complete'

def light_component(app,site,model):
    """Opt-in release gate. Real HTTPS download and isolated import. No inference."""
    from ollama_probe import get
    from verify_once import checked,available_memory
    import psutil,shutil
    digest='74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db'
    size=491400032
    item='zhi-qwen-'+digest[:16]+':q4km'
    restarting=hasattr(app,'paused_root')
    if restarting:assert app.root.resolve()==app.paused_root
    else:assert app.root.resolve().is_relative_to(ROOT_QA.resolve())
    assert available_memory()>=2*1024**3 and shutil.disk_usage(app.root).free>=2*1024**3
    checked(app.src/'zhi_ui.dll',('读取限速约'.encode(),))
    checked(app.src/'zhi_ui.dll',(b'/repo?Revision=master&FilePath=',))
    checked(app.src/'zhi_ui.dll',(b'ZhiBrowser/5.0',))
    original=start(app,site)
    project=app.root/'Models'/f"w{original['ws']}-e{original['env']}"
    final=project/'qwen2.5-0.5b-instruct-q4_k_m.gguf'
    part=final.with_name(final.name+'.zhi-part')
    if restarting:
        assert project.resolve(strict=True)==project and part.resolve(strict=True)==part
        before=part.stat().st_size
        assert 0<before<size and not final.exists()
        app.report('partial-retained',bytes=before,sha256=checked(part))
    else:
        assert not project.exists()
        before=0
    cancel='Lab(Package(Cancel('
    confirm='Lab(Package(Confirm('
    def details():
        find(app,'Lab(Go(PackageDetails(Light)))')
    def review(operation):
        find(app,'Lab(Package(Review(Light, '+operation+')))')
        return find(app,confirm,False)
    def idle():
        wait(lambda:not visible(app,cancel,2),60,'unfinished component action')
        time.sleep(.55)
    def size_of(p):
        try:return p.stat().st_size
        except FileNotFoundError:return 0
    def run_fetch():
        tag=review('Fetch')
        t=time.monotonic()
        app.click(tag,2)
        return t
    find(app,'Lab(Go(Services))')
    find(app,'Lab(Package(Open))')
    details()
    review('Fetch')
    app.shot('component-scope')
    app.key('escape')
    assert size_of(part)==before
    t=run_fetch()
    try:
        wait(lambda:visible(app,cancel,2),6,'fetch did not start')
        while size_of(part)<before+2*1024**2 and time.monotonic()-t<50:
            time.sleep(.3)
        find(app,cancel,False,limit=1)
        app.shot('component-downloading')
        find(app,cancel)
        idle()
        paused=size_of(part)
        assert before<paused<size and not final.exists(),paused
        assert (paused-before)/(time.monotonic()-t)<2.2*1024**2
    except Exception:
        app.shot('component-start-error')
        raise
    first_hash=checked(part)
    file_number=part.stat().st_ino
    app.shot('component-paused')
    app.report('component-paused',bytes=paused,sha256=first_hash,seconds=round(time.monotonic()-t,2))
    app.clear_layers()
    app.close()
    assert app.proc.returncode==0
    app.start()
    app.resize(1360,830)
    app.state(lambda s:s['ws']==original['ws'] and s['env']==original['env']
              and s['style']==original['style'] and not s['loading'],12)
    tool(app,'Ai')
    find(app,'Lab(Go(Services))')
    find(app,'Lab(Package(Open))')
    details()
    assert size_of(part)==paused and checked(part)==first_hash and not visible(app,cancel,2)
    app.shot('component-preserved')
    t=run_fetch()
    last_progress=0
    try:
        wait(lambda:visible(app,cancel,2),6,'resume did not start')
        while not final.exists():
            elapsed=time.monotonic()-t
            if not visible(app,cancel,2) and elapsed>1:
                # The QA snapshot can be temporarily unavailable during its
                # atomic replacement. A missing read is not a failed job.
                current=size_of(part)
                time.sleep(1)
                if not final.exists() and current==size_of(part):
                    state=app.state(lambda s:s['popup'] and s['hits'])
                    if not any(a.startswith(cancel) for _,a,_,d in state['hits'] if d==2):
                        raise RuntimeError('resume ended without a verified file')
            if elapsed>870:raise TimeoutError('slow model source')
            if elapsed-last_progress>20:
                app.report('component-progress',bytes=size_of(part),seconds=round(elapsed,2))
                last_progress=elapsed
            time.sleep(.5)
    except Exception:
        app.shot('component-resume-error')
        raise
    idle()
    elapsed=time.monotonic()-t
    assert (size-paused)/elapsed<2.2*1024**2
    assert final.stat().st_ino==file_number and size_of(final)==size and not part.exists()
    assert checked(final)==digest
    app.shot('component-installed')
    app.report('component-verified',size=size,sha256=digest,seconds=round(elapsed,2),
               average_mib_s=round((size-paused)/elapsed/1024**2,3),same_file=True)
    details()
    app.click(review('Verify'),2)
    idle()
    app.shot('component-checked')
    app.clear_layers()
    tool(app,'Ai')
    assert available_memory()>=2*1024**3
    with managed_ollama(private_empty=True) as server:
        port=int(server['endpoint'].split(':')[-1])
        daemon=psutil.Process(server['pid'])
        def bound():
            return daemon.is_running() and any(c.status=='LISTEN' and c.laddr==('127.0.0.1',port)
                                              for c in daemon.net_connections(kind='tcp'))
        def catalog():
            assert bound(),'isolated endpoint identity changed'
            return get(port,'/api/tags')['models']
        assert catalog()==[]
        identity=add_connection(app,server['endpoint'],item,True)
        app.key('escape')
        find(app,'Lab(Package(Open))')
        details()
        tag=review(f'Import({identity})')
        app.shot('component-import-scope')
        assert catalog()==[]
        app.click(tag,2)
        idle()
        app.shot('component-imported')
        imported=catalog()
        assert len(imported)==1 and imported[0]['name']==item and imported[0]['size']>=size
        assert get(port,'/api/ps')['models']==[]
        assert checked(ROOT_QA/server['run']/'empty-models'/'blobs'/('sha256-'+digest))==digest
        details()
        tag=review('Remove')
        app.shot('component-remove-scope')
        assert final.exists()
        app.key('escape')
        assert final.exists()
        app.click(review('Remove'),2)
        wait(lambda:not final.exists(),10,'owned component not removed')
        idle()
        app.shot('component-removed')
        assert catalog()==imported and not list(project.iterdir())
        assert get(port,'/api/ps')['models']==[] and not model.requests
    app.report('light-component-pass',size=size,resume=paused,checked=True,imported=item,
               server=server['run'],uninstalled=True,stopped=True,inference=0)

def real_model(app,site,model):
    """Real GUI inference against the preverified offline 0.5B cache."""
    start(app,site)
    with managed_ollama() as server:
        identity=add_connection(app,server['endpoint'],server['model'],True)
        find(app,f'Lab(Provider(Discover({identity})))')
        find(app,f'Lab(Provider(Model({identity}, 0,',False)
        find(app,f'Lab(Provider(Select({identity})))')
        text(app,'Question','用阿拉伯数字回答，一加一等于几？只输出一个数字。')
        find(app,'Lab(Compose)')
        find(app,'Lab(CancelPreview)')
        find(app,'Lab(Compose)')
        find(app,'Lab(Confirm(')
        wait(lambda:not visible(app,'Lab(Result(Stop(',2),95,'local model did not finish')
        find(app,'Lab(Result(Note(')
        def saved():return sql(app,'select body from records where kind=3 order by id desc limit 1')
        answer=wait(saved,8,'missing local answer')[0][0]
        assert '已完成' in answer and '已收到服务响应' in answer and not model.requests and not model.inventory
        # The report header also contains the model name and its version
        # digits. Check the actual answer only, not "qwen2.5" or the time.
        body=answer.split('已收到服务响应',1)[1].split('\n\n',1)[1].strip()
        assert re.fullmatch(r'2[.。]?',body), 'unexpected response from the local inference fixture'
        app.shot('72-real-model')
        app.report('local-model-result',model=server['model'],run=server['run'],
                   note_chars=len(answer),contains_expected_digit='2' in body)
    app.report('local-model-stopped',closed=True)

def real_page_model(app,site,model):
    initial=start(app,site)
    with managed_ollama() as server:
        def actual_posts():
            rows=(ROOT_QA/server['run']/'server.log').read_text(encoding='utf8',errors='replace')
            return [s for s in rows.splitlines() if 'POST' in s and '/api/chat' in s]
        identity=add_connection(app,server['endpoint'],server['model'],True,temperature=0)
        find(app,f'Lab(Provider(Discover({identity})))')
        find(app,f'Lab(Provider(Model({identity}, 0,',False)
        find(app,f'Lab(Provider(Select({identity})))')
        question='请根据本页回答本届展览的场馆名称。只用原文中的四个汉字回答。'
        assert site.museum not in question
        text(app,'Question',question)
        find(app,'Lab(Draft(Grab(Page)))')
        find(app,'Lab(Go(Source(0)))',False)
        find(app,'Lab(Compose)')
        app.shot('73-page-preview')
        find(app,'Lab(CancelPreview)')
        assert not actual_posts() and not model.requests
        find(app,'Lab(Compose)')
        find(app,'Lab(Confirm(')
        app.clear_layers()
        wait(actual_posts,100,'no response on the isolated service')
        assert len(actual_posts())==1 and '| 200 |' in actual_posts()[0]
        tool(app,'Ai')
        result=find(app,'Lab(Go(Answer(')
        task=int(re.search(r'Answer\((\d+),',result).group(1))
        find(app,f'Lab(Result(Note({task}, 0)))')
        rows=wait(lambda:sql(app,'select body from records where kind=3'),8,'missing local answer')
        assert len(rows)==1
        report=rows[0][0]
        assert '已完成' in report and '已收到服务响应' in report
        # Split off the service, provenance, question and source. A direct
        # substring search in the full report would pass for an empty answer.
        result,source=report.split('\n## 本轮来源\n',1)
        body=result.split('已收到服务响应',1)[1].split('\n\n',1)[1].strip().split('\n- 结论第',1)[0].split('\n- 本机复核',1)[0].strip()
        other='青瓷山馆' if site.museum=='青黛书舍' else '青黛书舍'
        assert site.museum in body and other not in body and len(body)<=140
        assert site.museum in source and site.url+'/first' in source
        state=app.state()
        assert all(state[k]==initial[k] for k in ('active','env','ws','doc'))
        assert site.count('owner:')==1 and len(actual_posts())==1
        assert not model.requests and not model.gets and not model.inventory
        app.shot('74-page-answer')
    app.report('local-page-pass',actual_requests=1,preview_requests=0,guess=site.museum,
               answer_verified=True,source_verified=True,saved_notes=1,document_loads=1,
               model=server['model'],run=server['run'],temperature=0,closed=True)

if __name__=='__main__':main()
