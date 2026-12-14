// Top-level document in a disposable, network-denied CEF context. Package
// markup runs only in an opaque sandboxed frame. No page, path or account API.
function zhiAddon(encoded) {
  'use strict';
  const config=JSON.parse(new TextDecoder().decode(Uint8Array.from(atob(encoded),x=>x.charCodeAt(0))));
  const $=s=>document.getElementById(s);
  const frame=$('view'), save=$('save'), status=$('state');
  document.body.dataset.skin=config.elegant?'elegant':'lumen';
  $('title').textContent=config.options?'扩展选项':'扩展弹窗';
  $('mode').textContent=config.worker?'本机运行 · 关闭后结束工作线程':'本机运行 · 不访问网页';
  $('back').addEventListener('click',e=>{if(e.isTrusted)location.hash='cancel'});
  let worker,ready=false,failed=false,finished=false,dirty=false;
  let state=structuredClone(config.values);
  const storage=Array.isArray(config.manifest.permissions)&&config.manifest.permissions.includes('storage');
  const allowSave=config.persist&&storage;
  save.hidden=!allowSave;
  const stop=()=>{
    failed=true;
    save.disabled=true;
    status.textContent='此扩展使用了不兼容的代码或资源。原设置已保留。';
    location.hash='failed';
    worker?.terminate();
  };
  save.addEventListener('click',e=>{
    if(!e.isTrusted||finished||!allowSave||failed||!ready)return;
    finished=true;
    const snapshot=JSON.stringify(state);
    if(new TextEncoder().encode(snapshot).length>65536){stop();return}
    Object.defineProperty(globalThis,'__zhiAddonSnapshot',{value:snapshot});
    location.hash='apply';
  });
  // This function is serialized separately into the frame and worker. It has
  // no closure over the trusted shell. Messages have a bounded local schema.
  function install(cfg,background) {
    'use strict';
    for(const key of ['RTCPeerConnection','webkitRTCPeerConnection','WebTransport','WebSocket',
                       'EventSource','BroadcastChannel','SharedWorker','Worker','showOpenFilePicker']){
      try {Object.defineProperty(globalThis,key,{value:undefined})}catch{}
    }
    const send=background?m=>self.postMessage(m):m=>parent.postMessage(m,'*');
    const copy=structuredClone.bind(globalThis);
    const event=()=>{
      const items=new Set();
      return {
        public:Object.freeze({addListener:fn=>{if(typeof fn==='function'&&items.size<64)items.add(fn)},
          removeListener:fn=>items.delete(fn),hasListener:fn=>items.has(fn),hasListeners:()=>items.size>0}),
        listeners:items,
      };
    };
    let seq=0;
    const pending=new Map(), onMessage=event(), changed=event();
    const complete=(cb,result)=>typeof cb==='function'?queueMicrotask(()=>cb(result)):Promise.resolve(result);
    const runtime={
      id:cfg.extension_id,getManifest:()=>copy(cfg.manifest),onMessage:onMessage.public,
      sendMessage:(message,cb)=>{
        if(background||!cfg.background||pending.size>=32)throw new Error('No paired worker');
        const id=++seq;
        const result=new Promise((resolve,reject)=>{
          pending.set(id,resolve);
          setTimeout(()=>{if(pending.delete(id))reject(new Error('Message expired'))},8000);
        });
        send({kind:'request',id,message});
        return typeof cb==='function'?void result.then(cb):result;
      },
    };
    const chrome={runtime,i18n:{
      getUILanguage:()=> 'zh-CN',
      getAcceptLanguages:cb=>complete(cb,['zh-CN','zh']),
      getMessage:(name,values)=>{
        const builtins={'@@ui_locale':'zh_CN','@@bidi_dir':'ltr','@@extension_id':cfg.extension_id};
        if(Object.hasOwn(builtins,name))return builtins[name];
        const text=Object.hasOwn(cfg.messages,name)?cfg.messages[name]:'';
        const list=Array.isArray(values)?values:[values];
        return text.replace(/\$([1-9$])/g,(_,n)=>n==='$'?'$':String(list[n-1]??''));
      }
    }};
    let values=copy(cfg.values);
    const change=(set,remove,cb)=>{
      const copyState=Object.assign(Object.create(null),values,set);
      for(const k of remove)delete copyState[k];
      if(new TextEncoder().encode(JSON.stringify(copyState)).length>65536)throw new Error('Storage quota');
      values=copyState;
      send({kind:'write',set,remove});
      return complete(cb);
    };
    if(cfg.storage) {
      const local={
        get:(keys,cb)=>{
          if(typeof keys==='function'){cb=keys;keys=null}
          const defaults=keys&&typeof keys==='object'&&!Array.isArray(keys);
          const names=keys==null?Object.keys(values):typeof keys==='string'?[keys]:defaults?Object.keys(keys):keys;
          const result=Object.create(null);
          for(const name of names) {
            if(Object.hasOwn(values,name))result[name]=copy(values[name]);
            else if(defaults)result[name]=copy(keys[name]);
          }
          return complete(cb,result);
        },
        set:(obj,cb)=>change(copy(obj),[],cb),
        remove:(keys,cb)=>change({},Array.isArray(keys)?keys:[keys],cb),
        clear:cb=>change({},Object.keys(values),cb),
        getKeys:cb=>complete(cb,Object.keys(values)),
        onChanged:changed.public,
      };
      chrome.storage={local,onChanged:changed.public};
    }
    Object.defineProperty(globalThis,'chrome',{value:Object.freeze(chrome)});
    addEventListener('error',()=>send({kind:'failed'}));
    addEventListener('unhandledrejection',()=>send({kind:'failed'}));
    addEventListener('message',event=>{
      if(!background&&event.source!==parent)return;
      const m=event.data;
      if(!m||!event.isTrusted)return;
      if(m.kind==='store'&&cfg.storage){
        values=copy(m.values);
        if(Object.keys(m.delta).length)for(const listener of changed.listeners)listener(copy(m.delta),'local');
      }else if(m.kind==='request'&&background){
        let replied=false,wait=false;
        const reply=message=>{
          if(!replied){replied=true;send({kind:'response',id:m.id,message})}
        };
        for(const listener of onMessage.listeners){
          const result=listener(copy(m.message),{id:cfg.extension_id},reply);
          if(result?.then){wait=true;result.then(reply)}
          else if(result===true)wait=true;
        }
        if(!wait&&!replied)reply();
      }else if(m.kind==='response'&&!background){
        const callback=pending.get(m.id);
        if(callback){pending.delete(m.id);callback(m.message)}
      }
    });
    if(!background)addEventListener('load',()=>send({kind:'ready'}),{once:true});
  }
  const packageConfig={extension_id:config.extension_id,manifest:config.manifest,messages:config.messages,
    background:!!config.worker,storage,values:state};
  const boot=background=>'('+install.toString()+')('+JSON.stringify(packageConfig).replace(/</g,'\\u003c')+','+background+');\n';
  let calls=0;
  const receive=(input,fromWorker)=>{
    if(failed||finished)return;
    try {
      const text=JSON.stringify(input);
      if(++calls>1024||!text||new TextEncoder().encode(text).length>131072)throw new Error();
      const msg=JSON.parse(text);
      if(msg.kind==='failed'){stop();return}
      if(msg.kind==='ready'&&!fromWorker){
        ready=true;
        save.disabled=!allowSave;
        status.textContent=allowSave?'设置只在点击保存后写入本站。':'本次不保留修改。';
        if(storage)frame.contentWindow.postMessage({kind:'store',values:state,delta:{}},'*');
        location.hash=dirty?'dirty':'ready';
      }else if(msg.kind==='request'&&!fromWorker&&worker)worker.postMessage(msg);
      else if(msg.kind==='response'&&fromWorker)frame.contentWindow.postMessage(msg,'*');
      else if(msg.kind==='write'&&storage){
        if(!msg.set||typeof msg.set!=='object'||Array.isArray(msg.set)||!Array.isArray(msg.remove))throw new Error();
        const next=Object.assign(Object.create(null),state),delta=Object.create(null);
        for(const name of [...Object.keys(msg.set),...msg.remove]){
          if(typeof name!=='string'||name.length>256||['constructor','prototype','__proto__'].includes(name))throw new Error();
          const oldValue=next[name];
          if(Object.hasOwn(msg.set,name))next[name]=msg.set[name];
          else delete next[name];
          if(JSON.stringify(oldValue)!==JSON.stringify(next[name]))delta[name]={oldValue,newValue:next[name]};
        }
        if(new TextEncoder().encode(JSON.stringify(next)).length>65536)throw new Error();
        state=next;
        if(Object.keys(delta).length) {
          if(!dirty&&ready)location.hash='dirty';
          dirty=true;
          const update={kind:'store',values:state,delta};
          frame.contentWindow?.postMessage(update,'*');
          worker?.postMessage(update);
        }
      }else throw new Error();
    }catch{stop()}
  };
  try{
    addEventListener('message',event=>{
      if(event.isTrusted&&event.source===frame.contentWindow)receive(event.data,false);
    });
    if(config.worker){
      const script=new Blob([boot(true),config.worker],{type:'text/javascript'});
      const url=URL.createObjectURL(script);
      worker=new Worker(url,{name:'Zhi local extension'});
      worker.addEventListener('message',e=>receive(e.data,true));
      worker.addEventListener('error',stop);
      URL.revokeObjectURL(url);
    }
    addEventListener('pagehide',()=>worker?.terminate(),{once:true});
    const template=document.createElement('template');
    template.innerHTML=config.html;
    const markup=template.content;
    if(markup.querySelector('iframe,frame,embed,object,base,meta[http-equiv],input[type=password],input[type=file]'))
      throw new Error();
    for(const el of markup.querySelectorAll('*')) {
      if([...el.attributes].some(a=>/^on/i.test(a.name)))throw new Error();
    }
    const local=name=>{
      const path=String(name||'').replace(/^\.\//,'');
      if(!Object.hasOwn(config.files,path))throw new Error();
      return config.files[path];
    };
    for(const el of markup.querySelectorAll('script')){
      if(!el.hasAttribute('src')||!['','text/javascript','application/javascript'].includes(el.type))throw new Error();
      const replacement=document.createElement('script');
      replacement.textContent=local(el.getAttribute('src')).replace(/<\/script/gi,'<\\/script');
      if(el.defer){el.remove();markup.append(replacement)}
      else el.replaceWith(replacement);
    }
    for(const el of markup.querySelectorAll('link')){
      if(el.rel==='stylesheet'){
        const replacement=document.createElement('style');
        replacement.textContent=local(el.getAttribute('href')).replace(/<\/style/gi,'<\\/style');
        el.replaceWith(replacement);
      } else el.remove();
    }
    const policy="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; "+
      "worker-src 'none'; frame-src 'none'; object-src 'none'; connect-src 'none'; base-uri 'none'; form-action 'none'";
    frame.srcdoc='<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="'+policy+
      '"><script>'+boot(false)+'<\/script>'+template.innerHTML;
    setTimeout(()=>{if(!ready&&!finished)stop()},15000);
  }catch{stop()}
}
