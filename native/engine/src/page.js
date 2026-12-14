// Runs in a document-specific, main-frame-only isolated world. No webpage
// callback or input is ever used as executable code. Refs have a short lease.
async function zhiPage(args) {
  'use strict';
  const {action:a, lease, url, until}=args;
  const failure = message => ({ok:false, message});
  if (location.href !== url) return failure("页面地址已改变，请重试");
  const state = globalThis.__zhiPage ??= {refs:new Map(), seq:0, dirty:false};
  if(typeof args.gestures==='boolean') state.gestures=args.gestures;
  const isAgent = lease !== '0';
  const clean = s => String(s ?? '').replace(/\s+/gu,' ').trim();
  const safeUrl = value => {
    try {
      const u = new URL(value, location.href);
      if (u.username || u.password || !['http:','https:'].includes(u.protocol)) return '';
      if (isAgent) {
        u.search=''; u.hash='';
        if (redact(decodeURIComponent(u.pathname))) u.pathname='/';
      }
      return u.href.length <= 4096 ? u.href : '';
    } catch {return '';}
  };
  const secret = /(?:pass(?:word|code)?|passwd|secret|security|token|payment|private|otp|captcha|credential|auth|username|login|credit|bank|ssn|verification|one.time|cardnumber|cvv|pin.code|e.?mail|phone|mobile|tel(?:ephone)?\b|address|密码|密钥|口令|令牌|银行|支付|转账|验证码|身份|账号|账户|邮箱|手机|电话|地址|登录)/iu;
  const danger = /(?:submit|send|delete|remove|confirm|erase|upload|download|publish|install|purchase|order|accept|allow|grant|authorize|pay|sign.?in|sign.?out|share|提交|发送|删除|移除|同意|允许|授权|上传|下载|分享|发布|确认|购买|下单|付款|登录|退出)/iu;
  const redact = s => secret.test(s) || /(?:\d[ -]*){6,}|[\w-]{32,}|[^\s@]{1,120}@[^\s.]{1,120}\.\w+|(?:bearer|cookie|session.?id|secret|access.?key)\s*[:=]/iu.test(s);
  const sensitive = el => {
    if (!el || el.closest('script,style,noscript,template,head,iframe,object,embed,input,textarea,select,[contenteditable],[hidden],[inert],[aria-hidden=true]')) return true;
    if (isAgent) {
      if (el.closest('form,[role=form],[role=textbox]')) return true;
      let depth=0;
      for (let node=el;node;node=node.parentElement) {
        const label=[node.id,node.className,node.getAttribute('aria-label')].join(' ');
        if (++depth>32 || label.length>512 || secret.test(label)) return true;
      }
    }
    return false;
  };
  const visible = (el, onscreen=false) => {
    if (!el?.isConnected || !el.checkVisibility({checkOpacity:true,checkVisibilityCSS:true,contentVisibilityAuto:onscreen})) return false;
    const r=el.getBoundingClientRect();
    return r.width>0 && r.height>0 && (!onscreen || (r.right>0 && r.bottom>0 && r.left<innerWidth && r.top<innerHeight));
  };
  const at = () => Math.round(Math.max(0, Math.min(2147483647,scrollY)));
  const choice = () => {
    const nodes=document.querySelectorAll('audio,video');
    const all=[];
    for(let i=0;i<Math.min(nodes.length,128);++i)all.push(nodes[i]);
    const active=all.find(el=>!el.paused && !el.ended);
    const el=all.includes(state.lastMedia)?state.lastMedia:active||
      (all.includes(state.recent)?state.recent:all[0]);
    return {all,active,el,nodes};
  };
  // The selected player is not necessarily the protected one. A script
  // merely checking EME support or an empty login control is not evidence
  // of a session. No key material, device metadata or field value is read.
  const protectedMedia=(nodes=document.querySelectorAll('audio,video'))=>{
    const guarded=el=>!!el&&(!!state.encrypted?.has(el)||
      (!!el.mediaKeys&&!!(el.currentSrc||el.srcObject))||
      (el.srcObject instanceof MediaStream&&el.srcObject.active));
    if(guarded(state.lastMedia)||guarded(state.recent))return true;
    for(const node of nodes)if(guarded(node))return true;
    return false;
  };
  state.restricted=()=>!!state.enteredCredential||protectedMedia();
  const mediaInfo = () => {
    const {all,active,el,nodes}=choice();
    const tracks=el?[...el.textTracks].filter(t=>['captions','subtitles'].includes(t.kind)).slice(0,128):[];
    const duration=el&&Number.isFinite(el.duration)&&el.duration<=604800?Math.max(0,Math.round(el.duration)):0;
    return {playing:!!active,media_count:all.length,media_index:el?all.indexOf(el)+1:0,
      selected_playing:!!el&&!el.paused&&!el.ended,media_ready:!!el&&el.readyState>=1,
      media_duration:duration,media_position:duration?Math.max(0,Math.floor(el.currentTime)):0,
      protected_media:protectedMedia(nodes),
      media_error:el?.error?.code||0,
      pip_width:state.pipWindow?.width||0,pip_height:state.pipWindow?.height||0,
      pip:!!document.pictureInPictureElement,volume:Math.round((el?.volume??1)*100),
      rate:Math.round((el?.playbackRate??1)*100),
      captions:tracks.some(t=>t.mode==='showing'),caption_count:tracks.length,
      caption_index:tracks.findIndex(t=>t.mode==='showing')+1};
  };
  const activity=()=>({scroll:at(),dirty:state.dirty,...mediaInfo()});
  if (a.op === 'watch') {
    state.choice=choice;
    state.mediaInfo=mediaInfo;
    if (!state.watching) {
      state.watching=true;
      const composition=e=>{
        if (!e.isTrusted) return;
        // Some IME implementations do not send a trusted compositionend.
        // Recover on real non-composing input, never on site-created events.
        const composing=e.type==='compositionstart';
        if (!!state.composing===composing) return;
        if (!composing && e.type!=='compositionend' && e.type!=='blur' &&
            (e.isComposing!==false || e.keyCode===229)) return;
        state.composing=composing;
        globalThis.__zhiActivity(JSON.stringify({doc:args.doc,composing}));
      };
      for(const type of ['compositionstart','compositionend','keydown','keyup','input'])
        addEventListener(type,composition,true);
      addEventListener('blur',composition);
      const notify=() => {
        if (state.timer) return;
        state.timer=setTimeout(()=>{
          state.timer=null;
          if (typeof globalThis.__zhiActivity==='function')
            globalThis.__zhiActivity(JSON.stringify(activity()));
        },160);
      };
      state.encrypted=new WeakSet();
      const watched=new WeakSet();
      const watchTracks=el=>{
        if(!(el instanceof HTMLMediaElement))return;
        if(el.srcObject instanceof MediaStream)
          el.srcObject.addEventListener('inactive',notify,{once:true});
        if(watched.has(el))return;
        watched.add(el);
        for(const event of ['change','addtrack','removetrack'])el.textTracks.addEventListener(event,notify);
      };
      for(const el of choice().all)watchTracks(el);
      addEventListener('loadedmetadata',e=>watchTracks(e.target),true);
      addEventListener('encrypted',e=>{
        if(e.isTrusted&&e.target instanceof HTMLMediaElement){
          state.encrypted.add(e.target);
          globalThis.__zhiActivity(JSON.stringify(activity()));
        }
      },true);
      addEventListener('emptied',e=>{
        if(e.isTrusted&&e.target instanceof HTMLMediaElement)state.encrypted.delete(e.target);
      },true);
      addEventListener('input',e=>{
        if(!e.isTrusted||state.enteredCredential||!(e.target instanceof HTMLInputElement))return;
        if(!e.target.matches('input[type="password"],[autocomplete~="one-time-code" i],'+
            '[autocomplete~="current-password" i],[autocomplete~="new-password" i],'+
            '[autocomplete~="cc-number" i],[autocomplete~="cc-csc" i]'))return;
        state.enteredCredential=true;
        state.refs.clear();
        globalThis.__zhiActivity('{"credential_input":true}');
      },true);
      addEventListener('play',e=>{
        if(!(e.target instanceof HTMLMediaElement)||!e.isTrusted)return;
        state.recent=e.target;
        if(state.lastDirect&&performance.now()-state.lastDirect<900)state.lastMedia=e.target;
      },true);
      addEventListener('enterpictureinpicture',e=>{
        if(!e.isTrusted)return;
        state.pipWindow=e.pictureInPictureWindow;
        state.pipWindow?.addEventListener('resize',notify);
      },true);
      addEventListener('leavepictureinpicture',e=>{
        if(!e.isTrusted)return;
        state.pipWindow?.removeEventListener('resize',notify);
        state.pipWindow=null;
        if(state.followed===e.target)state.followed=null;
      },true);
      for (const type of ['scroll','play','pause','ended','error','emptied','loadedmetadata','seeked','volumechange','ratechange','enterpictureinpicture','leavepictureinpicture','visibilitychange'])
        addEventListener(type,notify,{capture:true,passive:true});
      for (const type of ['input','change','compositionstart'])
        addEventListener(type,()=>{state.dirty=true;notify();},true);
      // CEF routes wheel events separately from native mouse snapshots.
      // Accept only a real, unmodified wheel with the secondary button held.
      addEventListener('wheel',e=>{
        if(!state.gestures||!e.isTrusted||e.buttons!==2||e.ctrlKey||e.altKey||
           e.shiftKey||!e.deltaY||e.target?.closest?.('input,textarea,select,[contenteditable]'))return;
        e.preventDefault();
        globalThis.__zhiActivity(JSON.stringify({wheel:e.deltaY<0?'wheel_up':'wheel_down'}));
      },{capture:true,passive:false});
      for (const type of ['pointerdown','keydown','touchstart','wheel','beforeinput']) {
        addEventListener(type,e=>{
          if (!e.isTrusted) return;
          if(type==='pointerdown'||type==='keydown'){
            state.lastDirect=performance.now();
            if(e.target instanceof HTMLMediaElement){state.lastMedia=e.target;notify()}
          }
          state.refs.clear();
          if (type==='wheel' || type==='beforeinput') globalThis.__zhiActivity('{"takeover":true}');
        },{capture:true,passive:true});
      }
    }
    return activity();
  }
  if((isAgent||a.op==='capture'||a.op==='observe')&&state.restricted()){
    state.refs.clear();
    return failure("通话、受保护媒体或已填写凭据的网页不开放自动处理");
  }
  const loginRequired=()=>{
    const items=document.querySelectorAll(
      'input[type=password],input[autocomplete~="one-time-code" i],input[name*="captcha" i],input[id*="captcha" i],iframe[title*="captcha" i],form[action*="verify" i],form[action*="login" i]'
    );
    return items.length>128 || Array.from(items).some(el=>visible(el));
  };
  if(isAgent&&(loginRequired()||document.querySelector('[autocomplete^="cc-"],[autocomplete="current-password"]'))){
    state.refs.clear();
    return failure("请手动处理身份验证或付款内容");
  }
  const reading=a.queue_read===true && (a.op==='observe'||a.op==='capture') && document.visibilityState==='hidden';
  if (isAgent && (Date.now() >= until || (!reading && document.visibilityState !== 'visible')))
    return failure("授权过期或页面不可见");
  const describe = el => {
    if (!visible(el,true) || el.matches(':disabled,[readonly]') || el.closest('[hidden],[inert],[aria-disabled=true],[aria-hidden=true],[contenteditable],dialog,[role=dialog]')) return null;
    const tag=el.localName, type=el.type;
    if (!((tag==='input' && ['text','search'].includes(type)) || tag==='textarea' ||
          (tag==='button' && type==='button' && !el.form && !el.hasAttribute('popovertarget')))) return null;
    // Require a complete, unambiguous label. A shorter accessible name must
    // not conceal a different operation at the end of visible button text.
    if (el.form || el.closest('form,[role=form]') || el.hasAttribute('commandfor') ||
        el.hasAttribute('aria-labelledby') || (tag!=='button' && (el.value || el.list))) return null;
    const button=tag==='button' ? el.innerText : '';
    const aria=el.getAttribute('aria-label') || '';
    const associated=el.labels?.[0]?.innerText || '';
    if (el.labels?.length>1 || (button && aria && clean(button)!==clean(aria))) return null;
    const raw=aria || associated || el.placeholder || button || el.title;
    if (!raw || raw.length>200 || button.length>200 || associated.length>200) return null;
    const label=clean(raw);
    const desc=[aria,associated,button,el.id,el.name,el.autocomplete,el.placeholder,el.title].join(' ');
    if (!label || desc.length>1000 || /[\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/u.test(desc) ||
        redact(desc) || danger.test(desc) || (el.autocomplete && el.autocomplete!=='off')) return null;
    const r=el.getBoundingClientRect();
    const middle=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);
    if (!middle || !el.contains(middle)) return null;
    return {tag,type,label};
  };
  const signature = el => JSON.stringify([el.id,el.name,el.autocomplete,el.form?.action,el.form?.method]);
  /* ZHI_PAGE_SPLIT */
  if (a.op === 'capture' || a.op === 'observe') {
    const inspect=a.op==='observe', limited=inspect||isAgent, links=[], tables=[], elements=[], pieces=[];
    const approved=inspect&&isAgent?new WeakMap():null;
    const root=limited ? document.body :
        (document.querySelector('article,main,[role=main]') || document.body);
    if (!root) return failure("正文尚未准备好");
    const limit=limited?12000:240000;
    const walker=document.createTreeWalker(root,NodeFilter.SHOW_TEXT);
    let count=0,size=0,t,truncated=false;
    let hasSensitive=!!document.querySelector('input[type=password],[autocomplete=one-time-code],[autocomplete=cc-number]');
    for (;(t=walker.nextNode()) && count++<20000 && size<limit;) {
      const el=t.parentElement;
      const s=clean(t.data.slice(0,Math.min(8192,limit-size)));
      if (t.length>Math.min(8192,limit-size)) truncated=true;
      if (secret.test(s)) hasSensitive=true;
      if (!s || sensitive(el) || !visible(el,limited) || el.closest('nav,aside,[role=navigation],[role=banner],[role=advertisement]')) continue;
      if (isAgent) {
        if (redact(s)) continue;
        const range=document.createRange();range.selectNodeContents(t);
        const r=range.getBoundingClientRect();
        if (!(r.width>0 && r.height>0 && r.x>=0 && r.y>=0 && r.right<=innerWidth && r.bottom<=innerHeight)) continue;
        const middle=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);
        if (!middle || !el.contains(middle)) continue;
        // Structured data may only refer to a complete, ordinary text node
        // already approved for observation. Never read hidden or form values.
        if (approved&&t.length<=240&&el.childNodes.length===1&&!danger.test(s)&&
            !/[\u061c\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/u.test(s)&&
            !el.closest('dialog,[role=dialog],[role=button],[role=menu],[aria-live],label,details')) {
          approved.set(el,s);
        }
      }
      pieces.push(s); size+=s.length+1;
    }
    const sel=getSelection();
    let selection='';
    if (sel?.rangeCount && !sel.isCollapsed) {
      const common=sel.getRangeAt(0).commonAncestorContainer;
      const el=common.nodeType===1?common:common.parentElement;
      if (!sensitive(el) && (!isAgent || (!el.querySelector('form,input,[contenteditable]') && visible(el,true)))) {
        selection=sel.toString().slice(0,limited?4096:64000);
        if (isAgent && (redact(selection) || !clean(pieces.join(' ')).includes(clean(selection)))) selection='';
      }
    }
    if (inspect) {
      state.refs.clear();
      if (approved) {
        let scanned=0, units=0;
        for (const el of root.querySelectorAll('a[href]')) {
          if (++scanned>500||links.length>=24) break;
          const title=approved.get(el);
          if (!title||title.length>160||el.matches('[download],[ping],[onclick],[referrerpolicy]'))continue;
          try {
            const u=new URL(el.href);
            if(u.protocol!=='https:'||u.origin!==location.origin||u.username||u.password||
              u.href.length>1024||/[?#]/.test(u.href)||u.pathname.includes(';'))continue;
            const path=decodeURIComponent(u.pathname);
            if (redact(path)||danger.test(path)||/[=%@?#\\;:\s\u0000-\u001f]/u.test(path)||
                /(?:logout|account|reset|callback|session|oauth|admin|settings|profile)/i.test(path))continue;
            links.push({title,url:u.href});
          }catch{}
        }
        scanned=0;
        for (const table of root.querySelectorAll('table')) {
          if (++scanned>32||tables.length>=4||units>=3000)break;
          if (sensitive(table)||!visible(table,true)||table.querySelector('form,input,textarea,select,[contenteditable],table'))continue;
          const rows=[];
          let visited=0;
          for (const tr of table.rows) {
            if (++visited>80||rows.length>=12||units>=3000)break;
            if (!tr.cells.length||tr.cells.length>8)continue;
            const row=[...tr.cells].map(c=>approved.get(c));
            if (row.some(s=>!s||s.length>120))continue;
            const length=row.reduce((sum,s)=>sum+s.length,0);
            if (units+length>3000)break;
            units+=length; rows.push(row);
          }
          if (rows.length)tables.push(rows);
        }
      }
      let count=0;
      for (const el of document.querySelectorAll('input,button,textarea')) {
        if (++count>500 || elements.length>=80) break;
        const info=describe(el);
        if (!info) continue;
        const element='d'+args.doc+'e'+String(++state.seq);
        state.refs.set(element,{lease,el,info,signature:signature(el)});
        elements.push({element,...info});
      }
    } else if (!isAgent) {
      let scanned=0, size=0;
      for (const el of root.querySelectorAll('a[href]')) {
        if (++scanned>1024 || links.length>=160 || size>=96000) break;
        const u=safeUrl(el.href), title=clean(el.innerText).slice(0,240);
        if (!u || !title || sensitive(el) || !visible(el)) continue;
        links.push({title,url:u}); size+=title.length+u.length;
      }
      scanned=0; size=0;
      for (const table of root.querySelectorAll('table')) {
        if (++scanned>50 || tables.length>=10 || size>=100000) break;
        if (sensitive(table) || !visible(table)) continue;
        const rows=[];
        for (const tr of table.rows) {
          if (rows.length>=150 || size>=100000) break;
          const row=[];
          for (const cell of tr.cells) {
            if (row.length>=36) break;
            const value=sensitive(cell)||!visible(cell)?'':clean(cell.innerText).slice(0,1000);
            size+=value.length+1; row.push(value);
          }
          if (row.length) rows.push(row);
        }
        if (rows.length) tables.push(rows);
      }
    }
    let title=document.title.slice(0,512);
    if (isAgent && (redact(title)||hasSensitive||state.dirty)) title=location.host;
    const login_required=!isAgent&&loginRequired();
    const source=safeUrl(location.href);
    const attribution={};
    // No background extraction, network lookup, linked profiles, JSON-LD or
    // values from controls. This is only the local article capture path.
    if (!limited && pieces.length && source && !login_required) {
      attribution.original_url=source;
      const authorName=text=>{
        if(!text||text.length>512)return '';
        const name=clean(text).replace(/^(?:作者|撰文|记者|author|by)\s*[:：]\s*|^by\s+/iu,'').trim();
        return name && name.length<=160 && !redact(name) && !/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]|:\/\/|@/u.test(name)?name:'';
      };
      let author=authorName(document.head?.querySelector('meta[name="author" i]')?.content);
      if(!author){
        const candidates=document.querySelectorAll('article :is([rel~="author" i],[itemprop="author" i],.author,.byline,.article-author),main :is([rel~="author" i],.byline)');
        let inspected=0;
        for(const el of candidates){
          if(++inspected>20)break;
          if(sensitive(el)||!visible(el)||el.closest('nav,aside,form,[role=navigation]')||
             el.querySelector('input,textarea,select,[contenteditable],[aria-hidden=true],[hidden]'))continue;
          author=authorName(el.innerText);
          if(author)break;
        }
      }
      if(author)attribution.author=author;
    }
    return {ok:true,truncated:truncated||count>=20000||size>=limit,sensitive:hasSensitive,auth:'unknown',login_required,
            title,url:source,...attribution,text:pieces.join('\n'),
            selection,scroll:at(),links,tables,elements};
  }
  if (a.op === 'fill' || a.op === 'click') {
    const r=state.refs.get(a.element);
    state.refs.delete(a.element);
    if (!isAgent || !r || r.lease !== lease || !r.el.isConnected || r.el.ownerDocument!==document ||
        signature(r.el)!==r.signature || JSON.stringify(describe(r.el)) !== JSON.stringify(r.info) || Date.now()>=until)
      return failure("控件已变化，请重新检查");
    if (a.op==='click') {
      if (r.info.tag!=='button') return failure("只允许操作已确认的普通按钮");
      r.el.click();
    } else {
      if (r.info.tag==='button' || !a.text || a.text.length>2048 || /[\u0000-\u001f\u007f-\u009f\u2028\u2029]/u.test(a.text) ||
          (r.el.maxLength>=0 && a.text.length>r.el.maxLength) || r.el.value)
        return failure("仅允许向空白的普通文本框写入短句");
      r.el.value=a.text;
      r.el.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertText',data:a.text}));
    }
    return {ok:true,element:a.element};
  }
  if (a.op === 'scroll') {
    const clamp=x=>Math.max(-250000,Math.min(250000,x));
    scrollBy({left:clamp(a.dx),top:clamp(a.dy),behavior:'instant'});
    return {ok:true,scroll:at()};
  }
  if (a.op==='locate') {
    const target=clean(a.text).slice(0,8192);
    const w=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);
    let hay='', refs=[];
    if (target) {
      for (let n=0,t;(t=w.nextNode()) && n++<48000 && hay.length<600000;) {
        const el=t.parentElement;
        if (sensitive(el) || !visible(el)) continue;
        const s=t.data.slice(0,600000-hay.length);
        const re=/\S+/gu;
        for (const m of s.matchAll(re)) {
          if (hay && (m.index || !refs.length || refs.at(-1).node!==t)) hay+=' ';
          refs.push({node:t,index:m.index,start:hay.length,end:hay.length+m[0].length});
          hay+=m[0];
        }
      }
      const i=hay.indexOf(target), j=i+target.length;
      if (i!==-1) {
        const first=refs.find(r=>r.end>i), last=refs.find(r=>r.end>=j);
        const range=document.createRange();
        range.setStart(first.node,first.index+i-first.start);
        range.setEnd(last.node,last.index+j-last.start);
        first.node.parentElement.scrollIntoView({block:'center',behavior:'instant'});
        const sel=getSelection();sel.removeAllRanges();sel.addRange(range);
        return {ok:true,matched:true,scroll:at()};
      }
    }
    scrollTo({top:Math.max(0,a.scroll),behavior:'instant'});
    return {ok:true,matched:false,scroll:at()};
  }
  /* ZHI_PAGE_SPLIT */
  if (a.op==='dark') {
    state.dark?.remove(); state.dark=null;
    if (!a.enabled) return {ok:true,dark:false};
    if (!(document.body instanceof HTMLBodyElement) || !['text/html','application/xhtml+xml'].includes(document.contentType))
      return failure('此类文档不适用网页暗色');
    // Inspect only computed colors. A site's native dark theme, Windows
    // forced colors and print output always take precedence. Never invert
    // the composited surface: videos, pictures and dialog controls can have
    // their own filters and GPU layers that must survive a round trip.
    const luminance=el=>{
      const color=getComputedStyle(el).backgroundColor;
      const channels=color.match(/(?:\d+\.?\d*|\.\d+)/g)?.map(Number);
      if (!channels || channels.length<3 || (channels[3]??1)<0.55) return null;
      const scale=color.startsWith('rgb')?255:color.startsWith('color(srgb ')?1:0;
      return scale?(channels[0]*0.299+channels[1]*0.587+channels[2]*0.114)/scale:null;
    };
    const root=document.documentElement, body=document.body;
    const light=luminance(body)??luminance(root);
    const scheme=getComputedStyle(root).colorScheme.replace(/\bonly\b/g,'').trim().split(/\s+/);
    if (matchMedia('(forced-colors:active)').matches ||
        (light!=null?light<0.30:scheme[0]==='dark' ||
           scheme.includes('dark') && matchMedia('(prefers-color-scheme:dark)').matches))
      return {ok:true,dark:true,native:true};
    const style=document.createElement('style');
    style.media='screen and (forced-colors: none)';
    style.textContent=[
      'html,body{color-scheme:dark!important;background-color:#1b1a19!important;color:#e2ddd8!important}',
      'main,article,[role=main],.content,#content,.main,#main,.wrapper{background-color:#1f1d1c!important;color:#e2ddd8!important}',
      'nav,aside,[role=navigation],[role=complementary],.sidebar{background-color:#161514!important;color:#e2ddd8!important}',
      'header,footer,[role=banner],[role=contentinfo]{background-color:#141312!important;color:#f0ece8!important}',
      'dialog,[role=dialog],[role=menu],.card,.panel,.modal,.popup,pre,table{background-color:#252321!important;color:#e2ddd8!important;border-color:#494643!important}',
      'h1,h2,h3,h4,h5,h6,strong{color:#f0ece8!important}',
      'p,li,dt,dd,label,blockquote,code{color:#e2ddd8!important}',
      'td,th{background-color:#252321!important;color:#e2ddd8!important;border-color:#494643!important}',
      'small,figcaption,caption,.muted{color:#b9b1aa!important}',
      'a:any-link{color:#91bdff!important}a:visited{color:#c6adeb!important}a:hover{color:#c4deff!important}',
      'input:not([type=image],[type=range],[type=color],[type=checkbox],[type=radio]),textarea,select,option,button{background-color:#2a2725!important;color:#f0ece8!important;border-color:#716d67!important}',
      ':is(input,textarea)::placeholder{color:#b9b1aa!important;opacity:1!important}',
      ':is(input,textarea,select,button):disabled{color:#a8a19b!important}'
    ].join('\n');
    (document.head || root).append(style);
    if (!style.sheet || !style.sheet.cssRules.length) {
      style.remove();return failure("该站点禁止更改网页样式");
    }
    state.dark=style;
    return {ok:true,dark:true,native:false};
  }
  return failure("此网页操作不受支持");
}
