// Direct common-file-dialog replacement. Original Show/GetOpenFileName are never
// called on the replacement path: there is no native dialog to flash or conceal.
#include "protocol.h"
#include <bcrypt.h>
#include <wrl/client.h>
#include <detours.h>
#include <tlhelp32.h>
#include <mutex>
using Microsoft::WRL::ComPtr;
static HMODULE self_module;
static std::atomic<bool> enabled{false};
static bool installed=false;
static HANDLE active_event=nullptr;
static std::mutex install_mutex;
static decltype(&CoCreateInstance) original_create=CoCreateInstance;
static decltype(&GetOpenFileNameW) original_open=GetOpenFileNameW;
static decltype(&CommDlgExtendedError) original_error=CommDlgExtendedError;
static decltype(&CreateProcessW) original_process=CreateProcessW;
static char child_hook_path[32768]{};
static LONG install_hooks(bool startup=false);
// Chrome 158 starts its file dialog inside an on-demand unsandboxed UtilWin
// process. Install before that process's entry point, rather than racing a scan.
static BOOL WINAPI process_hook(LPCWSTR app,LPWSTR command,LPSECURITY_ATTRIBUTES pa,LPSECURITY_ATTRIBUTES ta,BOOL inherit,DWORD flags,LPVOID env,LPCWSTR dir,LPSTARTUPINFOW si,LPPROCESS_INFORMATION pi) {
    const bool target=enabled&&command&&wcsstr(command,L"--utility-sub-type=chrome.mojom.UtilWin")&&wcsstr(command,L"--service-sandbox-type=none")&&child_hook_path[0];
    if(!target) return original_process(app,command,pa,ta,inherit,flags,env,dir,si,pi);
    PROCESS_INFORMATION child{};
    if(!original_process(app,command,pa,ta,inherit,flags|CREATE_SUSPENDED,env,dir,si,&child))return FALSE;
    LPCSTR dll=child_hook_path;
    BOOL injected=DetourUpdateProcessWithDll(child.hProcess,&dll,1);
    if(!(flags&CREATE_SUSPENDED)) ResumeThread(child.hThread);
    if(pi)*pi=child;else{CloseHandle(child.hThread);CloseHandle(child.hProcess);}
    native_log(module_home(self_module),injected?"Chrome UtilWin prepared before entry point":"Chrome UtilWin startup preparation failed");
    return TRUE;
}
static thread_local DWORD common_error=0;
static thread_local bool common_error_valid=false;
static thread_local unsigned nesting=0;
constexpr HRESULT cancelled=HRESULT_FROM_WIN32(ERROR_CANCELLED);
struct Selection { HRESULT hr=cancelled; bool fallback=false; std::vector<std::wstring> paths; };
struct ModalOwner {
    HWND h; bool restore;
    explicit ModalOwner(HWND owner):h(owner),restore(owner&&IsWindow(owner)&&IsWindowEnabled(owner)) { if(restore) EnableWindow(h,FALSE); }
    ~ModalOwner() { if(restore&&IsWindow(h)) { EnableWindow(h,TRUE); SetForegroundWindow(h); } }
};
static Selection pick(HWND owner,bool multiple,std::wstring initial,std::wstring title,std::wstring pattern,std::atomic<bool>* closing=nullptr) {
    Selection out;
    if(nesting) { out.hr=RPC_E_CALL_REJECTED; return out; }
    struct Guard { Guard(){++nesting;} ~Guard(){--nesting;} } guard;
    HANDLE process=nullptr;
    fs::path job;
    try {
        auto home=module_home(self_module);
        if(initial.empty()||!fs::is_directory(fs::path(initial))) { wchar_t p[32768]; DWORD n=GetEnvironmentVariableW(L"USERPROFILE",p,32768); initial=n&&n<32768?std::wstring(p,n):L"C:\\"; }
        uint64_t token=0;
        if(BCryptGenRandom(nullptr,(PUCHAR)&token,sizeof(token),BCRYPT_USE_SYSTEM_PREFERRED_RNG)<0) throw std::runtime_error("Random token");
        token|=1;
        job=home/L"jobs"/(L"direct-"+std::to_wstring(GetCurrentProcessId())+L"-"+std::to_wstring(token)); fs::create_directories(job);
        auto request=job/L"request.wrpick";
        std::vector<char> b{'W','R','P','I','C','K','0','2'};
        append_number(b,token); append_number(b,(uint64_t)owner); append_number(b,GetCurrentProcessId()); append_number(b,multiple?1:0);
        append_text(b,initial); append_text(b,title.empty()?L"选择文件":title); append_text(b,pattern.empty()?L"*.*":pattern); write_bytes(request,b);
        auto exe=home/L"rust-explorer-picker.exe";
        std::wstring cmd=L"\""+exe.wstring()+L"\" --picker-request \""+request.wstring()+L"\"";
        STARTUPINFOW si{sizeof(si)}; PROCESS_INFORMATION pi{};
        ModalOwner modal(owner);
        if(!CreateProcessW(exe.c_str(),cmd.data(),nullptr,nullptr,FALSE,0,nullptr,home.c_str(),&si,&pi)) throw std::runtime_error("Start Rust picker");
        process=pi.hProcess; CloseHandle(pi.hThread); AllowSetForegroundWindow(pi.dwProcessId);
        bool quit=false; WPARAM quit_code=0;
        for(;;) {
            if(!enabled|| (closing&&closing->load())) { TerminateProcess(process,ERROR_CANCELLED); WaitForSingleObject(process,2000); break; }
            // Owner callbacks/late GUI cleanup can re-enable a window while our
            // cross-process picker is modal. Preserve modality throughout the pump.
            if(modal.restore&&IsWindow(owner)&&IsWindowEnabled(owner)) EnableWindow(owner,FALSE);
            DWORD wait=MsgWaitForMultipleObjectsEx(1,&process,100,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
            if(wait==WAIT_OBJECT_0) break;
            if(wait==WAIT_FAILED) { TerminateProcess(process,ERROR_CANCELLED); break; }
            MSG m;
            while(PeekMessageW(&m,nullptr,0,0,PM_REMOVE)) {
                if(m.message==WM_QUIT) { quit=true; quit_code=m.wParam; TerminateProcess(process,ERROR_CANCELLED); break; }
                TranslateMessage(&m); DispatchMessageW(&m);
            }
            if(quit) break;
        }
        CloseHandle(process); process=nullptr;
        if(quit) PostQuitMessage((int)quit_code);
        auto result=job/L"request.result";
        if(fs::exists(result)) {
            Reader r(result); r.magic("WRDONE01"); if(r.number()!=token) throw std::runtime_error("Result token");
            auto count=r.number();
            if(count==UINT64_MAX) { if(r.p!=r.b.size()) throw std::runtime_error("Fallback record"); out.fallback=true; }
            else {
                if(count>512||(!multiple&&count>1)) throw std::runtime_error("File count");
                for(uint64_t i=0;i<count;i++) { auto path=r.text(); if(!fs::path(path).is_absolute()||!fs::is_regular_file(path)) throw std::runtime_error("Selected file unavailable"); out.paths.push_back(path); }
                if(r.p!=r.b.size()) throw std::runtime_error("Trailing record data");
                out.hr=count?S_OK:cancelled;
            }
        }
        native_log(home,out.fallback?"explicit system-dialog fallback":SUCCEEDED(out.hr)?"direct picker accepted":"direct picker cancelled");
    } catch(const std::exception& e) { out.paths.clear(); out.hr=E_FAIL; native_log(module_home(self_module),std::string("picker error: ")+e.what()); }
    if(process) { TerminateProcess(process,ERROR_CANCELLED); CloseHandle(process); }
    // Remove only known files from this request, never selected files.
    if(!job.empty()) { std::error_code ec; for(auto name:{L"request.wrpick",L"request.result",L"request.result.tmp"}) fs::remove(job/name,ec); fs::remove(job,ec); }
    return out;
}
static HRESULT shell_array(const std::vector<std::wstring>& paths,IShellItemArray** result) {
    if(!result) return E_POINTER; *result=nullptr;
    std::vector<PIDLIST_ABSOLUTE> ids; HRESULT hr=S_OK;
    for(auto& p:paths) { PIDLIST_ABSOLUTE id=nullptr; hr=SHParseDisplayName(p.c_str(),nullptr,&id,0,nullptr); if(FAILED(hr)) break; ids.push_back(id); }
    if(SUCCEEDED(hr)&&!ids.empty()) hr=SHCreateShellItemArrayFromIDLists((UINT)ids.size(),const_cast<PCIDLIST_ABSOLUTE*>(ids.data()),result);
    else if(SUCCEEDED(hr)) hr=E_UNEXPECTED;
    for(auto id:ids) CoTaskMemFree(id); return hr;
}
class OpenDialog final: public IFileOpenDialog {
    std::atomic<ULONG> refs{1}; ComPtr<IFileOpenDialog> real;
    std::vector<std::wstring> filters, paths;
    std::vector<std::pair<DWORD,ComPtr<IFileDialogEvents>>> events;
    std::wstring initial,title; UINT type_index=1;
    bool direct=false,active=false; std::atomic<bool> closing{false}; HRESULT close_result=cancelled;
public:
    explicit OpenDialog(IFileOpenDialog* p):real(p) {}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid,void** out) override {
        if(!out) return E_POINTER; *out=nullptr;
        if(iid==IID_IUnknown||iid==IID_IModalWindow||iid==IID_IFileDialog||iid==IID_IFileOpenDialog) { *out=static_cast<IFileOpenDialog*>(this); AddRef(); return S_OK; }
        // Customization interfaces configure the original object; its Show remains intercepted.
        return real->QueryInterface(iid,out);
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override { auto n=--refs; if(!n) delete this; return n; }
    HRESULT STDMETHODCALLTYPE Show(HWND owner) override {
        paths.clear(); direct=false; FILEOPENDIALOGOPTIONS options{};
        if(!enabled||FAILED(real->GetOptions(&options))||(options&FOS_PICKFOLDERS)) return real->Show(owner);
        closing=false; active=true; struct ActiveGuard { bool& b; ~ActiveGuard(){b=false;} } guard{active};
        for(;;) {
            auto r=pick(owner,(options&FOS_ALLOWMULTISELECT)!=0,initial,title,filters.empty()?L"*.*":filters[std::min<size_t>(type_index-1,filters.size()-1)],&closing);
            if(closing) return close_result;
            if(r.fallback) return real->Show(owner);
            if(FAILED(r.hr)) return r.hr;
            paths=std::move(r.paths); direct=true;
            auto sinks=events; bool reject=false;
            for(auto& e:sinks) { auto hr=e.second->OnFileOk(this); if(hr==S_FALSE) reject=true; else if(FAILED(hr)&&hr!=E_NOTIMPL) return hr; }
            if(!reject) return S_OK;
            paths.clear(); direct=false;
        }
    }
    HRESULT STDMETHODCALLTYPE SetFileTypes(UINT n,const COMDLG_FILTERSPEC* spec) override { auto hr=real->SetFileTypes(n,spec); if(SUCCEEDED(hr)) { filters.clear(); for(UINT i=0;i<n;i++) filters.emplace_back(spec[i].pszSpec?spec[i].pszSpec:L"*.*"); } return hr; }
    HRESULT STDMETHODCALLTYPE SetFileTypeIndex(UINT i) override { auto hr=real->SetFileTypeIndex(i); if(SUCCEEDED(hr)) type_index=i; return hr; }
    HRESULT STDMETHODCALLTYPE GetFileTypeIndex(UINT* i) override { return real->GetFileTypeIndex(i); }
    HRESULT STDMETHODCALLTYPE Advise(IFileDialogEvents* sink,DWORD* cookie) override { if(!sink||!cookie) return E_POINTER; auto hr=real->Advise(sink,cookie); if(SUCCEEDED(hr)) events.emplace_back(*cookie,sink); return hr; }
    HRESULT STDMETHODCALLTYPE Unadvise(DWORD cookie) override { auto hr=real->Unadvise(cookie); if(SUCCEEDED(hr)) events.erase(std::remove_if(events.begin(),events.end(),[&](auto& p){return p.first==cookie;}),events.end()); return hr; }
    HRESULT STDMETHODCALLTYPE SetOptions(FILEOPENDIALOGOPTIONS o) override { return real->SetOptions(o); }
    HRESULT STDMETHODCALLTYPE GetOptions(FILEOPENDIALOGOPTIONS* o) override { return real->GetOptions(o); }
    HRESULT STDMETHODCALLTYPE SetDefaultFolder(IShellItem* i) override { auto hr=real->SetDefaultFolder(i); if(SUCCEEDED(hr)&&initial.empty()) initial=item_path(i); return hr; }
    HRESULT STDMETHODCALLTYPE SetFolder(IShellItem* i) override { auto hr=real->SetFolder(i); if(SUCCEEDED(hr)) initial=item_path(i); return hr; }
    HRESULT STDMETHODCALLTYPE GetFolder(IShellItem** i) override { if(direct&&!paths.empty()) return SHCreateItemFromParsingName(fs::path(paths.front()).parent_path().c_str(),nullptr,IID_PPV_ARGS(i)); return real->GetFolder(i); }
    HRESULT STDMETHODCALLTYPE GetCurrentSelection(IShellItem** i) override { return direct?GetResult(i):real->GetCurrentSelection(i); }
    HRESULT STDMETHODCALLTYPE SetFileName(LPCWSTR n) override { return real->SetFileName(n); }
    HRESULT STDMETHODCALLTYPE GetFileName(LPWSTR* n) override { if(!n)return E_POINTER; if(!direct||paths.empty())return real->GetFileName(n); auto s=fs::path(paths.front()).filename().wstring(); *n=(PWSTR)CoTaskMemAlloc((s.size()+1)*sizeof(wchar_t)); if(!*n)return E_OUTOFMEMORY; memcpy(*n,s.c_str(),(s.size()+1)*sizeof(wchar_t)); return S_OK; }
    HRESULT STDMETHODCALLTYPE SetTitle(LPCWSTR s) override { auto hr=real->SetTitle(s); if(SUCCEEDED(hr)) title=s?s:L""; return hr; }
    HRESULT STDMETHODCALLTYPE SetOkButtonLabel(LPCWSTR s) override { return real->SetOkButtonLabel(s); }
    HRESULT STDMETHODCALLTYPE SetFileNameLabel(LPCWSTR s) override { return real->SetFileNameLabel(s); }
    HRESULT STDMETHODCALLTYPE GetResult(IShellItem** i) override { if(!i)return E_POINTER; *i=nullptr; if(!direct) return real->GetResult(i); return paths.empty()?E_UNEXPECTED:SHCreateItemFromParsingName(paths.front().c_str(),nullptr,IID_PPV_ARGS(i)); }
    HRESULT STDMETHODCALLTYPE AddPlace(IShellItem* i,FDAP a) override { return real->AddPlace(i,a); }
    HRESULT STDMETHODCALLTYPE SetDefaultExtension(LPCWSTR s) override { return real->SetDefaultExtension(s); }
    HRESULT STDMETHODCALLTYPE Close(HRESULT hr) override { if(active) { close_result=hr; closing=true; return S_OK; } return real->Close(hr); }
    HRESULT STDMETHODCALLTYPE SetClientGuid(REFGUID g) override { return real->SetClientGuid(g); }
    HRESULT STDMETHODCALLTYPE ClearClientData() override { return real->ClearClientData(); }
    HRESULT STDMETHODCALLTYPE SetFilter(IShellItemFilter* f) override { return real->SetFilter(f); }
    HRESULT STDMETHODCALLTYPE GetResults(IShellItemArray** a) override { return direct?shell_array(paths,a):real->GetResults(a); }
    HRESULT STDMETHODCALLTYPE GetSelectedItems(IShellItemArray** a) override { return direct?shell_array(paths,a):real->GetSelectedItems(a); }
};
static HRESULT WINAPI create_hook(REFCLSID cls,IUnknown* outer,DWORD ctx,REFIID iid,void** out) {
    if(!enabled||cls!=CLSID_FileOpenDialog||outer||!out) return original_create(cls,outer,ctx,iid,out);
    try {
        ComPtr<IFileOpenDialog> real; auto hr=original_create(cls,nullptr,ctx,IID_PPV_ARGS(&real)); if(FAILED(hr))return hr;
        auto proxy=new OpenDialog(real.Get()); hr=proxy->QueryInterface(iid,out); proxy->Release();
        if(SUCCEEDED(hr)) native_log(module_home(self_module),"IFileOpenDialog intercepted before Show"); return hr;
    } catch(...) { *out=nullptr; return E_OUTOFMEMORY; }
}
static BOOL WINAPI open_hook(LPOPENFILENAMEW p) {
    common_error_valid=false;
    if(!enabled||!p||p->lStructSize<OPENFILENAME_SIZE_VERSION_400W) return original_open(p);
    common_error_valid=true; common_error=0;
    if(!p->lpstrFile||!p->nMaxFile) { common_error=CDERR_INITIALIZATION; return FALSE; }
    // Applications supplying custom templates/hooks retain their own native UI.
    if(p->Flags&(OFN_ENABLEHOOK|OFN_ENABLETEMPLATE|OFN_ENABLETEMPLATEHANDLE)) { common_error_valid=false; return original_open(p); }
    try {
        std::wstring pattern=L"*.*";
        if(p->lpstrFilter) { auto f=p->lpstrFilter; DWORD index=std::max<DWORD>(1,p->nFilterIndex); for(DWORD i=1;*f&&i<=index;i++) { f+=wcslen(f)+1; if(!*f)break; if(i==index){pattern=f;break;} f+=wcslen(f)+1; } }
        auto r=pick(p->hwndOwner,(p->Flags&OFN_ALLOWMULTISELECT)!=0,p->lpstrInitialDir?p->lpstrInitialDir:L"",p->lpstrTitle?p->lpstrTitle:L"选择文件",pattern);
        if(r.fallback) { common_error_valid=false; return original_open(p); }
        if(FAILED(r.hr)) { if(r.hr!=cancelled)common_error=CDERR_DIALOGFAILURE; return FALSE; }
        std::vector<wchar_t> buffer;
        auto put=[&](const std::wstring& s){buffer.insert(buffer.end(),s.begin(),s.end());buffer.push_back(0);};
        if(r.paths.size()==1) put(r.paths[0]);
        else { auto parent=fs::path(r.paths[0]).parent_path(); for(auto& path:r.paths)if(fs::path(path).parent_path()!=parent){common_error=CDERR_DIALOGFAILURE;return FALSE;} put(parent.wstring()); for(auto& path:r.paths)put(fs::path(path).filename().wstring()); buffer.push_back(0); }
        if(buffer.size()>p->nMaxFile) { if(p->nMaxFile>=1) *reinterpret_cast<WORD*>(p->lpstrFile)=(WORD)std::min<size_t>(65535,buffer.size()); common_error=FNERR_BUFFERTOOSMALL; return FALSE; }
        memcpy(p->lpstrFile,buffer.data(),buffer.size()*sizeof(wchar_t));
        auto first=fs::path(r.paths[0]); auto name=first.filename().wstring();
        p->nFileOffset=(WORD)(r.paths.size()>1?first.parent_path().wstring().size()+1:r.paths[0].size()-name.size());
        auto dot=r.paths[0].find_last_of(L'.'); p->nFileExtension=r.paths.size()==1&&dot!=std::wstring::npos&&dot>=p->nFileOffset?(WORD)(dot+1):0;
        if(p->lpstrFileTitle&&p->nMaxFileTitle) { wcsncpy_s(p->lpstrFileTitle,p->nMaxFileTitle,name.c_str(),_TRUNCATE); }
        if(!(p->Flags&OFN_NOCHANGEDIR)) SetCurrentDirectoryW(first.parent_path().c_str());
        native_log(module_home(self_module),"GetOpenFileNameW completed without native dialog"); return TRUE;
    } catch(...) { common_error=CDERR_DIALOGFAILURE; return FALSE; }
}
static DWORD WINAPI error_hook() { return enabled&&common_error_valid?common_error:original_error(); }
static LONG install_hooks(bool startup) {
    LONG error=DetourTransactionBegin(); if(error)return error;
    DetourUpdateThread(GetCurrentThread());
    // Detours adjusts every enrolled thread's instruction pointer during commit.
    std::vector<HANDLE> handles; HANDLE snapshot=CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD,0);
    if(snapshot!=INVALID_HANDLE_VALUE) { THREADENTRY32 t{sizeof(t)}; if(!startup&&Thread32First(snapshot,&t)) do { if(t.th32OwnerProcessID==GetCurrentProcessId()&&t.th32ThreadID!=GetCurrentThreadId()) { HANDLE h=OpenThread(THREAD_SUSPEND_RESUME|THREAD_GET_CONTEXT|THREAD_SET_CONTEXT|THREAD_QUERY_INFORMATION,FALSE,t.th32ThreadID); if(h) { handles.push_back(h); DetourUpdateThread(h); } } }while(Thread32Next(snapshot,&t)); CloseHandle(snapshot); }
    error=DetourAttach(&(PVOID&)original_create,create_hook);
    if(!error) error=DetourAttach(&(PVOID&)original_open,open_hook);
    if(!error) error=DetourAttach(&(PVOID&)original_error,error_hook);
    if(!error) error=DetourAttach(&(PVOID&)original_process,process_hook);
    if(error) DetourTransactionAbort(); else error=DetourTransactionCommit();
    for(auto h:handles)CloseHandle(h); return error;
}
extern "C" __declspec(dllexport) DWORD WINAPI Install(void*) {
    std::lock_guard<std::mutex> lock(install_mutex);
    if(!installed) { auto error=install_hooks(); if(error)return error; installed=true; }
    enabled=true;
    if(!active_event) {auto name=L"Local\\WinRust.DialogNative.Active."+std::to_wstring(GetCurrentProcessId());active_event=CreateEventW(nullptr,TRUE,FALSE,name.c_str());}
    if(active_event)SetEvent(active_event);
    native_log(module_home(self_module),"direct hooks enabled v0.4"); return 0;
}
extern "C" __declspec(dllexport) DWORD WINAPI Uninstall(void*) {
    // Keep inert trampolines loaded until process exit; unloading during calls is unsafe.
    enabled=false; if(active_event)ResetEvent(active_event); native_log(module_home(self_module),"direct hooks disabled"); return 0;
}
extern "C" __declspec(dllexport) void WINAPI DetourFinishHelperProcessExport(HWND h,HINSTANCE i,LPSTR c,int n) { DetourFinishHelperProcess(h,i,c,n); }
BOOL WINAPI DllMain(HINSTANCE h,DWORD reason,LPVOID) {
    if(DetourIsHelperProcess())return TRUE;
    if(reason==DLL_PROCESS_ATTACH) {
        self_module=h;DisableThreadLibraryCalls(h);
        // Detours' startup import restores headers before application initialization.
        BOOL early=DetourRestoreAfterWith();
        GetModuleFileNameA(h,child_hook_path,(DWORD)sizeof(child_hook_path));
        if(early) {LONG error=install_hooks(true);if(error)return FALSE;installed=true;enabled=true;}
    }
    return TRUE;
}
