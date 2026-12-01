//! File-selection mode used by the command-mod bridge. Browsing remains Rust-explorer; selecting never opens a file.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::{cell::Cell, sync::OnceLock};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use winrust_common::picker::{Request, MAX_FILES, encode_result, matches};

static REQUEST: OnceLock<(Request, PathBuf)> = OnceLock::new();
thread_local! {
    static BAR: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static OK: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static CANCEL: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static SYSTEM: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static DONE: Cell<bool> = const { Cell::new(false) };
    static BROKER: Cell<HANDLE> = const { Cell::new(ptr::null_mut()) };
}
pub const TIMER: usize = 83;

pub fn init() -> bool {
    let Some(path) = env::args().skip_while(|a| a != "--picker-request").nth(1) else { return true };
    let path = PathBuf::from(path);
    let loaded = fs::read(&path).ok().filter(|b| b.len() <= 131072).and_then(|b| Request::decode(&b).ok());
    let Some(request) = loaded else { return false };
    REQUEST.set((request, path)).is_ok()
}
pub fn enabled() -> bool { REQUEST.get().is_some() }
pub fn multiple() -> bool { REQUEST.get().is_none_or(|r| r.0.multiple) }
pub fn initial() -> Option<PathBuf> { REQUEST.get().map(|r| network::normalize(&r.0.initial)) }
pub fn owner() -> HWND { REQUEST.get().map_or(ptr::null_mut(), |r| r.0.owner as HWND) }
pub fn title(dir: &Path) -> String { REQUEST.get().map_or_else(|| dir.display().to_string(), |r| format!("{} — Rust-explorer — {}", r.0.title, dir.display())) }
pub fn visible(name: &str) -> bool { REQUEST.get().is_none_or(|r| matches(name, &r.0.pattern)) }
pub fn height() -> i32 { if enabled() { ui::sc(68) } else { 0 } }

fn result(paths: &[PathBuf]) -> std::io::Result<()> {
    let Some((request, path)) = REQUEST.get() else { return Ok(()) };
    let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let output = path.with_extension("result");
    let temp = path.with_extension("result.tmp");
    fs::write(&temp, encode_result(request.token, &paths))?;
    fs::rename(temp, output)
}

pub unsafe fn accept(h: HWND, paths: Vec<PathBuf>) {
    if paths.len() == 1 && paths[0].is_dir() { super::load(h, paths[0].clone()); return; }
    if paths.is_empty() { return; }
    if paths.len() > MAX_FILES || (!multiple() && paths.len() > 1) || paths.iter().any(|p| !p.is_file() || !visible(&p.file_name().unwrap_or_default().to_string_lossy())) {
        super::warn(h, t!("Выберите подходящие файлы", "Select matching files", zh: "请选择符合文件类型的文件"));
        return;
    }
    match result(&paths) {
        Ok(()) => { DONE.set(true); DestroyWindow(h); }
        Err(error) => super::warn(h, &error.to_string()),
    }
}
pub unsafe fn choose(h: HWND) { accept(h, super::selected().2); }
pub unsafe fn cancel(h: HWND) { let _ = result(&[]); DONE.set(true); DestroyWindow(h); }
pub unsafe fn fallback(h: HWND) {
    if let Some((request, path)) = REQUEST.get() { let _ = fs::write(path.with_extension("result"), winrust_common::picker::encode_fallback(request.token)); }
    DONE.set(true); DestroyWindow(h);
}
pub fn on_destroy() {
    if enabled() && !DONE.replace(true) { let _ = result(&[]); }
    let process = BROKER.replace(ptr::null_mut());
    if !process.is_null() { unsafe { CloseHandle(process); } }
}

pub unsafe fn ready(h: HWND) {
    if let Some((request, _)) = REQUEST.get() {
        if !BROKER.get().is_null() {
            SetPropW(h, w("WinRust.Picker.Broker").as_ptr(), request.broker as HANDLE);
            SetPropW(h, w("WinRust.Picker.Ready").as_ptr(), request.token as HANDLE);
            SetForegroundWindow(h);
        }
    }
}

/// The picker is also a recovery guard: a crashed bridge must never strand an application's hidden modal dialog.
pub unsafe fn tick(h: HWND) {
    let process = BROKER.get();
    if process.is_null() || WaitForSingleObject(process, 0) != WAIT_OBJECT_0 { return; }
    if let Some((request, _)) = REQUEST.get() {
        let owner = request.owner as HWND;
        if GetPropW(owner, w("WinRust.DialogBridge.Request").as_ptr()) as u64 == request.token {
            ShowWindowAsync(owner, SW_SHOWNA);
            RemovePropW(owner, w("WinRust.DialogBridge.Request").as_ptr());
        }
    }
    fallback(h);
}

pub unsafe fn changed() {
    if !enabled() { return; }
    EnableWindow(OK.get(), !super::selected().2.is_empty() as i32);
    InvalidateRect(BAR.get(), ptr::null(), 0);
}

pub unsafe fn register(inst: HINSTANCE) {
    if enabled() { RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: w("RxPickerBar").as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), ..std::mem::zeroed() }); }
}
pub unsafe fn create(h: HWND) {
    if !enabled() { return; }
    if let Some((request, _)) = REQUEST.get() {
        BROKER.set(OpenProcess(PROCESS_SYNCHRONIZE, 0, request.broker));
        SetTimer(h, TIMER, 250, None);
    }
    let inst = GetModuleHandleW(ptr::null());
    let bar = CreateWindowExW(WS_EX_CONTROLPARENT, w("RxPickerBar").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, h, ptr::null_mut(), inst, ptr::null());
    BAR.set(bar);
    let button = |id, label: &str| CreateWindowExW(0, w("BUTTON").as_ptr(), w(label).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32, 0, 0, 0, 0, bar, id as _, inst, ptr::null());
    OK.set(button(1usize, t!("Открыть", "Open", zh: "打开")));
    CANCEL.set(button(2usize, t!("Отмена", "Cancel", zh: "取消")));
    SYSTEM.set(button(3usize, t!("Системное окно", "System dialog", zh: "使用系统窗口")));
    changed();
}
pub unsafe fn layout(cw: i32, ch: i32) {
    if !enabled() { return; }
    let h = height();
    MoveWindow(BAR.get(), 0, ch - ui::sc(ui::STATUS_H) - h, cw, h, 1);
    MoveWindow(OK.get(), cw - ui::sc(222), ui::sc(16), ui::sc(96), ui::sc(34), 1);
    MoveWindow(CANCEL.get(), cw - ui::sc(114), ui::sc(16), ui::sc(96), ui::sc(34), 1);
    MoveWindow(SYSTEM.get(), cw - ui::sc(374), ui::sc(16), ui::sc(140), ui::sc(34), 1);
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_COMMAND => { match wp & 0xFFFF { 1 => choose(GetParent(h)), 2 => cancel(GetParent(h)), 3 => fallback(GetParent(h)), _ => {} }; 0 }
        WM_ERASEBKGND => 1,
        WM_DRAWITEM => {
            let d = &*(lp as *const DRAWITEMSTRUCT);
            let primary = d.CtlID == 1;
            let pal = ui::pal();
            let enabled = IsWindowEnabled(d.hwndItem) != 0;
            let bg = if primary && enabled { pal.accent } else { pal.hover };
            ui::fill(d.hDC, d.rcItem, bg, ui::sc(8));
            SetBkMode(d.hDC, TRANSPARENT as i32);
            let f = ui::font(14, 500, ui::ui_face());
            let old = SelectObject(d.hDC, f as _);
            ui::text(d.hDC, match d.CtlID { 1 => t!("Открыть", "Open", zh: "打开"), 2 => t!("Отмена", "Cancel", zh: "取消"), _ => t!("Системное окно", "System dialog", zh: "使用系统窗口") }, d.rcItem, if !enabled { ui::off() } else if primary { winrust_common::style::on_accent() } else { pal.text }, DT_CENTER);
            if d.itemState & ODS_FOCUS != 0 { DrawFocusRect(d.hDC, &d.rcItem); }
            SelectObject(d.hDC, old); DeleteObject(f as _);
            1
        }
        WM_PAINT => {
            let mut ps = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            let mut r: RECT = std::mem::zeroed(); GetClientRect(h, &mut r);
            let b = CreateSolidBrush(ui::pal().bg); FillRect(dc, &r, b); DeleteObject(b as _);
            let f = ui::font(13, 400, ui::ui_face()); let old = SelectObject(dc, f as _);
            SetBkMode(dc, TRANSPARENT as i32);
            let count = super::selected().2.len();
            let info = if count > 0 { tf!("Выбрано: {}", "Selected: {}", zh: "已选择 {} 项", count) } else { t!("Выберите файл", "Choose a file", zh: "请选择文件，双击或按 Enter 打开").into() };
            ui::text(dc, &info, RECT { left: ui::sc(20), top: ui::sc(8), right: r.right - ui::sc(390), bottom: ui::sc(34) }, ui::pal().text, DT_LEFT);
            if let Some((request, _)) = REQUEST.get() { ui::text(dc, &request.pattern, RECT { left: ui::sc(20), top: ui::sc(34), right: r.right - ui::sc(390), bottom: ui::sc(58) }, ui::pal().dim, DT_LEFT); }
            SelectObject(dc, old); DeleteObject(f as _); EndPaint(h, &ps); 0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}
