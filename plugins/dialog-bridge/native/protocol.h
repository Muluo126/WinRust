// Bounded WRPICK02 / WRDONE01 protocol, shared with common/src/picker.rs.
#pragma once
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <shobjidl.h>
#include <shlobj.h>
#include <commdlg.h>
#include <cderr.h>
#include <filesystem>
#include <fstream>
#include <vector>
#include <string>
#include <atomic>
#include <stdexcept>
#include <algorithm>
namespace fs = std::filesystem;
inline std::string utf8(const std::wstring& s) {
    if(s.empty()) return {};
    int n=WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,s.data(),(int)s.size(),nullptr,0,nullptr,nullptr);
    if(!n) throw std::runtime_error("Invalid Unicode");
    std::string r(n,0); WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,s.data(),(int)s.size(),r.data(),n,nullptr,nullptr); return r;
}
inline std::wstring wide(const std::string& s) {
    if(s.empty()) return {};
    int n=MultiByteToWideChar(CP_UTF8,MB_ERR_INVALID_CHARS,s.data(),(int)s.size(),nullptr,0);
    if(!n) throw std::runtime_error("Invalid UTF-8");
    std::wstring r(n,0); MultiByteToWideChar(CP_UTF8,MB_ERR_INVALID_CHARS,s.data(),(int)s.size(),r.data(),n); return r;
}
inline fs::path module_home(HMODULE h=nullptr) { wchar_t p[32768]; DWORD n=GetModuleFileNameW(h,p,32768); if(!n||n>=32768) throw std::runtime_error("Module path"); return fs::path(std::wstring(p,n)).parent_path(); }
inline void append_number(std::vector<char>& b, uint64_t v) { for(int i=0;i<8;i++) b.push_back((char)(v>>(i*8))); }
inline void append_text(std::vector<char>& b,const std::wstring& s) { auto u=utf8(s); if(u.size()>32768||s.find(L'\0')!=std::wstring::npos) throw std::runtime_error("Text too long"); append_number(b,u.size()); b.insert(b.end(),u.begin(),u.end()); }
struct Reader {
    std::vector<char> b; size_t p=0;
    explicit Reader(const fs::path& file) { std::ifstream f(file,std::ios::binary); b.assign(std::istreambuf_iterator<char>(f),{}); if(b.size()>20*1024*1024) throw std::runtime_error("Record too large"); }
    void magic(const char* m) { if(b.size()<8||memcmp(b.data(),m,8)) throw std::runtime_error("Record header"); p=8; }
    uint64_t number() { if(p+8>b.size()) throw std::runtime_error("Truncated record"); uint64_t n=0; for(int i=0;i<8;i++) n|=(uint64_t)(unsigned char)b[p++]<<(8*i); return n; }
    std::wstring text() { auto n=number(); if(n>32768||n>b.size()-p) throw std::runtime_error("Invalid record string"); auto s=wide(std::string(b.data()+p,(size_t)n)); p+=(size_t)n; if(s.find(L'\0')!=std::wstring::npos) throw std::runtime_error("NUL in record"); return s; }
};
inline void write_bytes(const fs::path& p,const std::vector<char>& b) { std::ofstream f(p,std::ios::binary|std::ios::trunc); f.write(b.data(),b.size()); if(!f) throw std::runtime_error("Write IPC"); }
inline std::wstring item_path(IShellItem* item) { if(!item) return {}; PWSTR p=nullptr; if(FAILED(item->GetDisplayName(SIGDN_FILESYSPATH,&p))) return {}; std::wstring r(p); CoTaskMemFree(p); return r; }
inline void native_log(const fs::path& home,const std::string& message) noexcept { try { auto path=home/L"native.log"; if(fs::exists(path)&&fs::file_size(path)>524288) { std::ofstream f(path,std::ios::trunc); } std::ofstream f(path,std::ios::app); f<<GetTickCount64()<<" pid="<<GetCurrentProcessId()<<" "<<message<<"\n"; } catch(...) {} }
