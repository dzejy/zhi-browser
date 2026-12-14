// Evaluated in a fresh non-universal Chromium isolated world per package
// invocation. No native binding, browser extension id, or cross-origin network
// helper exists here. Storage mutations are committed as one result on success.
async function zhiPackage(args){
  'use strict';
  if(top!==self||args.origin!==location.origin||args.url!==location.href)return {ok:false};
  let style;
  try{
    const root=document.head||document.documentElement;
    const grant=new Set(args.grants||[]);
    const api=Object.create(null);
    const state=Object.assign(Object.create(null),args.values||{});
    const copy=structuredClone.bind(globalThis);
    const jarKey='\u0001zhi.private.preferences.v1';
    const keysOf=()=>Object.keys(state).filter(k=>args.manifest||k!==jarKey);
    let changed=false;
    const checkKey=key=>{
      if(typeof key!=='string'||key.length>256||(!args.manifest && key===jarKey)||
         ['__proto__','constructor','prototype'].includes(key))throw new Error();
    };
    const normalize=(key,value)=>{
      checkKey(key);
      const bytes=JSON.stringify(value);
      if(!bytes||bytes.length>65536)throw new Error();
      return JSON.parse(bytes);
    };
    const listeners=new Map();
    let seq=0,events=0;
    const watch=(key,fn)=>{
      checkKey(key);
      if(typeof fn!=='function'||listeners.size>=64)throw new Error();
      listeners.set(++seq,{key,fn});
      return seq;
    };
    const publish=(key,prev,next)=>{
      if(!listeners.size||JSON.stringify(prev)===JSON.stringify(next))return;
      for(const [id,v] of [...listeners]){
        if(v.key!==key||!listeners.has(id))continue;
        if(++events>256)throw new Error('Value event limit');
        v.fn(key,copy(prev),copy(next),false);
      }
    };
    const save=(key,value)=>{
      const next=normalize(key,value),prev=state[key];
      state[key]=next;changed=true;publish(key,prev,next);
    };
    const drop=key=>{checkKey(key);const prev=state[key];delete state[key];changed=true;publish(key,prev,undefined)};
    const saveMany=values=>{
      if(!values||typeof values!=='object'||Array.isArray(values))throw new Error();
      const entries=Object.entries(values).map(([key,value])=>[key,normalize(key,value)]);
      const previous=entries.map(([key])=>state[key]);
      for(const [key,value] of entries)state[key]=value;
      if(entries.length)changed=true;
      entries.forEach(([key,value],i)=>publish(key,previous[i],value));
    };
    const dropMany=keys=>{
      if(!Array.isArray(keys))throw new Error();
      keys.forEach(checkKey);keys.forEach(drop);
    };
    const getMany=keys=>{
      const defaults=keys!==null&&typeof keys==='object'&&!Array.isArray(keys);
      const requested=keys==null?keysOf():typeof keys==='string'?[keys]:defaults?Object.keys(keys):keys;
      if(!Array.isArray(requested))throw new Error();
      const out=Object.create(null);
      for(const key of requested){
        checkKey(key);
        if(Object.hasOwn(state,key))out[key]=copy(state[key]);
        else if(defaults)out[key]=copy(keys[key]);
      }
      return out;
    };
    const resources=Object.create(null),meta=Object.create(null);
    const source=String(args.script||'').trimStart();
    if(!args.manifest&&source.startsWith('// ==UserScript==')){
      const end=source.indexOf('// ==/UserScript==');
      if(end===-1||end>24597)throw new Error();
      for(const line of source.slice(0,end).split(/\r?\n/)){
        const pair=line.trim().match(/^\/\/\s*@(name|namespace|version|description|resource)\s+(.+)$/);
        if(!pair)continue;
        if(pair[1]!=='resource'){meta[pair[1]]=pair[2].trim();continue}
        const record=pair[2].trim().match(/^([\w.-]{1,64})\s+(data:text\/(?:plain(?:;charset=utf-8)?|css),\S*)$/);
        if(!record||record[2].length>8192||Object.hasOwn(resources,record[1]))throw new Error();
        resources[record[1]]=record[2];
      }
    }
    const resource=name=>{
      if(!Object.hasOwn(resources,name))throw new Error();
      return resources[name];
    };
    const css=source=>{
      const style=document.createElement('style');
      style.textContent=String(source);
      root.append(style);
      if(!style.sheet){style.remove();throw new Error()}
      return style;
    };
    const addElement=(...params)=>{
      const parent=params[0] instanceof Element?params.shift():root;
      const [tag,attrs]=params;
      if(!/^(span|div|style|p|aside|button|strong|small|b|label)$/i.test(tag))throw new Error();
      const element=document.createElement(tag);
      for(const [attr,value] of Object.entries(attrs||{})){
        if(attr==='textContent')element.textContent=String(value);
        else if(/^(id|class|type|title|style|role|aria-[a-z-]+)$/.test(attr))element.setAttribute(attr,String(value));
        else throw new Error();
      }
      parent.append(element);return element;
    };
    const methods={
      getValue:(key,fallback)=>{checkKey(key);return copy(Object.hasOwn(state,key)?state[key]:fallback)},
      setValue:save,deleteValue:drop,listValues:keysOf,
      addValueChangeListener:watch,removeValueChangeListener:id=>listeners.delete(id),
      getValues:getMany,setValues:saveMany,deleteValues:dropMany,
      getResourceText:name=>{
        const data=resource(name);
        return decodeURIComponent(data.slice(data.indexOf(',')+1));
      },
      getResourceURL:resource,getResourceUrl:resource,
      addStyle:css,addElement,log:(...items)=>console.log(...items),
    };
    const gm=Object.create(null);
    if(!args.manifest){
      api.GM_info=Object.freeze({scriptHandler:'Zhi Browser',script:Object.freeze(meta)});
      gm.info=api.GM_info;
    }
    for(const [name,fn] of Object.entries(methods)){
      if(grant.has('GM_'+name))api['GM_'+name]=fn;
      if(grant.has('GM.'+name))gm[name]=async(...a)=>fn(...a);
    }
    // Compatibility here uses the document's own network context. There is
    // no browser-process proxy, cookie reader, or host-origin privilege.
    const pending=[],controllers=new Set(),now=performance.now.bind(performance);
    const until=now()+6000, net=fetch.bind(globalThis);
    let active=true,queries=0,bytesLeft=524288;
    const current=()=>active && now()<until && args.origin===location.origin && args.url===location.href;
    const finish=()=>{active=false;for(const c of controllers)c.abort()};
    const target=raw=>{
      if(!current()||typeof raw!=='string'||!raw||raw.length>4096)throw new Error();
      const u=new URL(raw,args.url);
      if(!['http:','https:'].includes(u.protocol)||u.origin!==args.origin||u.username||u.password)throw new Error();
      return u.href;
    };
    const local=(input,modern)=>{
      const controller=new AbortController();
      const abort=()=>controller.abort();
      const allowed=['url','timeout','onabort','onload','ontimeout','onerror','responseType','anonymous','method'];
      const d=Object.assign(Object.create(null),input);
      let timer,timeout=false;
      const notify=(key,response)=>{if(current()&&typeof d[key]==='function')d[key](response)};
      async function read(){
        if(++queries>6||Object.keys(d).some(k=>!allowed.includes(k))||
           (d.method??'GET').toUpperCase()!=='GET'||!['','text','json'].includes(d.responseType??'')||
           (d.anonymous!==undefined && d.anonymous!==true)||
           (d.timeout!==undefined && (!Number.isInteger(d.timeout)||d.timeout<=0))) throw new Error();
        const url=target(d.url);
        controllers.add(controller);
        timer=setTimeout(()=>{timeout=true;abort()},Math.max(1,Math.min(until-now()-40,d.timeout??4000)));
        const response=await net(url,{method:'GET',credentials:'omit',mode:'same-origin',redirect:'error',
          cache:'no-store',referrerPolicy:'no-referrer',signal:controller.signal});
        if(!current()||target(response.url)!==url.split('#')[0]||
           Number(response.headers.get('content-length'))>Math.min(262144,bytesLeft))throw new Error();
        const reader=response.body?.getReader(),decoder=new TextDecoder();
        let size=0,text='';
        if(reader)for(;;){
          const {value,done}=await reader.read();
          if(done)break;
          bytesLeft-=value.byteLength;size+=value.byteLength;
          if(!current()||size>262144||bytesLeft<0)throw new Error();
          text+=decoder.decode(value,{stream:true});
        }
        text+=decoder.decode();
        if(!current()||controller.signal.aborted)throw new Error();
        return {readyState:4,status:response.status,statusText:response.statusText,
          responseText:text,response:d.responseType==='json'?JSON.parse(text):text,
          finalUrl:response.url,responseHeaders:''};
      }
      const result=read().then(value=>{notify('onload',value);return value},()=>{
        const reason=timeout?'ontimeout':controller.signal.aborted?'onabort':'onerror';
        abort();
        const error={status:0,readyState:4,error:reason};
        notify(reason,error);throw error;
      }).finally(()=>{clearTimeout(timer);controllers.delete(controller)});
      // Legacy callbacks need not attach a rejection handler. Never retain
      // an unbounded array of rejected requests or grant post-run callbacks.
      result.catch(()=>{});
      if(queries<=6)pending.push(result);
      return modern?Object.assign(result,{abort}):Object.freeze({abort});
    };
    if(grant.has('GM_xmlhttpRequest'))api.GM_xmlhttpRequest=d=>local(d,false);
    if(grant.has('GM.xmlHttpRequest'))gm.xmlHttpRequest=d=>local(d,true);
    if(grant.has('GM.xmlhttpRequest'))gm.xmlhttpRequest=d=>local(d,true);
    // Legacy preference scripts may use cookie methods. Store an explicitly
    // private jar per script version + granted origin; it never reaches the
    // HTTP cookie store, document.cookie, request headers or other scripts.
    if(!args.manifest && (grant.has('GM_cookie')||grant.has('GM.cookie'))){
      const jar=Object.assign(Object.create(null),state[jarKey]||{});
      const operate=(method,d)=>{
        if(!current()||!['set','list','delete'].includes(method)||!d||
           Object.keys(d).some(k=>!['name','value','url','path'].includes(k))||
           (d.path!==undefined && d.path!=='/'))throw new Error();
        if(d.url!==undefined)target(d.url);
        const name=d.name;
        if(name!==undefined||method!=='list'){
          checkKey(name);
          if(!/^[\w.-]{1,64}$/.test(name))throw new Error();
        }
        if(method==='list')return Object.keys(jar).filter(k=>name===undefined||k===name)
          .map(k=>({name:k,value:jar[k],domain:location.hostname,path:'/',hostOnly:true,isolated:true}));
        if(method==='set'){
          if(typeof d.value!=='string'||d.value.length>2048||/[\x00-\x1f\x7f]/.test(d.value)||
             (!Object.hasOwn(jar,name)&&Object.keys(jar).length>=32))throw new Error();
          jar[name]=d.value;
        }else delete jar[name];
        changed=true;state[jarKey]=jar;
      };
      const cookie=(method,d={},cb)=>{
        const result=Promise.resolve().then(()=>operate(method,d));
        if(typeof cb!=='function')return result;
        result.then(v=>method==='list'?cb(v,undefined):cb(),()=>
          method==='list'?cb([], 'private only'):cb('private only'));
      };
      for(const method of ['set','list','delete'])cookie[method]=(d,cb)=>cookie(method,d,cb);
      Object.freeze(cookie);
      if(grant.has('GM_cookie'))api.GM_cookie=cookie;
      if(grant.has('GM.cookie'))gm.cookie=cookie;
    }
    // These methods propose work to the native, consent-bound document
    // panel. No synthetic navigation, download, clipboard or OS notification
    // occurs here. The caller can only learn that a proposal was collected.
    const offers=[];
    if(!args.manifest){
      const plain=text=>{
        if(typeof text!=='string'||!text||text.length>160||text.trim()!==text||
            /[\p{C}\p{Zl}\p{Zp}]/u.test(text))throw new Error();
        return text;
      };
      const offer=(kind,text)=>{
        if(!current()||offers.length>=4)throw new Error();
        offers.push({kind,text:plain(text)});
        return Object.freeze({pending:true});
      };
      const link=(raw,file)=>{
        const u=new URL(target(raw));
        if((u.protocol!=='https:'&&u.hostname!=='127.0.0.1')||u.href!==u.origin+u.pathname||
           !/^\/[\w./~-]*$/.test(u.pathname)||/[@?#%\\]/.test(raw)||
           (file&&!/\.(pdf|txt|csv|md|json|tsv|markdown)$/i.test(u.pathname)))throw new Error();
        return u.href;
      };
      const propose={
        notification:(info,title='',image,callback)=>{
          const d=typeof info==='string'?{text:info,title}:info;
          if(!d||image||callback||Object.keys(d).some(k=>!['text','title'].includes(k)))throw new Error();
          return offer('notice',(d.title?plain(d.title)+' · ':'')+plain(d.text));
        },
        setClipboard:(text,type='text/plain')=>{
          if(!['text','text/plain'].includes(type))throw new Error();
          return offer('copy',text);
        },
        openInTab:url=>offer('open',link(url,false)),
        download:info=>{
          if(typeof info==='string')return offer('download',link(info,true));
          if(!info||Object.keys(info).some(k=>!['url','name','filename'].includes(k)))throw new Error();
          return offer('download',link(info.url,true));
        }
      };
      for(const [name,fn] of Object.entries(propose)){
        if(grant.has('GM_'+name))api['GM_'+name]=fn;
        if(grant.has('GM.'+name))gm[name]=async(...values)=>fn(...values);
      }
    }
    if(Object.keys(gm).length)api.GM=Object.freeze(gm);
    if(args.manifest){
      const chrome=Object.create(null);
      chrome.runtime={getManifest:()=>copy(args.manifest)};
      chrome.i18n={getMessage:(id,sub)=>{
        const list=Array.isArray(sub)?sub:[sub];
        const value=Object.hasOwn(args.messages||{},id)?args.messages[id]:'';
        return value.replace(/\$([1-9$])/g,(_,n)=>n==='$'?'$':String(list[n-1]??''));
      }};
      if(grant.has('storage')){
        const done=(cb,value)=>typeof cb==='function'?queueMicrotask(()=>cb(value)):Promise.resolve(value);
        chrome.storage={local:{
          get:(keys,cb)=>{
            if(typeof keys==='function'){cb=keys;keys=null}
            return done(cb,getMany(keys));
          },
          set:(obj,cb)=>{saveMany(obj);return done(cb)},
          remove:(keys,cb)=>{dropMany(Array.isArray(keys)?keys:[keys]);return done(cb)},
          clear:cb=>{for(const k of Object.keys(state))drop(k);return done(cb)}
        }};
      }
      api.chrome=Object.freeze(chrome);
    }
    const run=args.script?new Function(...Object.keys(api),'"use strict";return (async()=>{\n'+args.script+'\n})();'):null;
    if(args.style)style=css(args.style);
    if(run){
      addEventListener('pagehide',finish,{once:true});
      try{
        await run(...Object.values(api));
        if (api.GM_cookie || gm.cookie || api.GM_xmlhttpRequest || gm.xmlHttpRequest || gm.xmlhttpRequest)
          await new Promise(done=>setTimeout(done,0));
        for(let i=0;i<pending.length && i<6;++i)await Promise.allSettled([pending[i]]);
      }finally{
        finish();
        removeEventListener('pagehide',finish);
      }
    }
    const out=offers.length?{ok:true,offers}:{ok:true};
    if(!changed)return out;
    const text=JSON.stringify(state);
    if(new TextEncoder().encode(text).length>65536)throw new Error();
    return {...out,storage:JSON.parse(text)};
  }catch{style?.remove();return {ok:false}}
}
