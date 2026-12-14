// Main-frame isolated world. Default click/drag/drop dispatch and editing have
// priority. Only the small target at the foot of this viewport accepts a drop.
function zhiInteractions(options) {
  'use strict';
  if (top!==self || location.href!==options.url) return;
  const config = {
    doc:options.doc, gestures:!!options.gestures, alt:!!options.alt_click,
    escape:!!options.escape, elegant:!!options.elegant
  };
  if (globalThis.__zhiInteractions) {
    globalThis.__zhiInteractions(config);
    return;
  }
  if (!config.gestures && !config.alt && !config.escape) return;
  let settings=config, click=null, drag=null, hint=null, composing=false;
  const clearDrag=()=>{
    if (hint) {hint.remove();hint=null;}
    drag=null;
  };
  const clear=()=>{click=null;clearDrag()};
  globalThis.__zhiInteractions=next=>{clear();settings=next};
  const active=()=>document.visibilityState==='visible' && !document.pointerLockElement &&
     location.href.length<=8192 && typeof globalThis.__zhiActivity==='function';
  const editable='input,textarea,select,option,[contenteditable],[role=textbox],[role=combobox],'+
    '[role=spinbutton],[role=searchbox],[aria-disabled=true],[inert],object,iframe,embed';
  const owned=editable+',button,form,details>summary,audio,video,canvas,[role=button],'+
    '[role=menuitem],[role=slider],[role=tab],[role=treeitem],[data-dropzone]';
  const element=e=>{
    const node=e.composedPath()[0] || e.target;
    return node?.nodeType===1 ? node : node?.parentElement;
  };
  const interactive=(el,list=owned)=>!el || !el.isConnected ||
    el.getRootNode()!==document || el.isContentEditable || !!el.closest(list);
  const keys=e=>e.ctrlKey || e.shiftKey || e.metaKey || e.getModifierState?.('AltGraph');
  const plain=e=>e.isTrusted && !e.defaultPrevented && !keys(e) && !composing && active();
  const http=value=>{
    try {
      const u=new URL(value);
      if (!u.username && !u.password && /^https?:$/u.test(u.protocol) && u.href.length<=4096)
        return u.href;
    } catch {}
    return '';
  };
  const emit=(interaction,extra={})=>{
    if (!active()) return;
    globalThis.__zhiActivity(JSON.stringify({interaction,doc:settings.doc,source:location.href,...extra}));
  };
  const point=e=>({x:Math.round(e.clientX),y:Math.round(e.clientY)});
  const stamp=()=>performance.now();
  const menu=()=>{
    if (document.fullscreenElement || document.pointerLockElement || composing ||
        document.querySelector('dialog[open],:popover-open,[aria-expanded=true]')) return true;
    const list=document.querySelectorAll('[role=menu],[role=listbox],[role=dialog],[role=alertdialog],'+
      '[aria-modal=true],[data-state=open]');
    return list.length>48 || Array.from(list).some(n=>n.getClientRects().length &&
      n.checkVisibility({checkOpacity:true,checkVisibilityCSS:true}));
  };
  addEventListener('blur',e=>{if(e.isTrusted){clear();composing=false}});
  addEventListener('pagehide',clear);
  document.addEventListener('visibilitychange',clear);
  addEventListener('compositionstart',e=>{if(e.isTrusted){composing=true;clear()}},true);
  for(const type of ['compositionend','keydown','keyup','input'])addEventListener(type,e=>{
    if(e.isTrusted && (e.type==='compositionend' || (e.isComposing===false && e.keyCode!==229)))
      composing=false;
  },true);
  // Remember menus BEFORE a site consumes Escape, even if a site removes the
  // menu without preventing the default action. Check again after bubbling.
  const escape=new WeakSet();
  addEventListener('keydown',e=>{
    if (!e.isTrusted || e.key!=='Escape') return;
    const dragging=!!drag;
    clear();
    if (dragging || !settings.escape || !plain(e) || e.repeat || e.altKey ||
        e.isComposing || e.keyCode===229 || interactive(element(e),editable) || menu()) return;
    escape.add(e);
  },true);
  addEventListener('keydown',e=>{
    if (!escape.has(e)) return;
    escape.delete(e);
    const before=location.href, mode=settings;
    setTimeout(()=>{
      if (before===location.href && mode===settings && settings.escape &&
          plain(e) && !menu() && !interactive(document.activeElement,editable)) emit('peek_escape');
    },0);
  });
  const anchor=e=>{
    const node=element(e);
    if (interactive(node) || node.closest('[onclick],[onmousedown],[onpointerdown],[draggable=true]')) return null;
    const link=node.closest('a[href]');
    if (!(link instanceof HTMLAnchorElement) || link.hasAttribute('download') ||
        link.hasAttribute('ping') || !http(link.href) || link.onclick) return null;
    return link;
  };
  addEventListener('pointerdown',e=>{
    click=null;
    if (!settings.alt || !plain(e) || e.button!==0 || e.buttons!==1 || !e.isPrimary ||
        e.pointerType!=='mouse' || !e.altKey || menu()) return;
    const link=anchor(e);
    if (link) click={link,url:link.href,page:location.href,id:e.pointerId,time:stamp(),...point(e)};
  });
  const same=e=>click && click.page===location.href && click.url===click.link.href &&
      Math.hypot(e.clientX-click.x,e.clientY-click.y)<=5 && stamp()-click.time<=1500;
  addEventListener('pointermove',e=>{
    if (click && e.pointerId===click.id && !same(e)) click=null;
  },true);
  addEventListener('pointercancel',()=>{click=null},true);
  addEventListener('pointerup',e=>{
    if (!click || !plain(e) || !same(e) || !e.altKey || e.pointerId!==click.id ||
        e.button!==0 || anchor(e)!==click.link) {click=null;return;}
    click.released=true;
  });
  addEventListener('click',e=>{
    const ok=click?.released && settings.alt && plain(e) && e.altKey && e.button===0 &&
      e.cancelable && same(e) && anchor(e)===click.link && !menu();
    const previous=click;
    click=null;
    if (!ok) return;
    e.preventDefault();
    if (e.defaultPrevented) emit('peek',{url:previous.url,...point(e)});
  });
  const selection=e=>{
    const s=getSelection();
    if (!s || s.rangeCount!==1 || s.isCollapsed) return '';
    const range=s.getRangeAt(0), node=range.commonAncestorContainer;
    const parent=node.nodeType===1?node:node.parentElement;
    if (interactive(parent) || parent.querySelector(editable+',form') ||
        !Array.from(range.getClientRects()).some(r=>e.clientX>=r.left-8 && e.clientX<=r.right+8 &&
          e.clientY>=r.top-8 && e.clientY<=r.bottom+8)) return '';
    const text=s.toString();
    if (text.length>1200 || /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u202a-\u202e\u2066-\u2069]/u.test(text) ||
        /(?:password|token|bearer|secret|cookie|one.time|密钥|验证码|密码|登录|口令|(?:\d[ -]*){6,})/iu.test(text)) return '';
    return text.trim().replace(/\s+/gu,' ');
  };
  addEventListener('dragstart',e=>{
    clear();
    if (!settings.gestures || !plain(e) || e.altKey || !e.dataTransfer || menu() ||
        globalThis.__zhiPage?.restricted?.()) return;
    const node=element(e);
    if (interactive(node) || node.closest('[draggable],[ondragstart],a[download]')) return;
    const img=node.closest('img'), link=node.closest('a[href]');
    let url='', text='', kind='';
    if (img) {url=http(img.currentSrc||img.src);kind='image';}
    else if (link) {url=http(link.href);kind='link';}
    else {text=selection(e);kind='text';}
    if (!url && !text) return;
    drag={kind,text,url,start:e,node,page:location.href,time:stamp(),...point(e)};
  });
  function show() {
    const elegant=settings.elegant;
    const labels={text:'搜索选中文字',image:'保存图片',link:'打开链接'};
    const el=document.createElement('div');
    el.setAttribute('aria-hidden','true');
    const css={
      all:'initial', display:'block', position:'fixed',left:'50%',bottom:'14px',
      transform:'translateX(-50%)', width:'244px',height:'52px',
      'z-index':'2147483647','box-sizing':'border-box','pointer-events':'none',
      'border-radius':elegant?'9px':'20px',overflow:'hidden',
      background:elegant?'#f8fafc':'linear-gradient(118deg,#e1f9ffed,#faf3fffa)',
      border:elegant?'1px solid #608599':'1px solid #fff',
      'box-shadow':elegant?'0 3px 12px #152b3a40':'0 6px 26px #26446545, inset 0 1px 5px #fff',
      color:elegant?'#25394d':'#123f58','text-align':'center',
      font:'600 14px/50px "Microsoft YaHei UI",sans-serif'
    };
    for (const [k,v] of Object.entries(css)) el.style.setProperty(k,v,'important');
    el.attachShadow({mode:'closed'}).textContent='松开核对'+labels[drag.kind]+'  ·  Esc 取消';
    document.documentElement.append(el);
    hint=el;
  }
  function over(e) {
    if (!drag || !settings.gestures || !plain(e) || e.altKey || !e.dataTransfer ||
        globalThis.__zhiPage?.restricted?.() ||
        drag.page!==location.href || !drag.node.isConnected || drag.start.defaultPrevented ||
        stamp()-drag.time>20000 || innerWidth<276 || innerHeight<180 ||
        !['all','uninitialized','copy','copyLink','copyMove'].includes(e.dataTransfer.effectAllowed) ||
        Math.hypot(e.clientX-drag.x,e.clientY-drag.y)<52) return false;
    if (!hint && e.type==='dragover') show();
    if (!hint?.isConnected || !hint.checkVisibility({checkOpacity:true,checkVisibilityCSS:true}) ||
        interactive(element(e)) || element(e).closest('[ondrop],[ondragover],[draggable=true]')) return false;
    const r=hint.getBoundingClientRect();
    return Math.abs(r.x+r.width/2-innerWidth/2)<14 && Math.abs(innerHeight-r.bottom-14)<12 &&
      Math.abs(r.width-244)<2 && Math.abs(r.height-52)<2 && e.clientX>=r.left && e.clientX<=r.right &&
      e.clientY>=r.top && e.clientY<=r.bottom;
  }
  addEventListener('dragover',()=>{if (drag) drag.accepted=false},true);
  addEventListener('dragover',e=>{
    if (!drag) return;
    const accepted=over(e);
    drag.accepted=accepted;
    if (hint?.isConnected) hint.style.setProperty('outline',accepted?'2px solid #248ac2':'none','important');
    if (!accepted) return;
    e.preventDefault();
    e.dataTransfer.dropEffect='copy';
  });
  addEventListener('drop',e=>{
    if (!drag) return;
    const accepted=drag.accepted && over(e) && e.cancelable;
    const {kind,text,url}=drag;
    clear();
    if (!accepted) return;
    e.preventDefault();
    if (e.defaultPrevented) emit('super_drag',{kind,text,url,...point(e)});
  });
  addEventListener('dragend',clear,true);
}
