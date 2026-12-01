//! Small, bounded IPC records shared by the dialog bridge and the standalone Rust-explorer picker.
use std::io::{self, Read};

const REQUEST: &[u8; 8] = b"WRPICK02";
const RESPONSE: &[u8; 8] = b"WRDONE01";
pub const MAX_FILES: usize = 512;
const MAX_TEXT: usize = 32768;

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub token: u64,
    pub owner: u64,
    pub broker: u32,
    pub multiple: bool,
    pub initial: String,
    pub title: String,
    pub pattern: String,
}

fn invalid() -> io::Error { io::Error::new(io::ErrorKind::InvalidData, "Invalid picker record") }
fn number(input: &mut &[u8]) -> io::Result<u64> {
    let mut b = [0; 8];
    input.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}
fn text(input: &mut &[u8]) -> io::Result<String> {
    let size = number(input)? as usize;
    if size > MAX_TEXT || size > input.len() { return Err(invalid()); }
    let value = String::from_utf8(input[..size].to_vec()).map_err(|_| invalid())?;
    if value.contains('\0') { return Err(invalid()); }
    *input = &input[size..];
    Ok(value)
}
fn put_text(output: &mut Vec<u8>, value: &str) {
    output.extend((value.len() as u64).to_le_bytes());
    output.extend(value.as_bytes());
}
fn header(input: &mut &[u8], magic: &[u8; 8]) -> io::Result<()> {
    if input.len() < 8 || &input[..8] != magic { return Err(invalid()); }
    *input = &input[8..];
    Ok(())
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = REQUEST.to_vec();
        out.extend(self.token.to_le_bytes());
        out.extend(self.owner.to_le_bytes());
        out.extend((self.broker as u64).to_le_bytes());
        out.extend((self.multiple as u64).to_le_bytes());
        for value in [&self.initial, &self.title, &self.pattern] { put_text(&mut out, value); }
        out
    }
    pub fn decode(mut input: &[u8]) -> io::Result<Self> {
        header(&mut input, REQUEST)?;
        let (token, owner, broker, multi) = (number(&mut input)?, number(&mut input)?, number(&mut input)?, number(&mut input)?);
        if token == 0 || broker == 0 || broker > u32::MAX as u64 || multi > 1 { return Err(invalid()); }
        let result = Self { token, owner, broker: broker as u32, multiple: multi == 1, initial: text(&mut input)?, title: text(&mut input)?, pattern: text(&mut input)? };
        if !input.is_empty() { return Err(invalid()); }
        Ok(result)
    }
}

pub fn encode_result(token: u64, paths: &[String]) -> Vec<u8> {
    let mut out = RESPONSE.to_vec();
    out.extend(token.to_le_bytes());
    out.extend((paths.len() as u64).to_le_bytes());
    for path in paths { put_text(&mut out, path); }
    out
}

pub fn encode_fallback(token: u64) -> Vec<u8> {
    let mut out = RESPONSE.to_vec();
    out.extend(token.to_le_bytes()); out.extend(u64::MAX.to_le_bytes()); out
}
pub fn is_fallback(mut input: &[u8], token: u64) -> bool {
    header(&mut input, RESPONSE).is_ok() && number(&mut input).ok() == Some(token)
        && number(&mut input).ok() == Some(u64::MAX) && input.is_empty()
}

pub fn decode_result(mut input: &[u8], token: u64, multiple: bool) -> io::Result<Vec<String>> {
    header(&mut input, RESPONSE)?;
    if number(&mut input)? != token { return Err(invalid()); }
    let count = number(&mut input)? as usize;
    if count > MAX_FILES || (!multiple && count > 1) { return Err(invalid()); }
    let paths = (0..count).map(|_| text(&mut input)).collect::<io::Result<Vec<_>>>()?;
    if !input.is_empty() { return Err(invalid()); }
    Ok(paths)
}

/// Windows common dialogs accept quoted, absolute file paths separated by spaces.
pub fn native_selection(paths: &[String]) -> io::Result<String> {
    if paths.is_empty() || paths.len() > MAX_FILES { return Err(invalid()); }
    if paths.iter().any(|p| !std::path::Path::new(p).is_absolute() || p.contains(['\0', '"', '\r', '\n'])) { return Err(invalid()); }
    let value = paths.iter().map(|path| format!("\"{path}\"")).collect::<Vec<_>>().join(" ");
    if value.encode_utf16().count() >= MAX_TEXT { return Err(invalid()); }
    Ok(value)
}

pub fn matches(name: &str, patterns: &str) -> bool {
    let name: Vec<char> = name.to_lowercase().chars().collect();
    patterns.split(';').any(|pattern| {
        let pattern = pattern.trim().to_lowercase();
        if matches!(pattern.as_str(), "" | "*" | "*.*") { return true; }
        let pat: Vec<char> = pattern.chars().collect();
        let (mut n, mut p, mut star, mut retry) = (0, 0, None, 0);
        while n < name.len() {
            if p < pat.len() && (pat[p] == '?' || pat[p] == name[n]) { n += 1; p += 1; }
            else if p < pat.len() && pat[p] == '*' { star = Some(p); p += 1; retry = n; }
            else if let Some(s) = star { retry += 1; n = retry; p = s + 1; }
            else { return false; }
        }
        while p < pat.len() && pat[p] == '*' { p += 1; }
        p == pat.len()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_records_round_trip_and_reject_truncation_and_wrong_tokens() {
        let r = Request { token: 42, owner: 123, broker: 456, multiple: true, initial: r"\\nas\资料盘".into(), title: "选择文件".into(), pattern: "*.png;*.jpg".into() };
        assert_eq!(Request::decode(&r.encode()).unwrap(), r);
        for n in 0..r.encode().len() { assert!(Request::decode(&r.encode()[..n]).is_err()); }
        let paths = vec![r"C:\文件 1.txt".into(), r"\\nas\资料盘\图.png".into()];
        let bytes = encode_result(42, &paths);
        assert_eq!(decode_result(&bytes, 42, true).unwrap(), paths);
        assert!(decode_result(&bytes, 41, true).is_err());
        assert!(decode_result(&bytes, 42, false).is_err());
        assert!(decode_result(&encode_result(42, &vec![String::new(); 513]), 42, true).is_err());
        assert!(decode_result(&encode_result(42, &[]), 42, false).unwrap().is_empty());
        assert!(is_fallback(&encode_fallback(42), 42));
        assert!(!is_fallback(&encode_fallback(42), 41));
        assert!(!is_fallback(&encode_result(42, &[]), 42));
    }
    #[test]
    fn native_paths_are_quoted_and_never_accept_commands_or_relative_paths() {
        assert_eq!(native_selection(&[r"C:\a b.txt".into(), r"\\nas\共享\图.png".into()]).unwrap(), "\"C:\\a b.txt\" \"\\\\nas\\共享\\图.png\"");
        for path in ["relative.txt", "https://example.com/a", "C:\\bad\"name", "C:\\bad\nname"] { assert!(native_selection(&[path.into()]).is_err()); }
    }
    #[test]
    fn filters_handle_case_unicode_and_native_all_file_patterns() {
        assert!(matches("照片.JPG", "*.png;*.jpg"));
        assert!(!matches("照片.exe", "*.png;*.jpg"));
        assert!(matches("README", "*.*"));
        assert!(matches("文档1.txt", "文档?.txt"));
        assert!(!matches("文档12.txt", "文档?.txt"));
    }
}
