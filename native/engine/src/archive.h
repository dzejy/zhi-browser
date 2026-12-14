#pragma once
#include "native_tools.h"

namespace zhi::archive {
// Read only the first HTML part of an explicitly selected multipart web
// archive. Never resolve Content-Location, external attachments or references.
// The caller applies the same inert CSP as for standalone HTML.
using View=std::string_view;
using Headers=std::map<std::string,std::string>;
constexpr size_t max_header=64*1024;
constexpr size_t max_html=8*1024*1024;
constexpr size_t max_archive=24*1024*1024;

inline View trim(View value) {
  auto left=value.find_first_not_of(" \t\r\n");
  if (left==View::npos) return {};
  return value.substr(left,value.find_last_not_of(" \t\r\n")-left+1);
}
inline std::string lower(View value) {
  std::string text(value);
  for (auto& c:text) if (c>='A' && c<='Z') c=static_cast<char>(c+('a'-'A'));
  return text;
}
inline bool headers(View& remaining,Headers& out) {
  const auto original=remaining.size();
  std::string previous;
  for (int i=0;i<256 && !remaining.empty();++i) {
    auto line_end=remaining.find('\n');
    if (line_end==View::npos || original-remaining.size()+line_end>max_header) return false;
    auto line=remaining.substr(0,line_end);
    remaining.remove_prefix(line_end+1);
    if (!line.empty() && line.back()=='\r') line.remove_suffix(1);
    if (line.empty()) return !out.empty();
    if (line.find('\0')!=View::npos || line.find('\r')!=View::npos) return false;
    if (line.front()==' ' || line.front()=='\t') {
      if (previous.empty()) return false;
      out[previous]+=" ";
      out[previous].append(trim(line));
      continue;
    }
    auto colon=line.find(':');
    if (!colon || colon==View::npos || colon>80) return false;
    previous=lower(line.substr(0,colon));
    if (previous.find_first_not_of("abcdefghijklmnopqrstuvwxyz0123456789-")!=std::string::npos)
      return false;
    if (out.contains(previous) && (previous=="content-type" || previous=="content-transfer-encoding"))
      return false;
    out[previous]=trim(line.substr(colon+1));
  }
  return false;
}
inline std::string type(View value) {
  return lower(trim(value.substr(0,value.find(';'))));
}
inline std::string parameter(View field,View key) {
  auto first=field.find(';');
  if (first==View::npos) return {};
  field.remove_prefix(first+1);
  while (!field.empty()) {
    auto split=field.find(';');
    auto part=trim(field.substr(0,split));
    auto equals=part.find('=');
    if (equals!=View::npos && lower(trim(part.substr(0,equals)))==key) {
      auto content=trim(part.substr(equals+1));
      if (content.size()>=2 && content.front()=='"' && content.back()=='"')
        content=content.substr(1,content.size()-2);
      return std::string(content);
    }
    if (split==View::npos) break;
    field.remove_prefix(split+1);
  }
  return {};
}
inline int hex(char c) {
  if (c>='a' && c<='f') return c-'a'+10;
  if (c>='A' && c<='F') return c-'A'+10;
  return c>='0' && c<='9'?c-'0':-1;
}
inline bool decoded(View bytes,const std::string& encoding,std::string& out) {
  if (bytes.empty() || bytes.size()>max_archive) return false;
  if (encoding=="base64") {
    DWORD length=0;
    auto size=static_cast<DWORD>(bytes.size());
    constexpr DWORD flags=CRYPT_STRING_BASE64|CRYPT_STRING_STRICT;
    if (!CryptStringToBinaryA(bytes.data(),size,flags,nullptr,&length,nullptr,nullptr) ||
        !length || length>max_html) return false;
    out.resize(length);
    if (!CryptStringToBinaryA(bytes.data(),size,flags,reinterpret_cast<BYTE*>(out.data()),&length,
                              nullptr,nullptr) || length!=out.size()) return false;
  } else if (encoding=="quoted-printable") {
    out.reserve(std::min(bytes.size(),max_html));
    for (size_t i=0;i<bytes.size();++i) {
      if (out.size()>=max_html) return false;
      if (bytes[i]!='=') {out.push_back(bytes[i]);continue;}
      if (++i>=bytes.size()) return false;
      if (bytes[i]=='\n') continue;
      if (i+1>=bytes.size()) return false;
      if (bytes[i]=='\r' && bytes[i+1]=='\n') {++i;continue;}
      auto high=hex(bytes[i]),low=hex(bytes[i+1]);
      ++i;
      if (high<0 || low<0) return false;
      out.push_back(static_cast<char>((high<<4)|low));
    }
  } else if ((encoding.empty() || encoding=="8bit" || encoding=="7bit" || encoding=="binary") &&
             bytes.size()<=max_html) out=bytes;
  else return false;
  return !out.empty() && out.find('\0')==std::string::npos &&
      MultiByteToWideChar(CP_UTF8,MB_ERR_INVALID_CHARS,out.data(),static_cast<int>(out.size()),nullptr,0)>0;
}
inline bool read_html(View archive,std::string& output) {
  Headers envelope;
  if (!headers(archive,envelope) || type(envelope["content-type"])!="multipart/related") return false;
  const auto boundary=parameter(envelope["content-type"],"boundary");
  if (boundary.empty() || boundary.size()>128 || boundary.find_first_not_of(
      "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789'()+_,-./:=?")!=std::string::npos)
    return false;
  const auto marker="--"+boundary;
  size_t start=archive.starts_with(marker)?0:archive.find("\n"+marker);
  if (start==View::npos) return false;
  if (start) ++start;
  else if (archive.starts_with('\n')) ++start;
  auto end=archive.find('\n',start);
  if (end==View::npos || trim(archive.substr(start,end-start))!=marker) return false;
  archive.remove_prefix(end+1);
  Headers part;
  if (!headers(archive,part) || type(part["content-type"])!="text/html") return false;
  auto charset=lower(parameter(part["content-type"],"charset"));
  if (!charset.empty() && charset!="utf-8" && charset!="us-ascii" && charset!="utf8") return false;
  auto next=archive.find("\n"+marker);
  if (next==View::npos) return false;
  auto line=archive.substr(next+1);
  auto suffix=trim(line.substr(0,line.find('\n')));
  if (suffix!=marker && suffix!=marker+"--") return false;
  return decoded(archive.substr(0,next),lower(trim(part["content-transfer-encoding"])),output);
}
}  // namespace zhi::archive
