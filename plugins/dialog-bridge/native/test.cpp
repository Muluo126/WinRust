// Integration tests touch only this executable's own fixture windows and files.
#include "protocol.h"
#include <UIAutomation.h>
#include <wrl/client.h>
#include <thread>
#include <sstream>
using Microsoft::WRL::ComPtr;
constexpr HRESULT cancelled=HRESULT_FROM_WIN32(ERROR_CANCELLED);
static std::atomic<int> native_created{0};
static bool cancel_system=false;
static LRESULT CALLBACK cbt(int code,WPARAM w,LPARAM l) {if(code==HCBT_CREATEWND||code==HCBT_ACTIVATE) {wchar_t name[128]{};GetClassNameW((HWND)w,name,128);if(wcscmp(name,L"#32770")==0) {if(code==HCBT_CREATEWND)++native_created;else if(cancel_system)PostMessageW((HWND)w,WM_COMMAND,IDCANCEL,0);}}return CallNextHookEx(nullptr,code,w,l);}
static void check(bool ok,const char* what) {if(!ok)throw std::runtime_error(what);}
static void require(HRESULT hr,const char* what) {check(SUCCEEDED(hr),what);}
struct Find {HWND owner; HWND picker=nullptr;};
static BOOL CALLBACK find_picker(HWND h,LPARAM data) {
    auto& f=*(Find*)data;wchar_t name[128]{};GetClassNameW(h,name,128);
    if(wcscmp(name,L"RustExplorer")==0&&GetWindow(h,GW_OWNER)==f.owner&&IsWindowVisible(h)) {
        DWORD pid=0;GetWindowThreadProcessId(h,&pid);HANDLE process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,FALSE,pid);
        wchar_t image[32768];DWORD size=32768;
        if(process) {if(QueryFullProcessImageNameW(process,0,image,&size)&&_wcsicmp(image,(module_home()/L"rust-explorer-picker.exe").c_str())==0)f.picker=h;CloseHandle(process);}
    }return TRUE;
}
static BOOL CALLBACK find_button(HWND h,LPARAM data) {auto f=(std::pair<int,HWND*>*)data;wchar_t cls[64]{};GetClassNameW(h,cls,64);if(GetDlgCtrlID(h)==f->first&&wcscmp(cls,L"Button")==0)*f->second=h;return TRUE;}
static void act(HWND owner,const std::vector<std::wstring>& files,int action) {
    Find f{owner};ULONGLONG start=GetTickCount64();
    while(GetTickCount64()-start<12000) {EnumWindows(find_picker,(LPARAM)&f);if(f.picker)break;Sleep(50);}
    check(f.picker!=nullptr,"Rust picker did not appear");Sleep(500);
    check(native_created==0,"A native #32770 dialog was created before selection");
    check(!IsWindowEnabled(owner),"Application owner was not modal");
    if(action==4) {
        DWORD pid=0;GetWindowThreadProcessId(f.picker,&pid);HANDLE p=OpenProcess(PROCESS_TERMINATE,FALSE,pid);check(p!=nullptr,"Owned picker crash-test handle");TerminateProcess(p,23);CloseHandle(p);return;
    }
    ComPtr<IUIAutomation> a;require(CoCreateInstance(CLSID_CUIAutomation,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&a)),"UIA");
    ComPtr<IUIAutomationElement> root;require(a->ElementFromHandle(f.picker,&root),"Picker accessibility");
    if(action==1) {
        ComPtr<IUIAutomationCondition> c;require(a->CreateTrueCondition(&c),"UIA condition");ComPtr<IUIAutomationElementArray> elements;require(root->FindAll(TreeScope_Descendants,c.Get(),&elements),"UIA rows");
        int count=0,selected=0;elements->get_Length(&count);
        for(int i=0;i<count;i++) {
            ComPtr<IUIAutomationElement> e;elements->GetElement(i,&e);CONTROLTYPEID type=0;e->get_CurrentControlType(&type);if(type!=UIA_ListItemControlTypeId)continue;
            BSTR name=nullptr;e->get_CurrentName(&name);std::wstring text=name?name:L"";SysFreeString(name);
            bool match=std::any_of(files.begin(),files.end(),[&](auto& file){return fs::path(file).filename().wstring()==text;});if(!match)continue;
            ComPtr<IUIAutomationSelectionItemPattern> p;require(e->GetCurrentPatternAs(UIA_SelectionItemPatternId,IID_PPV_ARGS(&p)),"Selection pattern");
            require(selected?p->AddToSelection():p->Select(),"Select fixture");selected++;
        }
        check(selected==(int)files.size(),"Selected fixture count mismatch");
    }
    HWND button=nullptr;std::pair<int,HWND*> search{action,&button};EnumChildWindows(f.picker,find_button,(LPARAM)&search);check(button!=nullptr,"Picker button");
    ComPtr<IUIAutomationElement> element;require(a->ElementFromHandle(button,&element),"Action accessibility");ComPtr<IUIAutomationInvokePattern> invoke;require(element->GetCurrentPatternAs(UIA_InvokePatternId,IID_PPV_ARGS(&invoke)),"Invoke pattern");require(invoke->Invoke(),"Picker action");
}
struct RejectOnce: IFileDialogEvents {
    ULONG refs=1;int calls=0;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id,void** p)override{if(!p)return E_POINTER;*p=nullptr;if(id!=IID_IUnknown&&id!=IID_IFileDialogEvents)return E_NOINTERFACE;*p=this;AddRef();return S_OK;}
    ULONG STDMETHODCALLTYPE AddRef()override{return ++refs;}ULONG STDMETHODCALLTYPE Release()override{auto n=--refs;if(!n)delete this;return n;}
    HRESULT STDMETHODCALLTYPE OnFileOk(IFileDialog* d)override {ComPtr<IShellItem> item;if(FAILED(d->GetResult(&item)))return E_FAIL;return ++calls==1?S_FALSE:S_OK;}
    HRESULT STDMETHODCALLTYPE OnFolderChanging(IFileDialog*,IShellItem*)override{return S_OK;}HRESULT STDMETHODCALLTYPE OnFolderChange(IFileDialog*)override{return S_OK;}
    HRESULT STDMETHODCALLTYPE OnSelectionChange(IFileDialog*)override{return S_OK;}HRESULT STDMETHODCALLTYPE OnShareViolation(IFileDialog*,IShellItem*,FDE_SHAREVIOLATION_RESPONSE*)override{return E_NOTIMPL;}
    HRESULT STDMETHODCALLTYPE OnTypeChange(IFileDialog*)override{return S_OK;}HRESULT STDMETHODCALLTYPE OnOverwrite(IFileDialog*,IShellItem*,FDE_OVERWRITE_RESPONSE*)override{return E_NOTIMPL;}
};
int wmain(int argc,wchar_t** argv) {
    const auto home=module_home();std::ofstream report(home/L"zero-flash-test.txt",std::ios::trunc);HWND owner=nullptr;
    try {
        require(CoInitializeEx(nullptr,COINIT_APARTMENTTHREADED),"Initialize COM");
        owner=CreateWindowExW(0,L"STATIC",L"WinRust zero-flash fixture",WS_OVERLAPPEDWINDOW|WS_VISIBLE,100,100,400,240,nullptr,nullptr,GetModuleHandleW(nullptr),nullptr);check(owner!=nullptr,"Fixture owner");
        if(argc>1&&wcscmp(argv[1],L"--external")==0) {
            auto name=L"Local\\WinRust.DialogNative.Active."+std::to_wstring(GetCurrentProcessId());bool ready=false;auto start=GetTickCount64();
            while(GetTickCount64()-start<15000) {HANDLE e=OpenEventW(SYNCHRONIZE,FALSE,name.c_str());if(e){ready=WaitForSingleObject(e,0)==WAIT_OBJECT_0;CloseHandle(e);}if(ready)break;Sleep(100);}
            check(ready,"Controller did not inject and enable this fixture client");report<<"PASS external normal-user loader\n";
        } else {
            HMODULE dll=LoadLibraryW((home/L"winrust-dialog-hook-v0.4.dll").c_str());check(dll!=nullptr,"Load hook DLL");auto install=(DWORD(WINAPI*)(void*))GetProcAddress(dll,"Install");check(install&&install(nullptr)==0,"Install hooks");
        }
        auto hook=SetWindowsHookExW(WH_CBT,cbt,nullptr,GetCurrentThreadId());check(hook!=nullptr,"Observe native window creation");
        auto dir=home/L"fixtures";fs::create_directories(dir);std::vector<std::wstring> all{(dir/L"测试 file 1.txt").wstring(),(dir/L"second.txt").wstring()};
        for(auto& p:all){std::ofstream f(fs::path(p),std::ios::trunc);f<<"Owned WinRust test fixture\n";}
        for(int mode=0;mode<9;mode++) {
            const bool legacy=mode>=4&&mode<=7,multi=mode==1||mode==5,cancel=mode==2||mode==6,crash=mode==3,small_buffer=mode==7,reject=mode==8;
            auto expected=multi?all:std::vector<std::wstring>{all[0]};std::string error;
            native_created=0;
            std::thread worker([&]{CoInitializeEx(nullptr,COINIT_MULTITHREADED);try {act(owner,expected,crash?4:cancel?2:1);if(reject){Sleep(500);act(owner,expected,1);}}catch(const std::exception& e){error=e.what();Find f{owner};EnumWindows(find_picker,(LPARAM)&f);if(f.picker)PostMessageW(f.picker,WM_CLOSE,0,0);}CoUninitialize();});
            std::vector<std::wstring> actual;HRESULT hr=E_FAIL;DWORD extended=0;
            if(!legacy) {
                ComPtr<IFileOpenDialog> d;require(CoCreateInstance(CLSID_FileOpenDialog,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&d)),"Create modern dialog");
                require(d->SetOptions(FOS_FORCEFILESYSTEM|FOS_FILEMUSTEXIST|FOS_NOCHANGEDIR|(multi?FOS_ALLOWMULTISELECT:0)),"Modern options");
                ComPtr<IShellItem> folder;require(SHCreateItemFromParsingName(dir.c_str(),nullptr,IID_PPV_ARGS(&folder)),"Initial directory");require(d->SetFolder(folder.Get()),"Set folder");
                COMDLG_FILTERSPEC spec{L"Text files",L"*.txt"};require(d->SetFileTypes(1,&spec),"File filter");d->SetTitle(L"WinRust zero-flash test");
                ComPtr<RejectOnce> sink;DWORD cookie=0;if(reject){sink.Attach(new RejectOnce);require(d->Advise(sink.Get(),&cookie),"Advise");}
                hr=d->Show(owner);
                if(SUCCEEDED(hr)) {ComPtr<IShellItemArray> items;require(d->GetResults(&items),"Modern GetResults");DWORD count=0;items->GetCount(&count);for(DWORD i=0;i<count;i++){ComPtr<IShellItem> item;items->GetItemAt(i,&item);actual.push_back(item_path(item.Get()));}
                    ComPtr<IShellItem> first;require(d->GetResult(&first),"Modern GetResult");check(item_path(first.Get())==actual.front(),"GetResult mismatch");PWSTR name=nullptr;require(d->GetFileName(&name),"Modern GetFileName");check(name==fs::path(actual.front()).filename().wstring(),"GetFileName mismatch");CoTaskMemFree(name);
                }
                if(reject){check(sink->calls==2,"Validation veto/retry failed");d->Unadvise(cookie);}
            } else {
                wchar_t files[4096]{};OPENFILENAMEW ofn{sizeof(ofn)};ofn.hwndOwner=owner;ofn.lpstrInitialDir=dir.c_str();ofn.lpstrFile=files;ofn.nMaxFile=small_buffer?2:4096;ofn.Flags=OFN_EXPLORER|OFN_FILEMUSTEXIST|OFN_NOCHANGEDIR|(multi?OFN_ALLOWMULTISELECT:0);ofn.lpstrFilter=L"Text files\0*.txt\0\0";
                auto ok=GetOpenFileNameW(&ofn);extended=CommDlgExtendedError();hr=ok?S_OK:cancelled;
                if(ok) {auto p=files+wcslen(files)+1;if(multi){while(*p){actual.push_back((fs::path(files)/p).wstring());p+=wcslen(p)+1;}}else actual.push_back(files);check(ofn.nFileOffset>0,"Legacy file offset");}
            }
            worker.join();check(error.empty(),error.c_str());check(native_created==0,"Native dialog created during replacement");check(IsWindowEnabled(owner),"Owner was left disabled");
            if(cancel||crash)check(hr==cancelled,"Cancellation/crash HRESULT");else if(small_buffer)check(extended==FNERR_BUFFERTOOSMALL,"Legacy buffer overflow handling");else {require(hr,"Picker call result");std::sort(actual.begin(),actual.end());std::sort(expected.begin(),expected.end());check(actual==expected,"Returned paths mismatch");}
            report<<"PASS mode "<<mode<<" native_dialogs_created="<<native_created<<" owner_enabled=1\n";report.flush();
        }
        if(argc>1&&wcscmp(argv[1],L"--external")==0) {
            auto exe=home/L"winrust-dialog-native.exe";std::wstring cmd=L"\""+exe.wstring()+L"\" --stop";STARTUPINFOW si{sizeof(si)};PROCESS_INFORMATION pi{};
            check(CreateProcessW(exe.c_str(),cmd.data(),nullptr,nullptr,FALSE,CREATE_NO_WINDOW,nullptr,home.c_str(),&si,&pi)!=FALSE,"Start stop command");check(WaitForSingleObject(pi.hProcess,20000)==WAIT_OBJECT_0,"Stop command timed out");CloseHandle(pi.hThread);CloseHandle(pi.hProcess);
            auto name=L"Local\\WinRust.DialogNative.Active."+std::to_wstring(GetCurrentProcessId());HANDLE active=OpenEventW(SYNCHRONIZE,FALSE,name.c_str());check(active&&WaitForSingleObject(active,0)==WAIT_TIMEOUT,"Hooks still enabled after stop");CloseHandle(active);
            native_created=0;cancel_system=true;ComPtr<IFileOpenDialog> native;require(CoCreateInstance(CLSID_FileOpenDialog,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&native)),"Create restored native dialog");
            auto hr=native->Show(owner);cancel_system=false;check(hr==cancelled&&native_created>0&&IsWindowEnabled(owner),"Stopping did not restore the original native dialog");
            report<<"PASS stop restores original system dialog; CBT observer detects native creation\n";
        }
        UnhookWindowsHookEx(hook);DestroyWindow(owner);report<<"PASS all 9 zero-native-window cases: modern/legacy single/multi/cancel, picker crash, buffer bounds, validation veto\n";return 0;
    }catch(const std::exception& e){report<<"FAIL "<<e.what()<<"\n";if(owner){EnableWindow(owner,TRUE);DestroyWindow(owner);}return 1;}
}
