//! Render a local before/after contact sheet without running or replacing a bar.
#![allow(unsafe_op_in_unsafe_fn)]
#[path = "../src/icons.rs"] mod icons;
use std::{mem::{size_of,zeroed},ptr::null_mut,io::Write};
use windows_sys::Win32::{Graphics::Gdi::*,UI::WindowsAndMessaging::*};
unsafe fn extent(icon:HICON)->Option<(usize,usize)> {
    let mut ii:ICONINFO=zeroed();if GetIconInfo(icon,&mut ii)==0{return None;}
    let mut bm:BITMAP=zeroed();GetObjectW(ii.hbmColor,size_of::<BITMAP>() as i32,&mut bm as *mut _ as _);
    let (w,h)=(bm.bmWidth,bm.bmHeight.abs());let mut info:BITMAPINFO=zeroed();
    info.bmiHeader=BITMAPINFOHEADER{biSize:size_of::<BITMAPINFOHEADER>() as _,biWidth:w,biHeight:-h,biPlanes:1,biBitCount:32,..zeroed()};
    let mut p=vec![0u8;(w*h*4) as usize];let dc=GetDC(null_mut());GetDIBits(dc,ii.hbmColor,0,h as _,p.as_mut_ptr() as _,&mut info,DIB_RGB_COLORS);ReleaseDC(null_mut(),dc);
    for b in [ii.hbmColor,ii.hbmMask]{if !b.is_null(){DeleteObject(b);}}
    let (mut x0,mut y0,mut x1,mut y1)=(w,h,0,0);
    for y in 0..h{for x in 0..w{if p[((y*w+x)*4+3) as usize]>=16{x0=x0.min(x);y0=y0.min(y);x1=x1.max(x+1);y1=y1.max(y+1);}}}
    (x1>x0&&y1>y0).then_some(((x1-x0) as usize,(y1-y0) as usize))
}
fn main(){unsafe{
    let _=windows::Win32::System::Com::CoInitializeEx(None,windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    let args:Vec<_>=std::env::args().skip(1).collect();assert!(args.len()>=3&&args.len()%2==1,"output.bmp label path ...");
    let (width,height)=(100+(args.len() as i32/2)*85,120);let dc=CreateCompatibleDC(null_mut());let mut info:BITMAPINFO=zeroed();
    info.bmiHeader=BITMAPINFOHEADER{biSize:size_of::<BITMAPINFOHEADER>() as _,biWidth:width,biHeight:-height,biPlanes:1,biBitCount:32,..zeroed()};
    let mut bits=null_mut();let bitmap=CreateDIBSection(null_mut(),&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);assert!(!bitmap.is_null());
    let old=SelectObject(dc,bitmap);let data=std::slice::from_raw_parts_mut(bits as *mut u8,(width*height*4) as usize);for p in data.chunks_exact_mut(4){p.copy_from_slice(&[245,249,250,255]);}
    SetBkMode(dc,TRANSPARENT as _);SetTextColor(dc,0x303030);
    let label=|text:&str,x:i32,y:i32|{let w:Vec<_>=text.encode_utf16().collect();TextOutW(dc,x,y,w.as_ptr(),w.len() as _);};
    label("Before",8,37);label("After",8,87);
    let mut report=String::new();
    for (i,pair) in args[1..].chunks_exact(2).enumerate(){let x=100+i as i32*85;label(&pair[0],x,7);
        let a=icons::source(&pair[1],24);let b=icons::load(&pair[1],24);
        report+=&format!("{}: {:?} -> {:?}\n",pair[0],extent(a),extent(b));
        if !a.is_null(){DrawIconEx(dc,x+18,33,a,24,24,0,null_mut(),DI_NORMAL);DestroyIcon(a);}
        if !b.is_null(){icons::draw(dc,x+30,95,b,24,38);DestroyIcon(b);}
    }
    GdiFlush();let mut file=std::fs::File::create(&args[0]).unwrap();let bytes=(width*height*4) as u32;
    file.write_all(b"BM").unwrap();file.write_all(&(54+bytes).to_le_bytes()).unwrap();file.write_all(&[0;4]).unwrap();file.write_all(&54u32.to_le_bytes()).unwrap();
    file.write_all(std::slice::from_raw_parts(&info.bmiHeader as *const _ as *const u8,40)).unwrap();file.write_all(data).unwrap();
    std::fs::write(std::path::Path::new(&args[0]).with_extension("txt"),&report).unwrap();print!("{report}");
    SelectObject(dc,old);DeleteObject(bitmap);DeleteDC(dc);icons::clear_metrics();
}}
