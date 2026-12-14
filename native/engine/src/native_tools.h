#pragma once
#include "browser.h"
#include <wincrypt.h>

namespace zhi {
// Merely relaying a launch argument must not open a file. Selection or a
// separate native confirmation grants authority to the preview, which checks
// the ancestry and the final opened handle again.
inline bool safe_local_name(const std::wstring& path) {
  if (path.size()<5 || path.size()>=MAX_PATH-18 ||
      !((path[0]>=L'a' && path[0]<=L'z') || (path[0]>=L'A' && path[0]<=L'Z')) ||
      path[1]!=L':' || path[2]!=L'\\' || path.find_first_of(L":/<>\"|?*",2)!=std::wstring::npos ||
      path.ends_with(L"\\")) return false;
  for (const auto ch:path) if (ch<32 || ch==127 || (ch>=0x202a && ch<=0x202e) ||
      (ch>=0x2066 && ch<=0x2069)) return false;
  for (size_t i=3;i<path.size();) {
    const auto next=path.find(L'\\',i);
    auto part=path.substr(i,next-i);
    if (part.empty() || part.back()==L'.' || part.back()==L' ') return false;
    auto base=part.substr(0,part.find(L'.'));
    while (!base.empty() && base.back()==L' ') base.pop_back();
    for (auto& ch:base) if (ch>=L'a' && ch<=L'z') ch=static_cast<wchar_t>(ch-32);
    if (base==L"CON" || base==L"AUX" || base==L"PRN" || base==L"NUL" ||
        base==L"CONIN$" || base==L"CONOUT$" ||
        (base.size()==4 && (base.starts_with(L"COM") || base.starts_with(L"LPT")) &&
         std::wstring_view(L"0123456789\u00b9\u00b2\u00b3").find(base.back())!=std::wstring_view::npos))
      return false;
    if (next==std::wstring::npos) break;
    i=next+1;
  }
  const auto drive=GetDriveTypeW(path.substr(0,3).c_str());
  return drive==DRIVE_FIXED || drive==DRIVE_REMOVABLE;
}
inline bool local_file(const std::wstring& path,bool existing) {
  if (!safe_local_name(path)) return false;
  for (size_t i=3;;) {
    i=path.find(L'\\',i);
    if (i==std::wstring::npos) break;
    const auto attributes=GetFileAttributesW(path.substr(0,i).c_str());
    if (attributes==INVALID_FILE_ATTRIBUTES || attributes&FILE_ATTRIBUTE_REPARSE_POINT ||
        !(attributes&FILE_ATTRIBUTE_DIRECTORY)) return false;
    ++i;
  }
  WIN32_FILE_ATTRIBUTE_DATA meta{};
  if (!GetFileAttributesExW(path.c_str(),GetFileExInfoStandard,&meta))
    return !existing && GetLastError()==ERROR_FILE_NOT_FOUND;
  return existing && !(meta.dwFileAttributes&(FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT)) &&
      !meta.nFileSizeHigh && meta.nFileSizeLow<=64*1024*1024;
}

class PdfJob final: public CefPdfPrintCallback {
 public:
  PdfJob(PageBinding p,Id request,std::wstring temp,std::wstring output):
      page_(p),doc_(p->doc),request_(request),location_(p->location),temp_(std::move(temp)),output_(std::move(output)){}
  void OnPdfPrintFinished(const CefString& path,bool ok) override {
    page_->pdf=false;
    bool unchanged=page_->alive && page_->doc==doc_ && page_->location==location_ && page_->protected_doc!=doc_;
    bool saved=unchanged && ok && path.ToWString()==temp_ && local_file(output_,false) &&
      MoveFileExW(temp_.c_str(),output_.c_str(),MOVEFILE_WRITE_THROUGH);
    if (!saved) DeleteFileW(temp_.c_str());
    if (!engine || engine->stopping) return;
    if (saved) emit(page_->tab,page_->route->env,doc_,"result",Object().flag("ok",true),request_);
    else reject(page_->tab,page_->route->env,doc_,"PDF 未保存，网页已变化、文件已存在或磁盘不可写",request_);
  }
 private:
  PageBinding page_;
  Id doc_,request_,location_;
  std::wstring temp_,output_;
  IMPLEMENT_REFCOUNTING(PdfJob);
};

inline void Tab::save_pdf(const Dict& d) {
  const auto key=ident(d,"request");
  const auto output=d->GetString("path").ToWString();
  if (!key || ident(d,"doc")!=doc() || !doc() || !ready() || !browser_ || navigating_ || lease_ ||
      !surface_->view().visible || page_->pdf || protected_page() || !local_file(output,false) ||
      _wcsicmp(output.c_str()+output.size()-4,L".pdf")) {
    fail("请从原网页另存到本机的新 PDF 文件",key);return;
  }
  wchar_t temp[MAX_PATH]{};
  auto directory=output.substr(0,output.find_last_of(L'\\')+1);
  if (!GetTempFileNameW(directory.c_str(),L"zhi",0,temp)) {fail("无法创建 PDF 临时文件",key);return;}
  auto staged=std::wstring(temp)+L".pdf";
  if (!MoveFileExW(temp,staged.c_str(),MOVEFILE_WRITE_THROUGH)) {
    DeleteFileW(temp);fail("无法准备 PDF 临时文件",key);return;
  }
  CefPdfPrintSettings settings;
  settings.print_background=1;
  page_->pdf=true;
  browser_->GetHost()->PrintToPDF(staged,settings,new PdfJob(page_,key,staged,output));
}

inline void Tab::origin_command(const Dict& d) {
  const bool fill=str(d,"cmd")=="credential";
  auto action=Object(d->Copy(false)).text("op",fill?"credential":"clear_origin");
  if (fill) action.text("bound_url",current_url_);
  Operation op{ident(d,"doc"),ident(d,"request"),0,"",action.d};
  if (!op.request || !permitted(op) || lease_ || !ready() || !surface_->view().visible ||
      !origin_requests_.insert(op.request).second || origin_requests_.size()>1024) {
    error(op,"目标、来源或授权已过期");return;
  }
  if (fill) {
    if (env()!=ident(d,"env") || page_->route->temporary || script_doc_==doc() || protected_page() ||
        browser_->GetHost()->HasDevTools() || !watching_ || unique_context_.empty()) {
      error(op,"请关闭调试、停用脚本并刷新原登录页，之后重试");return;
    }
    credential(std::move(op));
    return;
  }
  const auto origin=str(d,"origin");
  if (!d->GetBool("data") && d->GetBool("cookies")) {
    auto manager=engine->contexts.at(env())->GetCookieManager(nullptr);
    if (!manager || !manager->DeleteCookies(origin,"",new DeletedCookies([page=page_,op](int count){
        if (count<0) reject(page->tab,page->route->env,op.doc,"清理本站 Cookie 失败",op.request);
        else emit(page->tab,page->route->env,op.doc,"result",
            Object().flag("ok",true).integer("cookies",count),op.request);
    }))) error(op,"本站 Cookie 当前无法访问");
  } else if (d->GetBool("data") && !d->GetBool("cookies")) {
    op.step="clear_origin";
    method(op,"Storage.clearDataForOrigin",Object().text("origin",origin)
        .text("storageTypes","local_storage,indexeddb,cache_storage,service_workers,websql,file_systems"));
  } else error(op,"请指定单项清理范围");
}

inline void Tab::credential(Operation op) {
  const auto origin=str(op.action,"origin");
  if (!origin.starts_with("https://")) {
    // A production UI never exports this marker. Neither a profile option,
    // command-line switch nor a page can opt into the synthetic HTTP fixture.
    auto ui=GetModuleHandleW(L"zhi_ui.dll");
    if (!origin.starts_with("http://127.0.0.1:") || !ui || !GetProcAddress(ui,"zhi_qa_synthetic_login")) {
      error(op,"仅可在安全来源填写");return;
    }
  }
  auto encrypted=CefBase64Decode(op.action->GetString("sealed"));
  if (!encrypted || encrypted->GetSize()>32768 || !encrypted->GetSize()) {error(op,"密码记录无效");return;}
  std::vector<BYTE> bytes(encrypted->GetSize());
  encrypted->GetData(bytes.data(),bytes.size(),0);
  auto scope="zhi.vault/1/"+std::to_string(env())+"/"+origin;
  DATA_BLOB input{static_cast<DWORD>(bytes.size()),bytes.data()};
  DATA_BLOB entropy{static_cast<DWORD>(scope.size()),reinterpret_cast<BYTE*>(scope.data())};
  DATA_BLOB plain{};
  if (!CryptUnprotectData(&input,nullptr,&entropy,nullptr,nullptr,CRYPTPROTECT_UI_FORBIDDEN,&plain)) {
    error(op,"Windows 无法解密，原记录已保留");return;
  }
  auto pair=CefParseJSON(plain.pbData,plain.cbData,JSON_PARSER_RFC);
  SecureZeroMemory(plain.pbData,plain.cbData);
  LocalFree(plain.pbData);
  if (!pair || pair->GetType()!=VTYPE_LIST || pair->GetList()->GetSize()!=2 ||
      pair->GetList()->GetType(0)!=VTYPE_STRING || pair->GetList()->GetType(1)!=VTYPE_STRING) {
    error(op,"密码记录结构无效");return;
  }
  // Never concatenate credentials into script source. CDP passes them as
  // arguments to a fixed, isolated, non-privileged DOM function. Only a
  // boolean status is returned, even on rejected forms.
  auto code=R"Zhi(function(origin,credentials,url){
    'use strict';
    if(top!==self||!isSecureContext||origin!==location.origin||location.href!==url||
       document.visibilityState!=='visible'||!Array.isArray(credentials)||credentials.length!==2||
       credentials.some(v=>typeof v!=='string'||!v.length||/[\x00-\x1f\x7f]/.test(v)))return false;
    const visible=el=>{
      if(!el?.isConnected||el.disabled||el.readOnly||el.closest('[hidden],[inert],[aria-hidden=true]')||
         !el.checkVisibility({checkOpacity:true,checkVisibilityCSS:true}))return false;
      const r=el.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2;
      return r.width>=32&&r.height>=12&&document.elementFromPoint(x,y)===el;
    };
    const list=document.querySelectorAll('input[type=password]');
    if(list.length!==1||!visible(list[0]))return false;
    const p=list[0],f=p.form;
    if(!f||!f.contains(p)||p.value.length||f.method!=='post'||new URL(f.action).origin!==origin||
       (f.target&&f.target!=='_self')||!['','off','on','current-password'].includes(p.autocomplete)||
       /(?:new|reset|register|signup|change|confirm|repeat|otp|captcha|修改|注册|确认)/i.test(p.id+' '+p.name))return false;
    const controls=document.querySelectorAll('input,button,select,textarea');
    if(controls.length>1024)return false;
    const owned=Array.from(controls).filter(el=>el.form===f);
    if(owned.some(el=>!f.contains(el)||/(?:one-time-code|new-password|cc-|webauthn)/i.test(el.autocomplete)||
       (el.hasAttribute('formaction')&&new URL(el.formAction).origin!==origin)||
       (el.hasAttribute('formmethod')&&el.formMethod!=='post')||
       (el.hasAttribute('formtarget')&&el.formTarget!=='_self')))return false;
    const candidates=owned.filter(el=>el instanceof HTMLInputElement&&['text','email'].includes(el.type)&&
      visible(el)&&['','off','on','username','email'].includes(el.autocomplete));
    if(candidates.length!==1)return false;
    const u=candidates[0];
    if((u.value&&u.value!==credentials[0])||(u.maxLength>=0&&credentials[0].length>u.maxLength)||
       (p.maxLength>=0&&credentials[1].length>p.maxLength))return false;
    const setter=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set;
    setter.call(u,credentials[0]);setter.call(p,credentials[1]);
    for(const el of [u,p])el.dispatchEvent(new Event('input',{bubbles:true}));
    return true;
  })Zhi";
  auto args=CefListValue::Create();
  args->SetSize(3);
  auto target=Object().text("value",origin);
  auto secret=CefDictionaryValue::Create();
  secret->SetValue("value",pair);
  args->SetDictionary(0,target.d);args->SetDictionary(1,secret);
  args->SetDictionary(2,Object().text("value",current_url_).d);
  auto params=Object().text("uniqueContextId",unique_context_).text("functionDeclaration",code)
      .flag("returnByValue",true).flag("userGesture",false).flag("silent",true);
  params.d->SetList("arguments",args);
  credential_doc_=doc();
  refresh_protection();
  op.action->Remove("sealed");
  op.step="credential";
  method(op,"Runtime.callFunctionOn",params);
}

}  // namespace zhi
