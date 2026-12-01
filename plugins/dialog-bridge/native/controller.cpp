// Normal-user opt-in loader. No service, system DLL changes or elevated injection.
#include "protocol.h"
#include <tlhelp32.h>
#include <map>
#include <set>
static const wchar_t* stop_name=L"Local\\WinRust.DialogNative.Stop";
struct Target { HANDLE process; uint64_t base; };
static uint64_t module(DWORD pid,const fs::path& name,bool exact) {
    HANDLE snap=CreateToolhelp32Snapshot(TH32CS_SNAPMODULE|TH32CS_SNAPMODULE32,pid); if(snap==INVALID_HANDLE_VALUE)return 0;
    MODULEENTRY32W m{sizeof(m)}; uint64_t result=0;
    if(Module32FirstW(snap,&m)) do { if(_wcsicmp(exact?m.szExePath:m.szModule,name.c_str())==0) {result=(uint64_t)m.modBaseAddr;break;} }while(Module32NextW(snap,&m));
    CloseHandle(snap); return result;
}
static DWORD remote_call(HANDLE process,uintptr_t address,void* argument) {
    HANDLE thread=CreateRemoteThread(process,nullptr,0,(LPTHREAD_START_ROUTINE)address,argument,0,nullptr); if(!thread)return GetLastError();
    DWORD wait=WaitForSingleObject(thread,10000),code=ERROR_TIMEOUT;
    if(wait==WAIT_OBJECT_0) GetExitCodeThread(thread,&code);
    CloseHandle(thread); return code;
}
static uintptr_t export_offset(const fs::path& dll,const char* symbol) {
    HMODULE h=LoadLibraryExW(dll.c_str(),nullptr,DONT_RESOLVE_DLL_REFERENCES); if(!h)return 0;
    auto proc=GetProcAddress(h,symbol); auto offset=proc?(uintptr_t)proc-(uintptr_t)h:0; FreeLibrary(h); return offset;
}
static bool same_architecture(HANDLE process) {
    USHORT target=0,native=0,self=0,self_native=0;
    return IsWow64Process2(process,&target,&native)&&IsWow64Process2(GetCurrentProcess(),&self,&self_native)&&target==self&&native==self_native;
}
static bool inject(DWORD pid,const fs::path& dll,Target& target) {
    DWORD session=0,own=0; if(!ProcessIdToSessionId(pid,&session)||!ProcessIdToSessionId(GetCurrentProcessId(),&own)||session!=own)return false;
    HANDLE p=OpenProcess(PROCESS_CREATE_THREAD|PROCESS_QUERY_INFORMATION|PROCESS_VM_OPERATION|PROCESS_VM_READ|PROCESS_VM_WRITE|SYNCHRONIZE,FALSE,pid);
    if(!p)return false;
    if(!same_architecture(p)) { CloseHandle(p); return false; }
    auto base=module(pid,dll,true);
    if(!base) {
        HMODULE kernel=GetModuleHandleW(L"kernel32.dll"); auto load=GetProcAddress(kernel,"LoadLibraryW"); HMODULE owner=nullptr;
        if(!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS|GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,(LPCWSTR)load,&owner)) {CloseHandle(p);return false;}
        wchar_t mod_name[32768]; GetModuleFileNameW(owner,mod_name,32768);
        auto remote_module=module(pid,fs::path(mod_name).filename(),false);
        if(!remote_module) {CloseHandle(p);return false;}
        const auto bytes=(dll.wstring().size()+1)*sizeof(wchar_t);
        void* data=VirtualAllocEx(p,nullptr,bytes,MEM_COMMIT|MEM_RESERVE,PAGE_READWRITE);
        if(!data||!WriteProcessMemory(p,data,dll.c_str(),bytes,nullptr)) {if(data)VirtualFreeEx(p,data,0,MEM_RELEASE);CloseHandle(p);return false;}
        auto result=remote_call(p,remote_module+(uintptr_t)load-(uintptr_t)owner,data);
        // A timed-out loader might still be using its string; leave that allocation alone.
        if(result!=ERROR_TIMEOUT)VirtualFreeEx(p,data,0,MEM_RELEASE);
        base=module(pid,dll,true);
        if(!base) {CloseHandle(p);return false;}
    }
    auto offset=export_offset(dll,"Install"); auto error=offset?remote_call(p,base+offset,nullptr):ERROR_PROC_NOT_FOUND;
    if(error) {CloseHandle(p);return false;}
    target={p,base};return true;
}
static std::wstring lowercase(std::wstring s) { for(auto& c:s)c=towlower(c); return s; }
static std::set<std::wstring> allowed(const fs::path& home) {
    std::set<std::wstring> result; std::ifstream f(home/L"native-apps.txt"); std::string line;
    while(std::getline(f,line)) { if(line.size()>256)continue; if(!line.empty()&&line.back()=='\r')line.pop_back(); if(line.empty()||line[0]=='#')continue;
        try {auto name=lowercase(wide(line)); if(name.find_first_of(L"\\/:*?\" ")!=name.npos||name.size()<5||name.substr(name.size()-4)!=L".exe")continue;
            // Never target login, credential, security or Windows shell processes.
            if(name==L"consent.exe"||name==L"logonui.exe"||name==L"lsass.exe"||name==L"credentialuibroker.exe"||name==L"explorer.exe")continue;
            result.insert(name);
        }catch(...){} }
    return result;
}
static void disable_loaded(const fs::path& dll) {
    auto offset=export_offset(dll,"Uninstall");if(!offset)return;
    HANDLE snap=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);if(snap==INVALID_HANDLE_VALUE)return;
    PROCESSENTRY32W entry{sizeof(entry)};DWORD own_session=0;ProcessIdToSessionId(GetCurrentProcessId(),&own_session);
    if(Process32FirstW(snap,&entry))do {
        DWORD session=0;if(!ProcessIdToSessionId(entry.th32ProcessID,&session)||session!=own_session)continue;
        auto base=module(entry.th32ProcessID,dll,true);if(!base)continue;
        HANDLE p=OpenProcess(PROCESS_CREATE_THREAD|PROCESS_QUERY_INFORMATION|PROCESS_VM_OPERATION|PROCESS_VM_READ|PROCESS_VM_WRITE,FALSE,entry.th32ProcessID);
        if(p){remote_call(p,base+offset,nullptr);CloseHandle(p);}
    }while(Process32NextW(snap,&entry));CloseHandle(snap);
}
int WINAPI wWinMain(HINSTANCE,HINSTANCE,PWSTR command,int) {
    auto home=module_home(); auto dll=home/L"winrust-dialog-hook-v0.4.dll";
    if(wcsstr(command,L"--stop")) {
        HANDLE e=OpenEventW(EVENT_MODIFY_STATE,FALSE,stop_name);
        if(e) {SetEvent(e);CloseHandle(e);HANDLE done=OpenEventW(SYNCHRONIZE,FALSE,L"Local\\WinRust.DialogNative.Stopped");if(done){WaitForSingleObject(done,15000);CloseHandle(done);}}
        // Also recover disabled state when a previous controller crashed.
        disable_loaded(dll);return 0;
    }
    HANDLE mutex=CreateMutexW(nullptr,FALSE,L"Local\\WinRust.DialogNative.Instance");
    if(!mutex||GetLastError()==ERROR_ALREADY_EXISTS) {if(mutex)CloseHandle(mutex);return 0;}
    HANDLE stop=CreateEventW(nullptr,TRUE,FALSE,stop_name); if(!stop){CloseHandle(mutex);return 1;}
    HANDLE stopped=CreateEventW(nullptr,TRUE,FALSE,L"Local\\WinRust.DialogNative.Stopped");if(stopped)ResetEvent(stopped);
    ResetEvent(stop); std::map<DWORD,Target> targets; std::map<DWORD,ULONGLONG> retry;
    auto uninstall=export_offset(dll,"Uninstall"); native_log(home,"native controller started; explicit app list; x64 only");
    while(WaitForSingleObject(stop,0)==WAIT_TIMEOUT) {
        auto names=allowed(home);
        std::set<DWORD> desired;
        HANDLE snapshot=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);
        if(snapshot!=INVALID_HANDLE_VALUE) {PROCESSENTRY32W entry{sizeof(entry)};std::vector<PROCESSENTRY32W> entries;std::map<DWORD,std::wstring> images;
            if(Process32FirstW(snapshot,&entry))do{entries.push_back(entry);images[entry.th32ProcessID]=lowercase(entry.szExeFile);}while(Process32NextW(snapshot,&entry));CloseHandle(snapshot);
            for(auto& e:entries) {auto name=lowercase(e.szExeFile);
                // The browser prepares UtilWin before entry; don't repeatedly try
                // to inject sandboxed renderers/network/GPU/crash handler processes.
                if(name==L"chrome.exe"&&images[e.th32ParentProcessID]==L"chrome.exe")continue;
                if(e.th32ProcessID!=GetCurrentProcessId()&&names.count(name))desired.insert(e.th32ProcessID);
            }
        }
        for(auto i=targets.begin();i!=targets.end();) {
            if(WaitForSingleObject(i->second.process,0)==WAIT_OBJECT_0||!desired.count(i->first)) {
                if(WaitForSingleObject(i->second.process,0)!=WAIT_OBJECT_0&&uninstall)remote_call(i->second.process,i->second.base+uninstall,nullptr);
                CloseHandle(i->second.process);retry.erase(i->first);i=targets.erase(i);
            }else ++i;
        }
        for(auto pid:desired) {
            if(targets.count(pid)||retry[pid]>GetTickCount64())continue;
            Target target{};
            if(inject(pid,dll,target)) {targets.emplace(pid,target);native_log(home,"enabled app pid="+std::to_string(pid));}
            else {retry[pid]=GetTickCount64()+30000;native_log(home,"could not enable app pid="+std::to_string(pid)+" (access/architecture/hook); no polling fallback");}
        }
        WaitForSingleObject(stop,500);
    }
    for(auto& [pid,target]:targets) {if(WaitForSingleObject(target.process,0)!=WAIT_OBJECT_0&&uninstall)remote_call(target.process,target.base+uninstall,nullptr);CloseHandle(target.process);}
    disable_loaded(dll);
    native_log(home,"native controller stopped; hooks disabled");if(stopped){SetEvent(stopped);CloseHandle(stopped);}CloseHandle(stop);CloseHandle(mutex);return 0;
}
