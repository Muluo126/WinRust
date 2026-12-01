//! Out-of-process common Open-dialog bridge, started by the documented WinRust command-mod format.
#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
use std::{collections::HashSet, fs, io, path::{Path, PathBuf}, ptr, process::{Command, Stdio}, sync::{Arc, atomic::{AtomicBool, Ordering}}, thread, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::{Controls::*, Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*}};
use winrust_common::picker::{Request, decode_result, native_selection, is_fallback};

const PROPERTY: &str = "WinRust.DialogBridge.Request";
const STOP: &str = "Local\\WinRust.DialogBridge.Stop";
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn home() -> PathBuf { std::env::current_exe().unwrap().parent().unwrap().to_path_buf() }
fn log(text: &str) {
    use io::Write;
    let path = home().join("bridge.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > 524288) { let _ = fs::write(&path, ""); }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) { let _ = writeln!(file, "{} {text}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()); }
}
unsafe fn class(h: HWND) -> String {
    let mut text = [0u16; 128]; let n = GetClassNameW(h, text.as_mut_ptr(), text.len() as i32);
    String::from_utf16_lossy(&text[..n.max(0) as usize])
}
unsafe fn send(h: HWND, message: u32, wp: usize, lp: isize) -> Option<usize> {
    let mut result = 0;
    (SendMessageTimeoutW(h, message, wp, lp, SMTO_ABORTIFHUNG, 250, &mut result) != 0).then_some(result)
}
unsafe fn text(h: HWND) -> String {
    let mut buffer = vec![0u16; 8192];
    let size = send(h, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize).unwrap_or(0).min(buffer.len() - 1);
    String::from_utf16_lossy(&buffer[..size])
}
unsafe extern "system" fn collect(h: HWND, data: LPARAM) -> i32 { (*(data as *mut Vec<isize>)).push(h as isize); 1 }
unsafe fn children(h: HWND) -> Vec<isize> { let mut v = vec![]; EnumChildWindows(h, Some(collect), &mut v as *mut _ as isize); v }
unsafe fn process_name(pid: u32) -> String {
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() { return String::new(); }
    let mut buffer = vec![0u16; 32768]; let mut size = buffer.len() as u32;
    let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size);
    CloseHandle(handle);
    if ok == 0 { return String::new(); }
    Path::new(&String::from_utf16_lossy(&buffer[..size as usize])).file_name().unwrap_or_default().to_string_lossy().to_lowercase()
}
fn open_label(label: &str) -> bool {
    let s = label.replace('&', "").to_lowercase();
    (s.contains("open") || s.contains("打开") || s.contains("选择") || s.contains("開く"))
        && !["save", "保存", "folder", "文件夹", "目录", "フォルダー"].iter().any(|word| s.contains(word))
}
fn pattern(label: &str) -> String {
    let candidate = label.rsplit_once('(').and_then(|(_, s)| s.strip_suffix(')')).unwrap_or(label).trim();
    if candidate.contains('*') || candidate.contains('?') { candidate.to_string() } else { "*.*".into() }
}

/// A snapshot is tied to the exact original dialog, process, filename control and a per-window property token.
#[derive(Clone, Debug)]
struct Native { hwnd: isize, edit: isize, open: isize, pid: u32, multiple: bool, initial: String, pattern: String, title: String }
impl Native {
    unsafe fn detect(h: HWND) -> Option<Self> {
        if IsWindowVisible(h) == 0 || class(h) != "#32770" { return None; }
        let items = children(h);
        let open = items.iter().copied().find(|&c| GetDlgCtrlID(c as _) == 1 && class(c as _) == "Button" && open_label(&text(c as _)))?;
        let edit = items.iter().copied().find(|&c| {
            if class(c as _) != "Edit" { return false; }
            if GetDlgCtrlID(c as _) == edt1 as i32 { return true; }
            let mut p = GetParent(c as _);
            while !p.is_null() && p != h { if GetDlgCtrlID(p) == cmb13 as i32 { return true; } p = GetParent(p); }
            false
        })?;
        let mut pid = 0; GetWindowThreadProcessId(h, &mut pid);
        let types = items.iter().copied().find(|&c| GetDlgCtrlID(c as _) == cmb1 as i32);
        let filter = types.map_or_else(|| "*.*".into(), |h| pattern(&text(h as _)));
        let list = items.iter().copied().find(|&c| class(c as _) == "SysListView32");
        let mut multiple = list.is_some_and(|l| GetWindowLongPtrW(l as _, GWL_STYLE) as u32 & LVS_SINGLESEL == 0);
        let mut initial = fs::read_to_string(home().join("last-folder.txt")).ok().filter(|p| Path::new(p.trim()).is_dir()).map(|p| p.trim().into()).unwrap_or_else(|| std::env::var("USERPROFILE").unwrap_or("C:\\".into()));
        // UI Automation is read-only here: current directory and whether the native view allows multi-selection.
        use windows::Win32::{Foundation::HWND as WHWND, System::Com::*, UI::Accessibility::*};
        if let Ok(automation) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
            if let (Ok(root), Ok(condition)) = (automation.ElementFromHandle(WHWND(h)), automation.CreateTrueCondition()) {
                if let Ok(elements) = root.FindAll(TreeScope_Descendants, &condition) {
                    for i in 0..elements.Length().unwrap_or(0).min(512) {
                        let Ok(element) = elements.GetElement(i) else { continue };
                        let name = element.CurrentName().map(|v| v.to_string()).unwrap_or_default();
                        let kind = element.CurrentClassName().map(|v| v.to_string()).unwrap_or_default();
                        let id = element.CurrentAutomationId().map(|v| v.to_string()).unwrap_or_default();
                        let address = name.strip_prefix("地址: ").or_else(|| name.strip_prefix("地址：")).or_else(|| name.strip_prefix("Address: "));
                        if let Some(path) = address.filter(|s| Path::new(s).is_absolute() && Path::new(s).is_dir()) { initial = path.into(); }
                        if kind == "UIItemsView" || id == "ItemsView" || kind == "SysListView32" {
                            if let Ok(selection) = element.GetCurrentPatternAs::<IUIAutomationSelectionPattern>(UIA_SelectionPatternId) { multiple = selection.CurrentCanSelectMultiple().is_ok_and(|v| v.as_bool()); }
                        }
                    }
                }
            }
        }
        Some(Self { hwnd: h as isize, edit, open, pid, multiple, initial, pattern: filter, title: text(h) })
    }
    unsafe fn lease(&self, token: u64) -> bool { SetPropW(self.hwnd as _, wide(PROPERTY).as_ptr(), token as HANDLE) != 0 }
    unsafe fn same_window(&self, token: u64) -> bool {
        let h = self.hwnd as HWND; let mut pid = 0; GetWindowThreadProcessId(h, &mut pid);
        IsWindow(h) != 0 && pid == self.pid && GetPropW(h, wide(PROPERTY).as_ptr()) as u64 == token
    }
    unsafe fn valid(&self, token: u64) -> bool {
        self.same_window(token) && IsWindow(self.edit as _) != 0 && IsChild(self.hwnd as _, self.edit as _) != 0 && IsChild(self.hwnd as _, self.open as _) != 0 && GetDlgCtrlID(self.open as _) == 1
    }
    unsafe fn release(&self, token: u64) { if self.same_window(token) { RemovePropW(self.hwnd as _, wide(PROPERTY).as_ptr()); } }
    unsafe fn complete(&self, token: u64, paths: &[String]) -> io::Result<()> {
        if !self.valid(token) { return Err(io::Error::other("The original file dialog has closed")); }
        if paths.is_empty() { PostMessageW(self.hwnd as _, WM_COMMAND, 2, 0); return Ok(()); }
        if !self.multiple && paths.len() > 1 { return Err(io::Error::other("Native dialog allows a single file")); }
        if paths.iter().any(|p| !Path::new(p).is_file()) { return Err(io::Error::other("Selected file no longer exists")); }
        let value = wide(&native_selection(paths)?);
        if send(self.edit as _, WM_SETTEXT, 0, value.as_ptr() as isize).unwrap_or(0) == 0 { return Err(io::Error::other("Native filename field did not accept the selection")); }
        thread::sleep(Duration::from_millis(100));
        if !self.valid(token) || IsWindowEnabled(self.open as _) == 0 { return Err(io::Error::other("Native Open button is unavailable")); }
        PostMessageW(self.open as _, BM_CLICK, 0, 0);
        Ok(())
    }
}

struct NativeVisibility { native: Native, token: u64, hidden: bool }
impl NativeVisibility {
    fn hide(&mut self) -> io::Result<()> {
        unsafe {
            if !self.native.valid(self.token) { return Err(io::Error::other("The original dialog has closed")); }
            if ShowWindowAsync(self.native.hwnd as _, SW_HIDE) == 0 { return Err(io::Error::last_os_error()); }
            self.hidden = true;
        }
        Ok(())
    }
}
impl Drop for NativeVisibility {
    fn drop(&mut self) {
        unsafe { if self.hidden && self.native.same_window(self.token) { ShowWindowAsync(self.native.hwnd as _, SW_SHOWNA); } }
    }
}

unsafe fn picker_window(pid: u32, owner: isize, token: u64) -> Option<isize> {
    let mut all: Vec<isize> = vec![]; EnumWindows(Some(collect), &mut all as *mut _ as isize);
    all.into_iter().find(|h| {
        let mut window_pid = 0; GetWindowThreadProcessId(*h as _, &mut window_pid);
        window_pid == pid && GetWindow(*h as _, GW_OWNER) == owner as HWND
            && class(*h as _) == "RustExplorer" && IsWindowVisible(*h as _) != 0
            && GetPropW(*h as _, wide("WinRust.Picker.Ready").as_ptr()) as u64 == token
    })
}

fn bridge(native: Native, stopping: Arc<AtomicBool>) {
    let token = (SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64) | 1;
    if !unsafe { native.lease(token) } { log("skip: dialog is not accessible at normal user privileges"); return; }
    let folder = home().join("jobs").join(format!("{}-{token}", std::process::id()));
    let request_path = folder.join("request.wrpick");
    let request = Request { token, owner: native.hwnd as u64, broker: std::process::id(), multiple: native.multiple, initial: native.initial.clone(), title: native.title.clone(), pattern: native.pattern.clone() };
    let outcome = (|| -> io::Result<()> {
        fs::create_dir_all(&folder)?;
        fs::write(&request_path, request.encode())?;
        let mut child = Command::new(home().join("rust-explorer-picker.exe")).arg("--picker-request").arg(&request_path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(child.id()); }
        let mut visibility = NativeVisibility { native: native.clone(), token, hidden: false };
        let began = Instant::now();
        loop {
            if stopping.load(Ordering::Relaxed) || !unsafe { native.valid(token) } { let _ = child.kill(); let _ = child.wait(); return Ok(()); }
            if child.try_wait()?.is_some() { break; }
            if !visibility.hidden {
                if unsafe { picker_window(child.id(), native.hwnd, token) }.is_some() { visibility.hide()?; }
                else if began.elapsed() > Duration::from_secs(6) { let _ = child.kill(); let _ = child.wait(); return Err(io::Error::other("Picker readiness handshake timed out")); }
            }
            thread::sleep(Duration::from_millis(100));
        }
        let bytes = fs::read(request_path.with_extension("result"))?;
        if bytes.len() > 20 * 1024 * 1024 { return Err(io::Error::other("Picker result is too large")); }
        if is_fallback(&bytes, token) { log("user returned to system dialog"); return Ok(()); }
        let paths = decode_result(&bytes, token, native.multiple)?;
        if let Some(parent) = paths.first().and_then(|p| Path::new(p).parent()) { let _ = fs::write(home().join("last-folder.txt"), parent.to_string_lossy().as_bytes()); }
        unsafe { native.complete(token, &paths)?; }
        let wait = Instant::now();
        while unsafe { native.valid(token) } && wait.elapsed() < Duration::from_millis(1500) { thread::sleep(Duration::from_millis(50)); }
        log(if paths.is_empty() { "cancelled" } else { "selection returned to native dialog" });
        Ok(())
    })();
    if let Err(error) = outcome { log(&format!("fallback to original dialog: {error}")); }
    unsafe { native.release(token); }
    // Every job has a fixed, private directory. Remove only its known IPC files, never user-selected files.
    for name in ["request.wrpick", "request.result", "request.result.tmp"] { let _ = fs::remove_file(folder.join(name)); }
    let _ = fs::remove_dir(folder);
}

unsafe fn run() {
    let mutex = CreateMutexW(ptr::null(), 0, wide("Local\\WinRust.DialogBridge.Instance").as_ptr());
    if mutex.is_null() || GetLastError() == ERROR_ALREADY_EXISTS { return; }
    let stop = CreateEventW(ptr::null(), 1, 0, wide(STOP).as_ptr());
    if stop.is_null() { CloseHandle(mutex); return; }
    ResetEvent(stop);
    let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    let stopping = Arc::new(AtomicBool::new(false));
    let busy = Arc::new(AtomicBool::new(false));
    let mut seen = HashSet::new();
    log("started: standard Open dialogs; Save dialogs remain native");
    while WaitForSingleObject(stop, 350) == WAIT_TIMEOUT {
        seen.retain(|h| IsWindow(*h as HWND) != 0);
        if busy.load(Ordering::Relaxed) { continue; }
        let h = GetAncestor(GetForegroundWindow(), GA_ROOT);
        if h.is_null() || seen.contains(&(h as isize)) { continue; }
        if class(h) != "#32770" { continue; }
        // Do not inspect authentication/security apps or our own test windows. Detection also requires standard filename controls.
        let mut pid = 0; GetWindowThreadProcessId(h, &mut pid);
        let app = process_name(pid);
        if app.contains("winrust-dialog-bridge") || app == "consent.exe" || app == "credentialuibroker.exe" || app == "logonui.exe" { continue; }
        if let Some(native) = Native::detect(h) {
            seen.insert(h as isize);
            let allow = fs::read_to_string(home().join("apps.txt")).unwrap_or_else(|_| "*".into());
            if !allow.lines().map(str::trim).any(|line| line == "*" || line.eq_ignore_ascii_case(&app)) { continue; }
            log(&format!("recognized Open dialog in {app}; multiple={}", native.multiple));
            busy.store(true, Ordering::Relaxed);
            let (busy, stopping) = (busy.clone(), stopping.clone());
            thread::spawn(move || { bridge(native, stopping); busy.store(false, Ordering::Relaxed); });
        }
    }
    stopping.store(true, Ordering::Relaxed);
    for _ in 0..30 { if !busy.load(Ordering::Relaxed) { break; } thread::sleep(Duration::from_millis(100)); }
    CloseHandle(stop); CloseHandle(mutex); log("stopped");
}

unsafe fn exercise_picker(dialog: &Native, expected: &[PathBuf], action: i32, automatic: bool) -> Result<Option<thread::JoinHandle<()>>, String> {
    use windows::Win32::{Foundation::HWND as WHWND, System::Com::*, UI::Accessibility::*};
    let worker = if automatic {
        SetForegroundWindow(dialog.hwnd as _);
        None
    } else {
        let target = dialog.clone();
        Some(thread::spawn(move || bridge(target, Arc::new(AtomicBool::new(false)))))
    };
    let start = Instant::now();
    let mut picker = ptr::null_mut();
    while start.elapsed() < Duration::from_secs(12) {
        let mut all = vec![];
        EnumWindows(Some(collect), &mut all as *mut Vec<isize> as isize);
        for h in all {
            if class(h as _) == "RustExplorer" && GetWindow(h as _, GW_OWNER) == dialog.hwnd as HWND {
                let mut pid = 0; GetWindowThreadProcessId(h as _, &mut pid);
                if process_name(pid) == "rust-explorer-picker.exe" { picker = h as HWND; break; }
            }
        }
        if !picker.is_null() { break; } thread::sleep(Duration::from_millis(100));
    }
    if picker.is_null() { return Err("The Rust-explorer selection window did not appear".into()); }
    thread::sleep(Duration::from_millis(700)); // let the virtual list's accessibility provider publish its rows
    if IsWindowVisible(dialog.hwnd as _) != 0 || IsWindowVisible(picker) == 0 { return Err("The native dialog must be hidden while the Rust-explorer picker is visible".into()); }
    log("self-test PASS: only the Rust-explorer picker is visible");
    if action == 4 || action == 5 {
        let target = if action == 4 {
            let mut pid = 0; GetWindowThreadProcessId(picker, &mut pid); pid
        } else { GetPropW(picker, wide("WinRust.Picker.Broker").as_ptr()) as u32 };
        let process = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, target);
        if process.is_null() { return Err("Cannot open the isolated test process".into()); }
        let mut name = vec![0u16; 32768]; let mut size = name.len() as u32;
        let queried = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut size);
        let image = PathBuf::from(String::from_utf16_lossy(&name[..size as usize]));
        let expected_image = home().join(if action == 4 { "rust-explorer-picker.exe" } else { "winrust-dialog-bridge.exe" });
        if queried == 0 || image != expected_image || target == std::process::id() { CloseHandle(process); return Err("Refusing to terminate a process outside the isolated test package".into()); }
        let killed = TerminateProcess(process, 23); CloseHandle(process);
        if killed == 0 { return Err("Test process termination failed".into()); }
        return Ok(worker);
    }
    let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
    let root = automation.ElementFromHandle(WHWND(picker)).map_err(|e| e.to_string())?;
    let condition = automation.CreateTrueCondition().map_err(|e| e.to_string())?;
    let elements = root.FindAll(TreeScope_Descendants, &condition).map_err(|e| e.to_string())?;
    let mut selected = 0;
    if action == 1 {
        for i in 0..elements.Length().unwrap_or(0) {
            let element = elements.GetElement(i).map_err(|e| e.to_string())?;
            let name = element.CurrentName().map(|v| v.to_string()).unwrap_or_default();
            if element.CurrentControlType().is_ok_and(|c| c == UIA_ListItemControlTypeId)
                && expected.iter().any(|p| p.file_name().unwrap_or_default().to_string_lossy() == name) {
                let pattern = element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).map_err(|e| e.to_string())?;
                if selected == 0 { pattern.Select().map_err(|e| e.to_string())?; } else { pattern.AddToSelection().map_err(|e| e.to_string())?; }
                selected += 1;
            }
        }
        if selected != expected.len() {
            for i in 0..elements.Length().unwrap_or(0).min(100) {
                if let Ok(e) = elements.GetElement(i) { log(&format!("self-test element: type={:?}; class={}; name={}", e.CurrentControlType(), e.CurrentClassName().map(|v| v.to_string()).unwrap_or_default(), e.CurrentName().map(|v| v.to_string()).unwrap_or_default())); }
            }
            return Err(format!("Found {selected} of {} expected picker items", expected.len()));
        }
    }
    let button_id = action;
    let button = children(picker).into_iter().find(|&h| GetDlgCtrlID(h as _) == button_id && class(h as _) == "Button").ok_or("Picker action button is missing")?;
    automation.ElementFromHandle(WHWND(button as _)).and_then(|e| e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)).and_then(|p| p.Invoke()).map_err(|e| e.to_string())?;
    Ok(worker)
}

fn self_test(full_picker: bool, automatic: bool) -> Result<(), String> {
    use windows::{core::PCWSTR, Win32::{System::Com::*, UI::Shell::{*, Common::COMDLG_FILTERSPEC}}};
    let folder = home().join("self-test-fixtures"); fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let expected = vec![folder.join("测试 file 1.txt"), folder.join("second.txt")];
    for path in &expected { fs::write(path, "WinRust dialog bridge test fixture\n").map_err(|e| e.to_string())?; }
    for mode in 0..if automatic { 6 } else if full_picker { 5 } else { 3 } {
        let (cancel, multiple, fallback, fault) = (mode == 1, mode != 2, mode == 3, mode >= 4);
        let (tx, rx) = std::sync::mpsc::channel(); let initial = folder.clone();
        thread::spawn(move || unsafe {
            let result = (|| -> windows::core::Result<Vec<String>> {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
                let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
                dialog.SetTitle(PCWSTR(wide("WinRust dialog bridge self-test").as_ptr()))?;
                let options = FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_NOCHANGEDIR;
                dialog.SetOptions(if multiple { options | FOS_ALLOWMULTISELECT } else { options })?;
                let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide(&initial.to_string_lossy()).as_ptr()), None)?;
                dialog.SetFolder(&item)?;
                let name = wide("Text files (*.txt)"); let spec = wide("*.txt");
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }])?;
                match dialog.Show(None) { Ok(()) => {}, Err(e) if (cancel || fallback || fault) && e.code().0 == 0x800704C7u32 as i32 => return Ok(vec![]), Err(e) => return Err(e) }
                let items = dialog.GetResults()?; let mut paths = vec![];
                for i in 0..items.GetCount()? {
                    let value = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                    paths.push(value.to_string()?); CoTaskMemFree(Some(value.0 as _));
                }
                Ok(paths)
            })();
            let _ = tx.send(result.map_err(|e| e.to_string()));
        });
        let start = Instant::now(); let mut dialog = None;
        while start.elapsed() < Duration::from_secs(12) {
            let mut windows: Vec<isize> = vec![];
            unsafe { EnumWindows(Some(collect), &mut windows as *mut _ as isize); }
            for hwnd in windows {
                let mut pid = 0; unsafe { GetWindowThreadProcessId(hwnd as _, &mut pid); }
                if pid == std::process::id() && unsafe { text(hwnd as _) } == "WinRust dialog bridge self-test" {
                    dialog = unsafe { Native::detect(hwnd as _) }; if dialog.is_some() { break; }
                }
            }
            if dialog.is_some() { break; } thread::sleep(Duration::from_millis(100));
        }
        let dialog = dialog.ok_or("Could not discover the real Windows file dialog")?;
        log(&format!("self-test: detected filename field; multiple={}; filter={}; initial={}", dialog.multiple, dialog.pattern, dialog.initial));
        if dialog.multiple != multiple { unsafe { PostMessageW(dialog.hwnd as _, WM_COMMAND, 2, 0); } return Err("Multi-selection detection failed".into()); }
        let wanted = if multiple { expected.as_slice() } else { &expected[..1] };
        let paths: Vec<String> = if cancel || fallback || fault { vec![] } else { wanted.iter().map(|p| p.to_string_lossy().into_owned()).collect() };
        let action = if fault { mode } else if fallback { 3 } else if cancel { 2 } else { 1 };
        let worker = if full_picker { unsafe { exercise_picker(&dialog, wanted, action, automatic)? } } else {
            let token = 81817; if !unsafe { dialog.lease(token) } { return Err("Dialog lease failed".into()); }
            if unsafe { dialog.complete(token + 1, &paths) }.is_ok() { return Err("Wrong request token was accepted".into()); }
            unsafe { dialog.complete(token, &paths) }.map_err(|e| e.to_string())?;
            None
        };
        if fallback || fault {
            if let Some(worker) = worker { let _ = worker.join(); }
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(3) && (!unsafe { GetPropW(dialog.hwnd as _, wide(PROPERTY).as_ptr()) }.is_null() || unsafe { IsWindowVisible(dialog.hwnd as _) } == 0) { thread::sleep(Duration::from_millis(100)); }
            if unsafe { IsWindowVisible(dialog.hwnd as _) } == 0 || !matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) { return Err("System-dialog fallback failed to restore the original dialog".into()); }
            unsafe { PostMessageW(dialog.hwnd as _, WM_COMMAND, 2, 0); }
            let _ = rx.recv_timeout(Duration::from_secs(5));
            log(match mode { 4 => "self-test PASS: picker crash restores the native dialog", 5 => "self-test PASS: bridge crash restores the native dialog", _ => "self-test PASS: system-dialog fallback leaves original dialog usable" });
            continue;
        }
        let mut actual = rx.recv_timeout(Duration::from_secs(12)).map_err(|e| e.to_string())??;
        let mut paths = paths; actual.sort(); paths.sort();
        if actual != paths { return Err(format!("Selection mismatch: {actual:?}")); }
        if let Some(worker) = worker { let _ = worker.join(); }
        log(if cancel { "self-test PASS: native cancellation" } else if multiple { "self-test PASS: native multi-selection of Unicode and spaced filenames" } else { "self-test PASS: native single selection" });
    }
    Ok(())
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.iter().any(|a| a == "--stop") { unsafe { let event = OpenEventW(EVENT_MODIFY_STATE, 0, wide(STOP).as_ptr()); if !event.is_null() { SetEvent(event); CloseHandle(event); } } return; }
    if args.iter().any(|a| a == "--self-test" || a == "--self-test-picker" || a == "--self-test-auto") {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let result = self_test(args.iter().any(|a| a == "--self-test-picker" || a == "--self-test-auto"), args.iter().any(|a| a == "--self-test-auto"));
        let message = match &result { Ok(()) => "PASS".to_string(), Err(e) => format!("FAIL: {e}") };
        let _ = fs::write(home().join("self-test-result.txt"), &message); log(&message);
        if result.is_err() {
            unsafe {
                let mut all: Vec<isize> = vec![]; EnumWindows(Some(collect), &mut all as *mut _ as isize);
                for h in all {
                    let mut pid = 0; GetWindowThreadProcessId(h as _, &mut pid);
                    if pid == std::process::id() && text(h as _) == "WinRust dialog bridge self-test" { PostMessageW(h as _, WM_COMMAND, 2, 0); }
                }
            }
            thread::sleep(Duration::from_millis(500));
            std::process::exit(1);
        } return;
    }
    unsafe { run(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_open_file_buttons_are_intercepted() {
        for s in ["打开(&O)", "&Open", "选择文件", "開く"] { assert!(open_label(s)); }
        for s in ["保存(&S)", "&Save", "登录", "确定", "Allow", "Cancel", "Select Folder", "选择文件夹"] { assert!(!open_label(s)); }
    }
    #[test]
    fn native_type_descriptions_keep_supported_patterns() {
        assert_eq!(pattern("图片 (*.png;*.jpg)"), "*.png;*.jpg");
        assert_eq!(pattern("All Files (*)"), "*");
        assert_eq!(pattern("文本文件"), "*.*");
    }
}
