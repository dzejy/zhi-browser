#pragma once

namespace zhi {
// Some GPU drivers create auxiliary directories relative to the process cwd.
// Enter this verified directory before CEF or the UI starts worker threads.
// The application and sandbox children never search it for DLLs.
class RuntimePath {
 public:
  RuntimePath()=default;
  RuntimePath(const RuntimePath&)=delete;
  RuntimePath& operator=(const RuntimePath&)=delete;
  ~RuntimePath(){
    for(auto i=folders_.rbegin();i!=folders_.rend();++i)CloseHandle(*i);
  }
  bool enter(std::wstring path) {
    std::replace(path.begin(),path.end(),L'/',L'\\');
    while(path.size()>3 && path.back()==L'\\')path.pop_back();
    if (path.size()<4 || path.size()>32660 || path.at(1)!=L':' || path.at(2)!=L'\\' ||
        !((path[0]>=L'A'&&path[0]<=L'Z') || (path[0]>=L'a'&&path[0]<=L'z')) ||
        path.find_first_of(L":*?\"|<>",2)!=std::wstring::npos) return false;
    const auto drive=GetDriveTypeW(path.substr(0,3).c_str());
    if (drive!=DRIVE_FIXED && drive!=DRIVE_REMOVABLE)return false;
    for(size_t begin=3;;){
      const auto end=path.find(L'\\',begin);
      const auto part=path.substr(begin,end-begin);
      if (part.empty() || part.back()==L'.' || part.back()==L' ' || !hold(path.substr(0,end),end==std::wstring::npos))
        return false;
      if(end==std::wstring::npos)break;
      begin=end+1;
    }
    path+=L"\\Runtime";
    if(!hold(path,true))return false;
    // These two directories are created on demand by some NVIDIA builds.
    // Reject any pre-existing junction before giving a driver the new cwd.
    auto vendor=path+L"\\NVIDIA Corporation";
    if(!if_present(vendor)||!if_present(vendor+L"\\umdlogs"))return false;
    return SetCurrentDirectoryW(path.c_str())!=FALSE;
  }
 private:
  bool if_present(const std::wstring& path) {
    if(GetFileAttributesW(path.c_str())!=INVALID_FILE_ATTRIBUTES)return hold(path,false);
    const auto err=GetLastError();
    return err==ERROR_FILE_NOT_FOUND || err==ERROR_PATH_NOT_FOUND;
  }
  bool hold(const std::wstring& path,bool create) {
    if(create && !CreateDirectoryW(path.c_str(),nullptr) && GetLastError()!=ERROR_ALREADY_EXISTS)return false;
    const auto h=CreateFileW(path.c_str(),FILE_LIST_DIRECTORY|FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ|FILE_SHARE_WRITE,nullptr,OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT,nullptr);
    if(h==INVALID_HANDLE_VALUE)return false;
    folders_.push_back(h);
    FILE_ATTRIBUTE_TAG_INFO info{};
    return GetFileInformationByHandleEx(h,FileAttributeTagInfo,&info,sizeof(info)) &&
      (info.FileAttributes&(FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT))==FILE_ATTRIBUTE_DIRECTORY;
  }
  std::vector<HANDLE> folders_;
};
}  // namespace zhi
