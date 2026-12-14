"""T07 and T29 using only CEF's portable keyboard and mouse interfaces.

The renderer receives actual trusted composition events from its own IME
pipeline. These observations supplement, but do not replace, native TSF/IME
candidate-window tests. The isolated fixture emits no typed form value.
"""
import json
import time
from urllib.parse import urlsplit
from advanced import current_doc

PAGE=b"""<!doctype html><meta charset=utf-8><title>input-ready</title>
<style>body{margin:0;font:18px/1.4 sans-serif;min-height:200vh}
form,input,a{display:block;margin:0;height:64px;width:275px}
input{box-sizing:border-box}a{height:56px;line-height:56px}form{margin-bottom:12px}</style>
<form action=/input-never><input autofocus autocomplete=off></form>
<a id=plain href=/input-peek>Peek</a><a id=owned href=/input-never>Site priority</a>
<script>
const el=document.querySelector('input'),mark=t=>document.title=t;
let composing=false;
el.addEventListener('focus',()=>mark('focused'));
el.addEventListener('compositionstart',e=>{
  composing=e.isTrusted;
  mark('start:'+composing);
});
el.addEventListener('compositionend',e=>{
  composing=false;mark('end:'+e.isTrusted+':'+(el.value==='\\u96ea'));
});
document.querySelector('form').addEventListener('submit',e=>{
 e.preventDefault();mark('unexpected-submit')
});
el.addEventListener('keydown',e=>{
 if([16,17,18].includes(e.keyCode))return;
 mark('key:'+e.keyCode+':'+e.isTrusted+':'+e.isComposing+':'+composing);
 if(composing||e.keyCode===13||e.keyCode===27||e.altKey||e.ctrlKey)e.preventDefault()
});
owned.addEventListener('click',e=>{
 e.preventDefault();mark('handled:'+e.isTrusted+':'+e.altKey)
});
// Keep the default system menu disabled regardless of the gesture result.
document.addEventListener('contextmenu',e=>e.preventDefault());
document.addEventListener('wheel',e=>{
 mark('wheel:'+e.isTrusted+':'+e.buttons+':'+e.defaultPrevented+':'+Math.sign(e.deltaY))
},{passive:true});
</script>"""


def palette(night=False):
    theme='background:#17233d;color:white' if night else 'background:white;color:#182332'
    return ("""<!doctype html><meta charset=utf-8><link rel=icon href="data:,">
    <style>body{%THEME%;font:16px sans-serif}img,video,canvas,picture{filter:opacity(.8)}</style>
    <main>Reading test
    <picture><img src="data:image/gif;base64,R0lGODlhAQABAAAAACw="></picture>
    <video width="80" height="40"></video><canvas width="32" height="32"></canvas></main>
    <script>
    const original=[...document.querySelectorAll('picture,img,video,canvas')].map(el=>getComputedStyle(el).filter);
    let last='';
    function changes(){
      const same=[...document.querySelectorAll('picture,img,video,canvas')].every((el,i)=>getComputedStyle(el).filter===original[i]);
      const light=getComputedStyle(document.body).backgroundColor;
      const state=light==='rgb(27, 26, 25)'?'applied':light==='rgb(23, 35, 61)'?'native':'light';
      const name='colors:'+state+':'+same+':'+getComputedStyle(document.documentElement).filter;
      if(last!==name){document.title=name;last=name}
    }
    new MutationObserver(changes).observe(document.head,{childList:true});
    changes();
    </script>""").replace('%THEME%',theme).encode()


def probe(d,summary,ui,site):
    port=urlsplit(site).port
    def send(slot):
        d.read()
        start=len(d.events)
        seq=d.seq
        f=d.run/'fixture.tmp'
        f.write_bytes(b'fixture:'+json.dumps([tab,slot,port]).encode())
        f.rename(d.run/f'{seq}.cmd')
        d.seq+=1
        result=d.wait('submitted',match=lambda e:e.get('seq')==seq,start=start)
        assert not result['error'],result
        return start
    def title(start,prefix):
        return d.wait('title',tab,lambda e:e['data']['title'].startswith(prefix),
                      timeout=5,start=start)['data']['title']
    report=summary['portable_input']={}
    for tab,name in ((1,'native'),(2,'osr')):
        row=report[name]={}
        d.navigate(tab,site+'/input-fixture/'+str(tab))
        doc=current_doc(d,tab)
        start=len(d.events)
        d.command('shortcuts',tab=tab,keys=[])
        d.wait('shortcuts',tab,start=start,timeout=4)
        d.command('peek_mode',tab=tab,alt_click=True,escape=True,elegant=tab==2,menu=list(range(10)))
        d.wait('peek_mode',tab,lambda e:e['data']['alt_click'],start=start)
        d.page(tab,'capture',event='capture')
        ui.web_click(tab,51,26)
        start=send(2)
        d.wait('shortcut',tab,lambda e:e['data']['key']=='w',start=start,timeout=4)
        row['ctrl_w_before']=True
        start=send(1)
        title(start,'start:true')
        row['composition']=True
        for slot,key in ((2,87),(4,13),(3,27)):
            serial=send(slot)
            marker=title(serial,'key:')
            assert marker in (f'key:{key}:true:true:true','key:229:true:true:true'),marker
            row[str(key)]=marker
        end=send(5)
        # CDP insertText in some Chromium versions creates an untrusted
        # compositionend even when compositionstart and all keys were trusted.
        # Record the distinction and separately require the exact committed
        # character and normal shortcut recovery.
        row['commit']=title(end,'end:')
        assert row['commit'].endswith(':true'),row
        time.sleep(.18)
        d.read()
        bad=[e for e in d.events[start:] if e.get('tab')==tab and
             (e['kind'] in ('shortcut','peek_escape','closed','navigating') or
              e['kind']=='title' and e['data']['title']=='unexpected-submit')]
        assert not bad,bad
        assert current_doc(d,tab)==doc
        # A real Ctrl+W chord begins with a distinct Control key. This
        # also covers a trusted non-composing event after a missing IME end.
        send(16)
        d.page(tab,'capture',event='capture')
        start=len(d.events)
        valid=[(2,'w'),(9,'s'),(10,'1'),(12,'tab'),(13,'f6'),(15,'o')]
        for slot,key in valid:
            serial=send(slot)
            data=d.wait('shortcut',tab,lambda e:e['data']['key']==key,start=serial,timeout=5)['data']
            assert data['ctrl']==(key!='f6') and data['alt']==(key=='1') and data['shift']==(key=='s')
        send(11)
        send(14)
        d.page(tab,'capture',event='capture')
        assert [e['data']['key'] for e in d.events[start:] if e.get('tab')==tab and
                e['kind']=='shortcut']==[key for _,key in valid]
        row['restored']=[key for _,key in valid]
        chords=['ctrl+1','ctrl+9','alt+1','alt+9','alt+left','alt+right',
                'ctrl+pageup','ctrl+pagedown','ctrl+k','ctrl+alt+9','ctrl+shift+tab']
        row['extra_chords']=[]
        page_keys=['ctrl+r','ctrl+shift+r','alt+home','ctrl+f','ctrl+=','ctrl+-','ctrl+0','f11',
                   'ctrl+p','ctrl+u','f12','ctrl+shift+i','ctrl+shift+j','alt+d','f5','ctrl+l']
        for slot,chord in [*enumerate(chords,start=17),*enumerate(page_keys,start=38)]:
            serial=send(slot)
            data=d.wait('shortcut',tab,start=serial,timeout=5)['data']
            actual='+'.join([key for key in ('ctrl','alt','shift') if data[key]]+[data['key']])
            assert actual==chord,(actual,chord)
            row['extra_chords'].append(actual)
        start=send(7)
        title(start,'handled:true:true')
        d.page(tab,'capture',event='capture')
        assert not any(e.get('tab')==tab and e['kind']=='peek' for e in d.events[start:])
        start=send(6)
        peek=d.wait('peek',tab,start=start,timeout=5)['data']
        assert peek['url']==site+'/input-peek' and peek['x']>=0 and peek['y']>=0,peek
        d.page(tab,'capture',event='capture')
        assert sum(e.get('tab')==tab and e['kind']=='peek' for e in d.events[start:])==1
        assert current_doc(d,tab)==doc
        row['peek']=[peek['x'],peek['y']]
        def codes(serial):
            d.page(tab,'capture',event='capture')
            return [e['data']['code'] for e in d.events[serial:] if e.get('tab')==tab and e['kind']=='gesture']
        serial=len(d.events)
        d.command('gestures',tab=tab,enabled=True)
        d.wait('gestures',tab,lambda e:e['data']['enabled'],start=serial)
        d.page(tab,'capture',event='capture')
        serial=send(28)
        assert codes(serial)==['RD']
        for slot in (29,30,31):
            cancelled=send(slot)
            assert codes(cancelled)==[]
        send(35)
        send(36)
        assert codes(serial)==['RD','back','forward']
        for slot,sign in [(32,-1),(33,1)]:
            start=send(slot)
            try:
                marker=title(start,'wheel:')
                assert marker=='wheel:true:2:true:'+str(sign),marker
                d.page(tab,'capture',event='capture')
            finally:send(34)
        row['gestures']=codes(serial)
        assert row['gestures']==['RD','back','forward','wheel_up','wheel_down'],row
        assert not any(e['kind'] in ('shortcut','peek_escape','navigating','context')
                       and e.get('tab')==tab for e in d.events[serial:])
        d.command('gestures',tab=tab,enabled=False)
        d.wait('gestures',tab,lambda e:not e['data']['enabled'],start=serial)
        assert codes(send(28))==[]
        assert current_doc(d,tab)==doc
        start=len(d.events)
        d.command('cuts',tab=tab,blocked=False,holes=[[140,0,290,94,16]])
        d.wait('clipped',tab,lambda e:not e['data']['blocked'],start=start)
        before=send(37)
        assert title(before,'wheel:')=='wheel:true:0:false:1'
        scrolled=d.wait('activity',tab,lambda e:e['data']['scroll']>0,start=before,timeout=6)
        row['nonmodal_wheel']=scrolled['data']['scroll']
        start=len(d.events)
        d.command('cuts',tab=tab,blocked=False,holes=[])
        d.wait('clipped',tab,lambda e:not e['data']['blocked'],start=start)
        d.navigate(tab,site+'/palette-light','colors:light:true:none')
        for enabled in [True,False]:
            start=len(d.events)
            data=d.page(tab,'dark',enabled=enabled)
            assert data['dark']==enabled and not data.get('native'),data
            assert title(start,'colors:')=='colors:'+('applied' if enabled else 'light')+':true:none'
        d.navigate(tab,site+'/palette-night','colors:native:true:none')
        start=len(d.events)
        data=d.page(tab,'dark',enabled=True)
        assert data.get('native') and data['dark'],data
        d.page(tab,'dark',enabled=False)
        d.page(tab,'capture',event='capture')
        assert not any(e['kind']=='title' and e.get('tab')==tab and
                       e['data']['title']!='colors:native:true:none' for e in d.events[start:])
        row['palette']=['applied','restored','native unchanged']
    assert not any(r['path'] in ('/input-never','/input-peek') for r in summary['requests'])
    summary['checks']+=['native + OSR trusted preedit blocks Ctrl+W, Enter and Escape from host; isolated composition commits once',
                       'shortcuts recover after commit, AltGr and edit commands remain in document',
                       'site-owned Alt+click honored; ordinary Alt+click emits one Peek without navigation',
                       'tab and workspace chords plus Ctrl+K and Alt+Left/Right route exactly in both modes',
                       'web navigation, display, print, source, DevTools and address key combinations reach host once',
                       'direction, back, forward and wheel gestures; cancel by Esc, leave or overlong stroke; disabled is silent',
                       'native + OSR trusted wheel accepted outside nonmodal status hole',
                       'independent page colors, restore, native dark preservation and unmodified media filters']
