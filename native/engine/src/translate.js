// Runs inside the verified main-document world, never inside a user-script
// realm. A provider sees only bounded plain text. It cannot select an element,
// introduce markup, read a form, or reapply its result to another document.
function zhiTranslation(args){
  'use strict';
  const a=args.action, state=globalThis.__zhiPage;
  const fail=message=>({ok:false,message});
  if(!state||args.lease!=='0'||location.href!==args.url||top!==self||!document.body)
    return fail('原页面已变化，翻译已取消');
  if(a.op!=='translate_restore'&&state.restricted())
    return fail('通话、受保护媒体或已填写凭据的网页不能翻译');
  const tx=state.translations??={serial:0,batches:new Map(),records:new Map(),bytes:0};
  const clock=performance.now();
  for(const [key,b] of tx.batches)if(clock>=b.expires||b.url!==args.url)tx.batches.delete(key);
  const forbidden=[
    'script','style','template','noscript','iframe','object','embed','canvas','svg','math',
    'audio','video','img','picture','button','select','option','input','textarea','label','form',
    'kbd','samp','code','pre','nav','aside','menu','details:not([open])','dialog','a[download]',
    '[role=button]','[role=textbox]','[role=combobox]','[role=form]','[role=menu]','[role=navigation]',
    '[role=tab]','[role=link]','[role=dialog]','[contenteditable]','[aria-hidden=true]','[hidden]','[inert]',
    '[translate=no]','.notranslate','[autocomplete]','[data-private]','[data-sensitive]'
  ].join(',');
  const secret=/(?:pass(?:word|code)?|passwd|secret|security|token|payment|private|otp|captcha|credential|auth|username|login|credit|bank|ssn|verification|one.time|cardnumber|cvv|pin.code|e.?mail|phone|mobile|tel(?:ephone)?\b|address|密码|密钥|口令|令牌|银行|支付|转账|验证码|身份|账号|账户|邮箱|手机|电话|地址|登录)/iu;
  const unsafe=text=>secret.test(text)||/(?:\d[ -]*){6,}|[\w-]{32,}|[\w.+-]{1,96}@[a-z0-9.-]+\.[a-z]{2,}|(?:bearer|cookie|session.?id|api.?key)\s*[:=]/iu.test(text);
  const eligible=node=>{
    const p=node.parentElement;
    if(!p||!node.isConnected||p.closest(forbidden)||p.isContentEditable||p.ownerDocument!==document||
       !p.checkVisibility({checkOpacity:true,checkVisibilityCSS:true}))return false;
    if(secret.test([p.id,p.className,p.getAttribute('aria-label')].join(' ').slice(0,512)))return false;
    const r=document.createRange();r.selectNodeContents(node);
    return r.getClientRects().length>0;
  };
  const current=r=>r.node.parentElement===r.parent&&r.node.previousSibling===r.prev&&r.node.nextSibling===r.next&&
    r.node.data===r.last&&r.parent.id===r.ident&&eligible(r.node);
  const remember=node=>({node,parent:node.parentElement,prev:node.previousSibling,next:node.nextSibling,
    ident:node.parentElement.id,source:node.data,last:node.data,parts:[]});
  const keepScroll=fn=>{
    const x=scrollX,y=scrollY;
    const result=fn();
    scrollTo({left:x,top:y,behavior:'instant'});
    return result;
  };
  if(a.op==='translate_restore'){
    tx.batches.clear();
    return keepScroll(()=>{
      let restored=0,skipped=0;
      for(const r of tx.records.values()){
        if(!current(r)){skipped++;continue}
        r.node.data=r.source;restored++;
      }
      tx.records.clear();tx.bytes=0;
      return {ok:true,restored,skipped};
    });
  }
  if(a.op==='translate_scan'){
    const selected=a.selection?getSelection():null;
    if(a.selection&&(!selected||selected.isCollapsed||selected.rangeCount!==1))
      return fail('请先选中需要翻译的普通网页正文');
    const selection=selected?.getRangeAt(0);
    const batch='d'+args.doc+'r'+(++tx.serial);
    const nodes=new Map(),segments=[];
    const walker=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);
    let node,count=0,total=0,more=false;
    scan:while((node=walker.nextNode())&&count++<20000){
      if(!node.length||node.length>65536||!node.data.trim()||
         (selection&&!selection.intersectsNode(node))||!eligible(node))continue;
      const old=tx.records.get(node);
      if(old&&(!current(old)||selection))continue;
      const r=old||remember(node);
      if(unsafe(r.source))continue;
      let start=selection&&selection.startContainer===node?selection.startOffset:0;
      const end=selection&&selection.endContainer===node?selection.endOffset:r.source.length;
      const done=[...r.parts].sort((p,q)=>p.start-q.start);
      while(start<end){
        const match=done.find(p=>p.start<=start&&p.end>start);
        if(match){start=match.end;continue}
        const limit=Math.min(end,done.find(p=>p.start>start)?.start??end);
        // Cap at Unicode code points and retain the original UTF-16 offsets.
        const chunk=Array.from(r.source.slice(start,Math.min(limit,start+2000))).slice(0,1000).join('');
        const text=chunk.trim(),offset=start+chunk.length-chunk.trimStart().length;
        start+=chunk.length;
        if(!text||!/[\p{L}]/u.test(text)||unsafe(text))continue;
        const chars=Array.from(text).length;
        if(segments.length>=40||total+chars>8000){more=true;break scan}
        const id='s'+(nodes.size+1);
        nodes.set(id,{r,start:offset,end:offset+text.length,last:r.last});
        segments.push({id,text});total+=chars;
      }
    }
    if(selection&&!segments.length)return fail('选段为空、已翻译，或属于表单和敏感内容');
    if(tx.records.size>=2048||tx.bytes>=2097152)return fail('本页翻译已达上限，可以还原后分段翻译');
    while(tx.batches.size>=4)tx.batches.delete(tx.batches.keys().next().value);
    if(nodes.size)tx.batches.set(batch,{url:args.url,expires:clock+120000,nodes});
    return {ok:true,batch,segments,more,truncated:count>20000};
  }
  if(a.op!=='translate_apply')return fail('操作不受支持');
  const batch=tx.batches.get(a.batch);
  tx.batches.delete(a.batch);
  if(!batch||!Array.isArray(a.values)||a.values.length>40)return fail('翻译批次已过期，请重新读取网页');
  const grouped=new Map(),seen=new Set();
  let chars=0,skipped=0;
  for(const pair of a.values){
    if(!Array.isArray(pair)||pair.length!==2)return fail('译文结构不正确');
    const [id,value]=pair,entry=batch.nodes.get(id);
    if(!entry||seen.has(id)||typeof value!=='string'||value.length>8192||
        /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u202a-\u202e\u2066-\u2069]/u.test(value))
      return fail('译文标识或格式无效');
    const n=Array.from(value).length;
    if(n>4000||(chars+=n)>32000)return fail('译文超过单次限制');
    seen.add(id);
    const {r,start,end,last}=entry;
    if(!value.trim()||r.last!==last||!current(r)||r.parts.some(p=>p.start<end&&start<p.end)||
       (tx.records.has(r.node)&&tx.records.get(r.node)!==r)){skipped++;continue}
    if(!grouped.has(r))grouped.set(r,[]);
    grouped.get(r).push({start,end,value:a.bilingual?r.source.slice(start,end)+'　'+value.trim():value.trim()});
  }
  return keepScroll(()=>{
    let applied=0;
    for(const [r,parts] of grouped){
      if(!current(r)){skipped+=parts.length;continue}
      const combined=r.parts.concat(parts).sort((p,q)=>p.start-q.start);
      let at=0,out='';
      for(const p of combined){out+=r.source.slice(at,p.start)+p.value;at=p.end}
      out+=r.source.slice(at);
      const extra=(tx.records.has(r.node)?out.length-r.last.length:r.source.length+out.length)*2;
      if(tx.bytes+extra>2097152||tx.records.size>=2048){skipped+=parts.length;continue}
      // Text.data never parses markup, even if the translation contains HTML.
      r.node.data=out;r.last=out;r.parts=combined;
      tx.records.set(r.node,r);tx.bytes+=extra;applied+=parts.length;
    }
    return {ok:true,applied,skipped:skipped+batch.nodes.size-seen.size};
  });
}
