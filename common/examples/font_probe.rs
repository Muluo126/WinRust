use std::{ffi::c_void, ptr::null_mut};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontW, DeleteDC, DeleteObject, GetTextFaceW, SelectObject,
};

fn main() {
    let requested = std::env::args().nth(1).unwrap_or_else(|| "超级OPPO圆国标版".to_owned());
    let expected = requested.as_str();
    let selected = winrust_common::style::ui_face();
    assert_eq!(selected, expected, "configured WinRust text font");
    assert_eq!(winrust_common::style::sans_face(), expected);
    assert_ne!(winrust_common::style::icon_face(), expected);
    let name: Vec<u16> = selected.encode_utf16().chain([0]).collect();
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let font = CreateFontW(-20, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, name.as_ptr());
        assert!(!font.is_null());
        let previous = SelectObject(dc, font as *mut c_void);
        let mut face = [0u16; 64];
        let count = GetTextFaceW(dc, face.len() as i32, face.as_mut_ptr());
        assert!(count > 0);
        let end = face.iter().position(|&c| c == 0).unwrap_or(face.len());
        let actual = String::from_utf16_lossy(&face[..end]);
        SelectObject(dc, previous);
        DeleteObject(font as *mut c_void);
        DeleteDC(dc);
        assert_eq!(actual, expected, "GDI must select the installed font rather than fall back");
        println!("PASS: WinRust text font and GDI selected face = {actual}");
        println!("Icon font preserved: {}", winrust_common::style::icon_face());
    }
}
