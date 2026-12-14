"""Local T09 fixtures. Both video and audio use synthetic silent samples.

The live track comes from a detached canvas. EME only attaches an empty
Clear Key MediaKeys object to the generated unencrypted WebM. No key request,
license, encrypted sample, camera, microphone or speaker is involved.
"""
from advanced import current_doc,invoke

CASES={'/t09-'+key:key for key in ('sound','pair','pip','denied','drop','bad','live','eme','plain')}


def page(mode):
    html="""<!doctype html><meta charset=utf-8><title>loading</title>
    <style>button{display:block;width:220px;height:48px}video{display:block;width:240px;height:136px}</style>
    <button id=act type=button>Fixture</button>
    <main><article>Ordinary local sample text for tests.</article></main>
    <script>
    (async()=>{
      const mode='CASE';
      const make=which=>{
        const el=document.createElement(which);
        el.muted=true;el.loop=true;el.playsInline=true;
        document.body.append(el);return el;
      };
      const url='/pattern.webm?case='+mode;
      const vid=make(mode==='sound'?'audio':'video');
      vid.addEventListener('error',()=>document.title='failed:'+vid.error.code);
      const loaded=el=>new Promise(resolve=>el.addEventListener('loadedmetadata',resolve,{once:true}));
      if(mode==='bad'||mode==='drop'){
        vid.src=mode==='bad'?'/t09-codec.webm':'/t09-offline.webm';
        act.onclick=()=>{vid.src=url;vid.play().then(()=>document.title='retried')};
        return;
      }
      if(mode==='live'||mode==='eme'||mode==='plain'){
        vid.src=url;await loaded(vid);
        const other=make('video');
        if(mode==='plain'){
          document.body.append(Object.assign(document.createElement('input'),{type:'password'}));
          void navigator.requestMediaKeySystemAccess;
          void MediaStream;
          document.title='normal';
          return;
        }
        if(mode==='eme'){
          try{
            const access=await navigator.requestMediaKeySystemAccess('org.w3.clearkey',[
              {initDataTypes:['webm'],videoCapabilities:[{contentType:'video/webm; codecs="vp8"'}]}]);
            await other.setMediaKeys(await access.createMediaKeys());
          }catch(err){document.title='no-eme:'+err.name;return}
          other.src=url;await loaded(other);
          document.title='guarded';
          return;
        }
        const canvas=document.createElement('canvas');
        canvas.width=160;canvas.height=90;
        const ctx=canvas.getContext('2d');
        const media=canvas.captureStream(12);
        other.srcObject=media;
        let frame=0;
        const clock=setInterval(()=>{
          ctx.fillStyle=frame++%2?'#1632ac':'#edf5fa';
          ctx.fillRect(0,0,canvas.width,canvas.height);
        },85);
        await loaded(other);
        other.pause();
        document.title='guarded';
        act.onclick=()=>{
          clearInterval(clock);media.getTracks().forEach(t=>t.stop());
          other.srcObject=null;document.title='ended'
        };
        return;
      }
      vid.disablePictureInPicture=mode==='denied';
      vid.addEventListener('enterpictureinpicture',()=>document.title='pip-in');
      vid.addEventListener('leavepictureinpicture',()=>document.title='pip-out');
      vid.src=url;
      if(mode==='sound'){
        await loaded(vid);document.title='sound-ready';
        vid.addEventListener('timeupdate',()=>{
          if(vid.currentTime>0.45)document.title='sound-moving'
        });
        return;
      }
      await vid.play();
      if(mode==='pair'){
        const sound=make('audio');
        sound.src=url;
        act.onclick=()=>sound.play().then(()=>document.title='both-moving');
        sound.addEventListener('pause',()=>document.title='sound-off');
        vid.addEventListener('pause',()=>document.title='video-off');
      }
      document.title='ready';
    })().catch(err=>document.title='failed:'+err.name)
    </script>"""
    return html.replace('CASE',mode).encode()


def protection(d,summary,ui,site,tab,mode):
    start=len(d.events)
    d.navigate(tab,site+'/t09-'+mode)
    title=d.wait('title',tab,lambda e:e['data']['title'].startswith(
        ('guarded','no-eme:','failed:')),start=start)['data']['title']
    if mode=='eme' and title.startswith('no-eme:'):
        return title
    assert title=='guarded',(tab,mode,title)
    doc=current_doc(d,tab)
    d.wait('protection',tab,lambda e:e['doc']==doc and e['data']['restricted'],start=start)
    before=d.page(tab,'playback',command='inspect')
    assert before['media_index']==1 and before['media_count']==2 and before['protected_media'],before
    assert not before['selected_playing'] and not before['playing'],before
    for op,params in [('capture',{}),('screenshot',dict(full=True)),
                      ('region',dict(x=0,y=0,width=12,height=14)),
                      ('translate_scan',dict(selection=False)),
                      ('media_position',dict(index=1,duration=5,position=2)),
                      ('media_prefs',dict(volume=.2,rate=1.8,subtitle=0)),
                      ('picture_in_picture',{}),
                      ('playback',dict(command='follow'))]:
        d.page(tab,op,event='error',**params)
    d.script(tab,site,"document.title='unauthorized'",event='error')
    symbol=d.run/f'guard-{tab}-{mode}.pdf'
    invoke(d,tab,'save_pdf','error',path=str(symbol))
    assert not symbol.exists()
    start=len(d.events)
    d.command('grant',tab=tab,doc=doc,lease=79213+tab,ttl_ms=5000,write=False)
    d.wait('error',tab,start=start)
    assert not any(e['kind']=='granted' and e['tab']==tab for e in d.events[start:])
    v=dict(parent=ui.parent,x=590*(tab-1),y=80,width=580,height=530,visible=False)
    d.command('place',tab=tab,viewport=v)
    assert not invoke(d,tab,'suspend','suspend')['closing']
    d.command('place',tab=tab,viewport={**v,'visible':True})
    assert d.page(tab,'media',rate=-1,volume=.4)['volume']==40
    if mode=='live':
        start=len(d.events)
        ui.web_click(tab,44,31)
        d.wait('title',tab,lambda e:e['data']['title']=='ended',start=start)
        d.wait('protection',tab,lambda e:e['doc']==doc and not e['data']['restricted'],start=start)
        assert not d.page(tab,'playback',command='inspect')['protected_media']
        d.page(tab,'capture',event='capture')
    return 'protected'


def probe(d,summary,ui,site,offline):
    report=summary['playback']={}
    for tab,name in ((1,'native'),(2,'osr')):
        row=report[name]={}
        start=len(d.events)
        d.navigate(tab,site+'/t09-sound','sound-ready')
        d.page(tab,'playback',command='play')
        d.wait('title',tab,lambda e:e['data']['title']=='sound-moving',start=start)
        assert d.page(tab,'playback',command='pause')['selected_playing'] is False
        d.navigate(tab,site+'/t09-pair','ready')
        ui.web_click(tab,40,32)
        d.wait('title',tab,lambda e:e['data']['title']=='both-moving',start=start)
        state=d.page(tab,'playback',command='inspect')
        assert state['media_index']==2 and state['selected_playing'],state
        d.page(tab,'playback',command='pause_others')
        d.wait('title',tab,lambda e:e['data']['title']=='video-off',start=start)
        assert not d.page(tab,'playback',command='pause')['playing']
        row.update(audio_progress=True,last_direct_player=2)
        for case in ('drop','bad'):
            start=len(d.events)
            offline.add('/t09-offline.webm')
            try:
                d.navigate(tab,site+'/t09-'+case,'failed:')
            finally:
                offline.discard('/t09-offline.webm')
            err=d.page(tab,'playback',command='inspect')
            row[case]=err['media_error']
            assert 1<=err['media_error']<=4 and not err['playing'],err
            ui.web_click(tab,57,37)
            d.wait('title',tab,lambda e:e['data']['title']=='retried',start=start)
            resumed=d.page(tab,'playback',command='inspect')
            assert not resumed['media_error'] and resumed['playing'],resumed
        d.navigate(tab,site+'/t09-denied','ready')
        d.page(tab,'picture_in_picture',event='error')
        assert not d.page(tab,'playback',command='inspect')['pip']
        d.navigate(tab,site+'/t09-pip','ready')
        check_pip(d,ui,tab,row)
        for mode in ('live','eme'):
            row[mode]=protection(d,summary,ui,site,tab,mode)
        d.navigate(tab,site+'/t09-plain','normal')
        assert d.page(tab,'capture',event='capture')['login_required']
        d.page(tab,'screenshot',event='screenshot',full=False)
        assert not d.page(tab,'playback',command='inspect')['protected_media']
        d.script(tab,site,"document.title='explicitly permitted'")
        row['ordinary_restored']=True
    req=[r for r in summary['requests'] if r['path'].startswith('/t09-')]
    assert req and all(r['route'] in ('A','B') and r['cookie']=='id='+r['route'] for r in req),req
    summary['checks']+=['native + OSR silent Opus time progression, dual playback and explicit pause others',
      'codec and disconnected source each surface a real media error; manual retry on same route',
      'site PiP refusal; native PiP window dimensions, manual retention, automatic pair return',
      'live track in paused secondary player blocks capture, scripts, Agent, preferences and sleep; ordinary page recovers']
    if all(row['eme']=='protected' for row in report.values()):
        summary['checks'].append('empty Clear Key attachment to a second local sample triggers the same restrictions')


def check_pip(d,ui,tab,row):
    start=len(d.events)
    request=d.seq+7000
    d.command('page',tab=tab,doc=current_doc(d,tab),lease=0,request=request,
              action=dict(op='picture_in_picture'))
    reply=d.wait(None,tab,lambda e:e.get('request')==request,start=start)
    if reply['kind']=='error' and tab==2:
        row['osr_pip_error']=reply['data']['message']
        assert '画中画' in row['osr_pip_error'],reply
        assert not d.page(tab,'playback',command='inspect')['pip']
        return
    assert reply['kind']=='result' and reply['data']['pip'],reply
    d.wait('title',tab,lambda e:e['data']['title']=='pip-in',start=start)
    active=d.wait('activity',tab,lambda e:e['data']['pip'] and e['data']['pip_width']>0,start=start)
    row['manual_pip']=[active['data'][f'pip_{dim}'] for dim in ('width','height')]
    assert d.page(tab,'playback',command='return')['pip']
    assert not d.page(tab,'picture_in_picture')['pip']
    d.wait('title',tab,lambda e:e['data']['title']=='pip-out',start=start)
    ui.web_click(tab,55,32)
    start=len(d.events)
    assert d.page(tab,'playback',command='follow')['pip']
    d.wait('title',tab,lambda e:e['data']['title']=='pip-in',start=start)
    assert not d.page(tab,'playback',command='return')['pip']
    d.wait('title',tab,lambda e:e['data']['title']=='pip-out',start=start)
    row['follow_return']=True
