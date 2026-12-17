// Real UI Automation client. Enumerates only descendants of the caller's
// explicitly owned test HWND and returns only Zhi's semantic nodes. It does
// not inspect the desktop, other apps, page DOM, or passwords. Only a
// synthetic first-keystroke equality flag may be returned for two fields.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <ole2.h>
#include <UIAutomation.h>
#include <wrl/client.h>
#include <string>
#include <iostream>
#include <cstdint>
#include <cstdio>
#include <filesystem>
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "oleaut32.lib")
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "uiautomationcore.lib")
using Microsoft::WRL::ComPtr;
using std::wstring;
struct Auto {
    BSTR p=nullptr;
    wstring text()const {return p?wstring(p,SysStringLen(p)):L"";}
    ~Auto(){SysFreeString(p);}
};
std::string quote(const wstring& text) {
    if(text.empty())return "\"\"";
    int n=WideCharToMultiByte(CP_UTF8,0,text.data(),(int)text.size(),nullptr,0,nullptr,nullptr);
    std::string s(n,' '),out="\"";
    WideCharToMultiByte(CP_UTF8,0,text.data(),(int)text.size(),s.data(),n,nullptr,nullptr);
    for(unsigned char ch:s){
        if(ch=='"'||ch=='\\')out+='\\';
        if(ch>=32)out+=ch;else out+=' ';
    }
    return out+"\"";
}
bool own(HWND h,DWORD id){
    DWORD pid=0;GetWindowThreadProcessId(h,&pid);
    if(pid!=id||!id||!IsWindowVisible(h))return false;
    HANDLE p=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,FALSE,id);
    if(!p)return false;
    WCHAR path[32768]{};DWORD size=32768;
    bool ok=QueryFullProcessImageNameW(p,0,path,&size)&&
        !_wcsicmp(std::filesystem::path(path).filename().c_str(),L"zhi5.exe");
    CloseHandle(p);
    return ok;
}
int inspect(HWND h,DWORD pid,const wstring& desired){
    if(!own(h,pid))return 2;
    ComPtr<IUIAutomation> api;
    if(FAILED(CoCreateInstance(__uuidof(CUIAutomation),nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&api))))return 3;
    ComPtr<IUIAutomationElement> root;
    if(FAILED(api->ElementFromHandle(h,&root))||!root)return 4;
    ComPtr<IUIAutomationCacheRequest> req;
    if(FAILED(api->CreateCacheRequest(&req)))return 5;
    for(PROPERTYID id:{UIA_AutomationIdPropertyId,UIA_NamePropertyId,UIA_ProcessIdPropertyId,
        UIA_ControlTypePropertyId,UIA_BoundingRectanglePropertyId,UIA_HasKeyboardFocusPropertyId,
        UIA_IsPasswordPropertyId,UIA_IsEnabledPropertyId,UIA_IsOffscreenPropertyId}){
        if(FAILED(req->AddProperty(id)))return 6;
    }
    ComPtr<IUIAutomationCondition> condition;
    VARIANT value{};value.vt=VT_I4;value.lVal=pid;
    if(FAILED(api->CreatePropertyCondition(UIA_ProcessIdPropertyId,value,&condition)))return 7;
    ComPtr<IUIAutomationElementArray> items;
    if(FAILED(root->FindAllBuildCache(TreeScope_Descendants,condition.Get(),req.Get(),&items))||!items)return 8;
    int n=0;if(FAILED(items->get_Length(&n))||n>8192)return 9;
    const bool messages=desired==L"--messages";
    bool first=true;
    POINT origin{};if(!ClientToScreen(h,&origin))return 10;
    ComPtr<IUIAutomationElement> match;
    int matched=0, documents=0;
    std::cout<<"{\"nodes\":[";
    for(int i=0;i<n;i++){
        ComPtr<IUIAutomationElement> node;
        if(FAILED(items->GetElement(i,&node))||!node)continue;
        Auto key,name;
        int owner=0,kind=0;
        if(FAILED(node->get_CachedProcessId(&owner))||owner!=(int)pid)continue;
        // Check that the embedded accessibility provider still exposes its
        // document. Do not report any page text, element names or form data.
        if(SUCCEEDED(node->get_CachedControlType(&kind))&&kind==UIA_DocumentControlTypeId)documents++;
        if(FAILED(node->get_CachedAutomationId(&key.p))||(!messages&&!key.text().starts_with(L"zhi.")))continue;
        RECT r{};BOOL focused=FALSE,secret=FALSE,enabled=FALSE,off=FALSE;
        node->get_CachedBoundingRectangle(&r);
        node->get_CachedHasKeyboardFocus(&focused);node->get_CachedIsPassword(&secret);
        node->get_CachedIsEnabled(&enabled);node->get_CachedIsOffscreen(&off);
        if(messages&&(secret||off||(kind!=UIA_TextControlTypeId&&kind!=UIA_StatusBarControlTypeId
            &&kind!=UIA_GroupControlTypeId&&kind!=UIA_HeaderControlTypeId)))continue;
        node->get_CachedName(&name.p);
        int marker=-1;
        if(!secret&&(key.text()==L"zhi.field.commands"||key.text()==L"zhi.field.lookup")){
            VARIANT v{};VariantInit(&v);
            if(SUCCEEDED(node->GetCurrentPropertyValue(UIA_ValueValuePropertyId,&v))&&v.vt==VT_BSTR&&v.bstrVal){
                wstring s(v.bstrVal,SysStringLen(v.bstrVal));
                marker=s==L"x"?1:s==L"xQ"?2:s.empty()?0:3;
            }
            VariantClear(&v);
        }
        int selected=-1;
        if(key.text().starts_with(L"zhi.tab.")||key.text().starts_with(L"zhi.workspace.")){
            VARIANT v{};VariantInit(&v);
            if(SUCCEEDED(node->GetCurrentPropertyValue(UIA_SelectionItemIsSelectedPropertyId,&v))&&v.vt==VT_BOOL)
                selected=v.boolVal==VARIANT_TRUE?1:0;
            VariantClear(&v);
        }
        if(!first)std::cout<<",";
        first=false;
        std::cout<<"{\"id\":"<<quote(key.text())<<",\"name\":"<<quote(name.text().substr(0,200))
            <<",\"marker\":"<<marker<<",\"selected\":"<<selected<<",\"kind\":"<<kind<<",\"focus\":"<<focused<<",\"secret\":"<<secret
            <<",\"enabled\":"<<enabled<<",\"off\":"<<off<<",\"r\":["<<r.left-origin.x<<","
            <<r.top-origin.y<<","<<r.right-r.left<<","<<r.bottom-r.top<<"]}";
        if(!desired.empty()&&key.text()==desired&&enabled&&!off&&!secret){matched++;match=node;}
    }
    std::cout<<"],\"total\":"<<n<<",\"documents\":"<<documents<<"}\n";
    if(!desired.empty()&&!messages){
        if(!own(h,pid)||!match||matched!=1)return 11;
        // A fixed harmless allowlist suffices for the assistive-technology test.
        if(!desired.starts_with(L"zhi.tool.Style.")&&!desired.starts_with(L"zhi.workspace-new."))return 12;
        ComPtr<IUIAutomationInvokePattern> invoke;
        if(FAILED(match->GetCurrentPatternAs(UIA_InvokePatternId,IID_PPV_ARGS(&invoke)))||!invoke)return 13;
        if(FAILED(invoke->Invoke()))return 14;
    }
    return 0;
}
int wmain(int argc, wchar_t** argv){
    if(argc!=3&&argc!=4)return 1;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if(FAILED(CoInitializeEx(nullptr,COINIT_MULTITHREADED)))return 15;
    int code=inspect((HWND)(uintptr_t)_wcstoui64(argv[1],nullptr,10),wcstoul(argv[2],nullptr,10),argc==4?argv[3]:L"");
    CoUninitialize();return code;
}
