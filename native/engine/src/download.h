#pragma once
#include "native_tools.h"
#include <commdlg.h>

namespace zhi {
// The page never supplies a directory. Keep the CEF target callback pending
// until the user confirms a path and the UI thread verifies the same page.
struct DownloadSelection {
  PageBinding page;
  Id document,location,revision;
  HWND owner;
  std::shared_ptr<std::atomic<bool>> choosing;
  std::wstring folder,name,path;
  bool failed=false;
  bool current() const {
    DWORD pid=0;
    return *choosing && page->alive && !page->failed_navigation && page->doc==document && page->location==location &&
        page->route->ready==revision && IsWindowVisible(owner) &&
        GetWindowThreadProcessId(owner,&pid) && pid==GetCurrentProcessId();
  }
  static UINT_PTR CALLBACK hook(HWND h,UINT msg,WPARAM,LPARAM arg) {
    if (msg==WM_INITDIALOG) {
      const auto dialog=reinterpret_cast<OPENFILENAMEW*>(arg);
      SetWindowLongPtrW(h,DWLP_USER,dialog->lCustData);
      SetTimer(h,1,200,nullptr);
    } else if (msg==WM_TIMER) {
      auto selection=reinterpret_cast<DownloadSelection*>(GetWindowLongPtrW(h,DWLP_USER));
      if (selection && !selection->current()) {
        KillTimer(h,1);
        PostMessageW(GetParent(h),WM_COMMAND,IDCANCEL,0);
      }
    } else if (msg==WM_DESTROY) KillTimer(h,1);
    return 0;
  }
  void run() {
    if (!current()) return;
    if (name.size()>150 || name.find_first_of(L"\\/:*?\"<>|")!=std::wstring::npos ||
        !safe_local_name(L"C:\\"+name)) name=L"download";
    wchar_t buffer[MAX_PATH]{};
    std::copy(name.begin(),name.end(),buffer);
    OPENFILENAMEW dialog{};
    dialog.lStructSize=sizeof(dialog);
    dialog.hwndOwner=owner;
    dialog.lpstrFilter=L"所有文件\0*.*\0\0";
    dialog.lpstrFile=buffer;
    dialog.nMaxFile=MAX_PATH;
    dialog.lpstrTitle=L"智浏览器 · 下载到新文件";
    dialog.Flags=OFN_PATHMUSTEXIST|OFN_DONTADDTORECENT|OFN_NOCHANGEDIR|OFN_NOTESTFILECREATE|
                 OFN_NODEREFERENCELINKS|OFN_HIDEREADONLY|OFN_EXPLORER|OFN_ENABLESIZING|OFN_ENABLEHOOK;
    dialog.lCustData=reinterpret_cast<LPARAM>(this);
    dialog.lpfnHook=hook;
    if (!folder.empty()) dialog.lpstrInitialDir=folder.c_str();
    if (GetSaveFileNameW(&dialog)) path=buffer;
    else failed=CommDlgExtendedError()!=0;
  }
};

inline void Tab::choose_download(uint32_t did,std::wstring name,CefRefPtr<CefBeforeDownloadCallback> callback) {
  auto key=std::make_pair(id(),did);
  auto it=engine->downloads.find(key);
  if (it==engine->downloads.end() || it->second.document!=doc() || it->second.choosing ||
      !it->second.destination.empty()) return;
  for (const auto& [_,owner]:engine->downloads) if (owner.choosing) {
    fail("请先完成上一个保存窗口的选择");return;
  }
  auto& item=it->second;
  item.name=name;
  item.choosing=std::make_shared<std::atomic<bool>>(true);
  // The synthetic probe opens in its own empty data root, never in a real
  // downloads directory. A normal application uses the system file picker.
  const auto app=GetModuleHandleW(L"zhi_ui.dll");
  auto folder=app && GetProcAddress(app,"zhi_qa_synthetic_login") ? engine->root : std::wstring();
  auto choice=std::make_shared<DownloadSelection>(DownloadSelection{
      page_,doc(),page_->location.load(),page_->route->ready.load(),surface_->view().parent,
      item.choosing,std::move(folder),std::move(name),{},false});
  if (!CefPostTask(TID_FILE_USER_BLOCKING,new Work([choice,key,callback] {
    choice->run();
    post([choice,key,callback] {
      if (!engine || engine->stopping) return;
      auto tab=engine->tabs.find(key.first);
      auto task=engine->downloads.find(key);
      if (task==engine->downloads.end() || task->second.choosing!=choice->choosing) return;
      auto& transfer=task->second;
      transfer.choosing.reset();
      if (tab==engine->tabs.end() || tab->second->page_!=choice->page || !choice->current()) return;
      auto& browser=*tab->second;
      if (!browser.ready() || browser.lease_ || !browser.surface_->view().visible ||
          browser.surface_->view().parent!=choice->owner ||
          (!transfer.fingerprint.empty() && browser.active_downloads_.contains(transfer.fingerprint))) {
        browser.fail("下载环境、页面或队列已改变，请重新下载");return;
      }
      if (choice->failed) {browser.fail("系统保存窗口不可用，下载已取消");return;}
      if (choice->path.empty()) return;
      if (!local_file(choice->path,false)) {
        browser.fail("只能下载到本机新文件，原文件未修改");return;
      }
      // Reserve an unrelated sibling for Chromium. Even a file created
      // after confirmation must survive, so final publication never replaces.
      auto folder=choice->path.substr(0,choice->path.find_last_of(L'\\')+1);
      wchar_t stage[MAX_PATH]{};
      if (!GetTempFileNameW(folder.c_str(),L"zhi",0,stage)) {
        browser.fail("保存目录不可写，请重新选择");return;
      }
      transfer.staged=stage;
      transfer.destination=choice->path;
      transfer.name=choice->path.substr(folder.size());
      callback->Continue(transfer.staged,false);
    });
  }))) {
    item.choosing.reset();
    fail("无法打开系统保存窗口");
  }
}

inline void Tab::finish_download(Transfer& owner,const std::wstring& path,bool completed,
                                 const char*& status,int& reason) {
  if (owner.staged.empty()) return;
  if (!completed) {
    // Chromium removes interrupted files. Remove a zero-length reservation
    // left before the first write, but never remove the user's chosen path.
    WIN32_FILE_ATTRIBUTE_DATA info{};
    if (local_file(owner.staged,true) &&
        GetFileAttributesExW(owner.staged.c_str(),GetFileExInfoStandard,&info) &&
        !info.nFileSizeHigh && !info.nFileSizeLow) DeleteFileW(owner.staged.c_str());
    owner.destination.clear();
    return;
  }
  if (_wcsicmp(owner.staged.c_str(),path.c_str()) || !local_file(owner.destination,false) ||
      !MoveFileExW(owner.staged.c_str(),owner.destination.c_str(),MOVEFILE_WRITE_THROUGH)) {
    status="failed";
    reason=1;
    owner.destination=owner.staged;
    fail("目标已存在或目录不可用。原文件未修改，数据保留在同目录的临时文件中");
  }
}
}  // namespace zhi
