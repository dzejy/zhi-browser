"""Read-only measurements of synthetic WGC frames. See colorimeter.py."""
import numpy as np
import math

# IEC sRGB luminance. Lookup avoids allocating a float RGB copy per 4K frame.
v=np.arange(256,dtype=np.float32)/255
LINEAR=np.where(v<=.04045,v/12.92,((v+.055)/1.055)**2.4)
def luma(field):
    return LINEAR[field[:,:,0]]*.2126+LINEAR[field[:,:,1]]*.7152+LINEAR[field[:,:,2]]*.0722
def ratio(a,b):return round(float((a+.05)/(b+.05)),3)
def core(area,light=True):
    L=luma(area).ravel()
    count=min(max(4,int(len(L)*.005)),max(4,int(len(L)*.02)))
    # Compact text: suppress the occasional snowflake or single isolated pixel.
    values=np.partition(L,-count)[-count:] if light else np.partition(L,count)[:count]
    ink=float(np.median(values))
    backing=float(np.percentile(L,75 if light else 25))
    score=ratio(ink,backing) if light else ratio(backing,ink)
    return dict(ratio=score,stroke=round(ink,5),backing=round(backing,5),size=[area.shape[1],area.shape[0]])
def array(im,nodes):
    root=next(v for v in nodes if v['id']=='zhi.window')
    _,_,width,height=root['r']
    left=(im.width-width)//2
    top=(im.height-height)//2
    assert 0<=left<=14 and 0<=top<=14,(left,top)
    return np.asarray(im.convert('RGB'))[top:top+height,left:left+width,:]
def where(nodes,id):
    return next(v['r'] for v in nodes if v['id']==id or v['id'].startswith(id+'.'))
def sample(im,nodes):
    x=array(im,nodes)
    h,w=x.shape[:2]
    links={}
    colors=[]
    for v in nodes:
        if v['id'].startswith('zhi.link.') and not v['off']:
            a,b,c,d=map(round,v['r'])
            # The test includes visible whole links. A partially visible last
            # row on a short or narrow viewport is counted outside this sample.
            if d<30 or c<50:continue
            patch=x[b+round(.13*d):b+round(.87*d),a+6:a+c-5]
            s=core(patch)
            rgb=np.median(patch.reshape(-1,3),axis=0)
            s['median']=[round(n) for n in rgb]
            links[v['id']]=s
            colors.append(s['median'])
    assert links
    sx,sy,sw,sh=map(round,where(nodes,'zhi.field.home'))
    first=x[sy+4:sy+sh-4,sx+5:sx+min(300,sw-4)]
    addr=list(map(round,where(nodes,'zhi.field.address')))
    a,b,c,d=addr
    cfg=x[b+4:b+d-4,a+5:a+min(c-3,263)]
    right=bool(float(luma(cfg).mean())<.5)
    return dict(links=links,home=core(first),address=core(cfg,right),
        minimum=min(s['ratio'] for s in links.values()),
        median=[round(n,2) for n in np.median(np.asarray(colors),axis=0).tolist()],
        size=[w,h])
def focus(im,nodes):
    raw=array(im,nodes)
    ax,ay,aw,ah=map(round,where(nodes,'zhi.focus-home'))
    x,y,w,h=map(round,where(nodes,'zhi.field.home'))
    # The glass search capsule and adjacent Z button share the same top.
    line=luma(raw[ay-4:ay+10,x+w//5:x+w*3//4])
    bars=np.median(line,axis=1)
    return dict(y=ay,trace=[round(float(s),4) for s in bars],ratio=ratio(bars.max(),np.median(bars[-4:])))
