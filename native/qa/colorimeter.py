"""Rendered contrast samples from WGC frames and UIA geometry.
This is not OCR and not an assertion of contrast for every glyph. Use the
brightest 0.5% or the top 4 pixel cores as the full-stroke proxy. The upper
quartile estimates the bright side of the immediate composited backing, not
the wallpaper. Inspect all outliers. Only reads the test application's HWND.
"""
from gallery import *
from io import BytesIO
import numpy as np
from PIL import Image
import math

from optics import sample,focus,array,where

def run_group(seed,label,style,rgb,bright,strong,solid,glass,row,huge):
    pic=BytesIO()
    Image.new("RGB",(150,100),rgb).save(pic,format='JPEG',quality=94)
    key=hashlib.sha256(pic.getvalue()).hexdigest()
    def profile(d):
        p=d['prefs']
        p.update(style=style,system=False,contrast=strong,solid=solid,dark=not bright,paused=True,snow=0,banks=0,
                 reduced=True,wallpaper=key,glass=glass,accent_rgb=0xf8f9fa if bright else 0x010304)
    app=seed.prepare(label,profile)
    folder=app.root/'Appearance'
    folder.mkdir(exist_ok=True)
    (folder/(key+'.jpg')).write_bytes(pic.getvalue())
    with app:
        app.resize(1440,832)
        app.item('zhi.field.home',timeout=14)
        dpi=u.GetDpiForWindow(app.hwnd)/96
        row.update(scale=dpi,key=key)
        time.sleep(.52)
        items=app.save_access('home')
        im=app.shot('home')
        buf=array(im,items)
        a,b,c,d=map(round,where(items,'zhi.focus-home'))
        swatch=[round(float(v)) for v in np.median(buf[b:b+d,50:100,:].reshape(-1,3),axis=0)]
        assert max(abs(u-v) for u,v in zip(swatch,rgb))<=70,(swatch,rgb)
        row.update(home=sample(im,items),swatch=swatch)
        app.operate("zhi.field.home")
        app.type("冬日研究资料")
        im=app.shot('type')
        row.update(focus=focus(im,items),entered=sample(im,items)['home'])
        if huge:
            app.resize(3840/dpi,2085/dpi)
            items=app.save_access('full')
            im=app.shot('full')
            row['large']=sample(im,items)
            assert row['large']['size']==[3840,2085]
    p=record(app.root/'library.sqlite3')['prefs']
    assert all(p[k]==v for k,v in [('style',style),('contrast',strong),('dark',not bright),('wallpaper',key),('solid',solid)])
    checks={key:s['ratio'] for key,s in row['home']['links'].items()}
    checks.update(address=row['home']['address']['ratio'],hint=row['home']['home']['ratio'],typed=row['entered']['ratio'])
    row['below']={k:v for k,v in checks.items() if v<4.5}
    if row['focus']['ratio']<3:row['below']['focus']=row['focus']['ratio']
    if len(row['home']['links'])!=54:row['below']['count']=len(row['home']['links'])
def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--all',action='store_true')
    a=p.parse_args()
    seed=Seed(a.src,a.run)
    result=dict(build=seed.build,start=stamp(),program=str(seed.src),driver=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        groups=[],delta={})
    settings=[('black',(0,0,0),False,False,False,100),('white',(255,255,255),False,False,False,100)]
    if a.all:
        settings.extend([('bright',(255,255,255),True,False,False,40),('contrast',(215,113,36),False,True,False,120),
                         ('solid',(35,104,199),True,False,True,100),('warm',(223,135,89),True,False,False,100),
                         ('cool',(42,143,225),True,False,False,100)])
    for style in ('Lumen','Elegant'):
        by={}
        for name,rgb,bright,strong,solid,glass in settings:
            label=style+'-'+name
            row=by[name]=dict(name=label,background=rgb,style=style,strong=strong,solid=solid,bright=bright,glass=glass)
            result['groups'].append(row)
            try:
                run_group(seed,label,style,rgb,bright,strong,solid,glass,row,a.all and name=='warm')
                print(label,row['home']['minimum'],row['home']['home']['ratio'],row['entered']['ratio'],row['focus']['ratio'],row['below'],flush=True)
            except Exception:
                row['error']=traceback.format_exc()
                print(label,row['error'],flush=True)
            save(a.run/'report.json',result)
        for a0,b0 in [('black','white'),('warm','cool')]:
            if not all(i in by and 'home' in by[i] for i in (a0,b0)):continue
            l,r=[by[i]['home'] for i in (a0,b0)]
            delta=np.linalg.norm(np.asarray(l['median'])-np.asarray(r['median']))
            result['delta'][style+'-'+a0+'-'+b0]=round(float(delta),2)
    result['end']=stamp()
    result['pass']=sum('error' not in r and not r.get('below') for r in result['groups'])
    save(a.run/'report.json',result)
    assert result['pass']==len(result['groups']) and min(result['delta'].values())>5
if __name__=='__main__':main()
