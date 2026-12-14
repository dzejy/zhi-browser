// This realm is separate from installed scripts. Picking consumes one native
// mouse gesture, and returns only a bounded selector. No DOM object crosses IPC.
async function zhiTools(args) {
  'use strict';
  const {action:a, lease, url}=args;
  const failure=message=>({ok:false,message});
  if (lease!=='0'||location.href!==url||top!==self) return failure("请重新核对页面和授权");
  const state=globalThis.__zhiPage;
  if (!state) return failure("请刷新后重试");
  if((a.op==='media_prefs'||a.op==='media_position'||a.command==='follow'||
      (a.op==='picture_in_picture'&&!document.pictureInPictureElement)||
      a.op==='tune'||a.op==='pick_at')&&(args.restricted||state.restricted()))
    return failure("已保留网页原状态。请手动控制通话或受保护媒体");
  const fields='input:not([type=hidden]),textarea,select,[contenteditable],[role=textbox],form';
  const controls='iframe,object,embed,canvas,button,input,'+fields;
  const protectedElement=el=>!el||el===document.head||el===document.body||el===document.documentElement||
    !!el.closest(controls)||!!el.querySelector(fields);
  const allowedSelector=s=>s.length<=240&&/^[a-z0-9#._>: ()-]+$/i.test(s)&&
    !/^(:root|body|html)$/i.test(s.trim())&&!/::|:(before|after|first-line|first-letter|visited|autofill)\b/i.test(s);
  if(a.op==='pick_at') {
    const el=document.elementFromPoint(a.x,a.y);
    if(protectedElement(el)) return failure("请选择普通网页内容，表单和嵌入页面不能直接隐藏");
    let chain='';
    for(let node=el;node&&node!==document.body;node=node.parentElement){
      if(!/^[a-z][a-z0-9-]*$/i.test(node.localName)) break;
      let item=node.localName;
      if(/^[a-z_][a-z0-9_-]{0,48}$/i.test(node.id)) item='#'+node.id;
      else {
        let n=1;
        for(let p=node.previousElementSibling;p;p=p.previousElementSibling) if(p.localName===item)n++;
        item+=':nth-of-type('+n+')';
      }
      chain=item+(chain?' > '+chain:'');
      if(!allowedSelector(chain))break;
      const match=document.querySelectorAll(chain);
      if(match.length===1&&match[0]===el){
        // Do not replace the site's inline style or its own animations. Keep
        // the highlight still and transient, including for reduced motion.
        try{
          const color=matchMedia('(forced-colors:active)').matches?'Highlight':'#9964ff';
          const ring={outline:'3px solid '+color,outlineOffset:'-3px'};
          el.animate([ring,ring],{duration:1600,fill:'none'});
        }catch{}
        return {ok:true,selector:chain};
      }
    }
    return failure("没有找到短且唯一的路径，可手工填写选择器");
  }
  if(a.op==='tune') {
    if(!Array.isArray(a.hidden)||a.hidden.length>32||a.width>1800||a.size>48||
        !/^[\p{L}\p{N} -]{0,64}$/u.test(a.font)) return failure("排版范围无效");
    const rules=[];
    let missing=0,found=0;
    const apply=(selector,preview)=>{
      if(!allowedSelector(selector))throw new Error();
      const all=document.querySelectorAll(selector);
      if(all.length>2000||[...all].some(protectedElement))throw new Error();
      if(!all.length)missing++;
      if(preview)found=all.length;
      // A dynamic site can add a form inside a previously ordinary card.
      // Re-evaluate the safety exclusions in CSS as the document changes.
      const target=':is('+selector+'):where(:not(html,body,head,'+controls+'):not(:is('+controls+') *):not(:has('+fields+')))';
      if(!CSS.supports('selector('+target+')'))throw new Error();
      rules.push(target+(preview?'{outline:3px solid #9964ff!important;outline-offset:-3px!important}':'{display:none!important}'));
    };
    try{
      for(const selector of a.hidden)apply(selector,false);
      if(a.preview)apply(a.preview,true);
    }catch{return failure("此选择器不安全、格式无效或匹配过多元素")}
    if(a.size)rules.push('html,p,article,article li,blockquote,main li{font-size:'+a.size+'px!important}');
    if(a.width)rules.push('body{max-width:'+a.width+'px!important;margin-inline:auto!important}');
    if(a.font)rules.push('body,p,li,article,main,blockquote{font-family:"'+a.font+'",sans-serif!important}');
    let next;
    if(rules.length){
      next=document.createElement('style');
      next.textContent=rules.join('\n');
      (document.head||document.documentElement).append(next);
      if(!next.sheet||next.sheet.cssRules.length!==rules.length){next.remove();return failure("网站未允许自定义排版")}
    }
    state.layout?.remove();state.layout=next;
    return {ok:true,found,missing};
  }
  if(!state.choice||!state.mediaInfo)return failure("播放器正在准备，请稍后重试");
  const {all,el}=state.choice();
  const command=a.command;
  if(!el)return failure("此页没有可调节的媒体");
  try{
    const tracks=[...el.textTracks].filter(t=>['captions','subtitles'].includes(t.kind)).slice(0,128);
    if (a.op==='media'||a.op==='media_prefs') {
      if (a.volume!==-1) el.volume=Math.max(0,Math.min(1,a.volume));
      if (a.rate!==-1) el.playbackRate=Math.max(0.25,Math.min(4,a.rate));
      if(a.op==='media_prefs'&&Number.isInteger(a.subtitle)&&a.subtitle>=0&&a.subtitle<=tracks.length)
        tracks.forEach((track,i)=>{track.mode=i+1===a.subtitle?'showing':'disabled'});
    }else if(a.op==='media_position'||command==='earlier'||command==='later'){
      const info=state.mediaInfo();
      const resume=a.op==='media_position';
      if(resume&&(info.media_index!==a.index||!info.media_duration||info.media_duration!==a.duration||
         info.protected_media||a.position<=0||a.position>=a.duration))return failure("播放器或时长已改变，请重新核对");
      const time=resume?a.position:Math.max(0,Math.min(el.duration,el.currentTime+(command==='earlier'?-10:10)));
      let available=false;
      for(let i=0;i<el.seekable.length;i++)if(time>=el.seekable.start(i)&&time<=el.seekable.end(i))available=true;
      if(!available||!Number.isFinite(time))return failure("该段暂不可跳转，请等待加载或使用网页播放器");
      el.currentTime=time;
    }else if(a.op==='picture_in_picture'||command==='follow'||command==='return'){
      const pip=document.pictureInPictureElement;
      if(command==='return'){
        if(pip&&state.followed===pip)await document.exitPictureInPicture();
        state.followed=null;
      }else if(pip){
        if(command!=='follow')await document.exitPictureInPicture();
      }else{
        const can=v=>v instanceof HTMLVideoElement&&v.videoWidth&&v.readyState>=1&&!v.disablePictureInPicture;
        const video=can(el)?el:null;
        if(!video||!document.pictureInPictureEnabled)return failure("所选媒体不支持画中画，请切换播放器或回到原页");
        if(command==='follow'&&video.paused)return failure("视频已暂停");
        await video.requestPictureInPicture();
        if(command==='follow')state.followed=video;
      }
    }else if(command==='play'){state.lastMedia=el;await el.play()}
    else if(command==='pause')el.pause();
    else if(command==='next')state.lastMedia=all[(all.indexOf(el)+1)%all.length];
    else if(command==='pause_others'){for(const other of all)if(other!==el&&!other.paused)other.pause()}
    else if(command==='reset'){el.playbackRate=1;el.volume=1}
    else if(command==='captions'||command==='caption_next'){
      if(!tracks.length)return failure("此媒体没有可切换的字幕轨道");
      const current=tracks.findIndex(t=>t.mode==='showing');
      const next=command==='caption_next'?(current+1)%tracks.length:current<0?0:-1;
      tracks.forEach((track,i)=>{track.mode=i===next?'showing':'disabled'});
    }else if(command!=='inspect')return failure("未知媒体操作");
    return {ok:true,...state.mediaInfo()};
  }catch(error){
    if(a.op==='picture_in_picture'||command==='follow'||command==='return'){
      if(error?.name==='NotSupportedError')return failure("当前网页窗口不支持画中画，请使用原页面播放");
      if(error?.name==='SecurityError')return failure("网站限制了画中画，请使用原页面播放");
      if(error?.name==='NotAllowedError')return failure("画中画需要在原网页操作后由你开启");
      if(error?.name==='InvalidStateError')return failure("画中画暂不可用，请检查视频是否已加载并允许小窗播放");
    }
    return failure("网站或系统未允许此操作，可回到原页面手动播放");
  }
}
