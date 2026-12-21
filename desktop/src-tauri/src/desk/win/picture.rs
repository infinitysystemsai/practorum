// The picture of one window, also of a covered one, in the real pixels of the screen. The JPEG is made by Windows itself, ported
// from win/jpeg.rs of the Windows client of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence text is in
// THIRD-PARTY-NOTICES.

use std::mem::ManuallyDrop;
use std::time::Duration;

use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{HGLOBAL, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, PROPBAG2};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_R4};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use super::rules::{is_black, only_corner, smaller};
use super::windows::{apart_once, drawn_scale, hwnd};
use crate::desk::driver::picture_width;
use crate::desk::look::Frame;

/// Drawing has no limit of its own, and a window draws itself.
const DRAW: Duration = Duration::from_secs(1);
/// Somewhat more than a window on an 8K screen. A window says itself how large it is.
const MAX_PIXELS: i64 = 36_000_000;

pub struct Shot {
    pub w: usize,
    pub h: usize,
    /// blue, green, red, unused
    pub px: Vec<[u8; 4]>,
    /// How many of its pixels one of the screen is.
    pub scale: f64,
}

/// `shown`: the window without the edge nobody sees. The error says why there is none.
pub fn shot(h: isize, shown: Frame) -> Result<Shot, &'static str> {
    let s = apart_once("picture", h, DRAW, move || draw(h, shown)).ok_or("the window did not draw itself in time")??;
    if is_black(&s.px) { Err("the window shows only black in a picture") } else { Ok(s) }
}

fn draw(h: isize, shown: Frame) -> Result<Shot, &'static str> {
    const WITH_ALL_LAYERS: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);   // what a browser draws by the graphics card too; has no name in the headers
    const NONE: &str = "Windows gave no picture of the window";
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd(h), &mut r) }.map_err(|_| NONE)?;
    let (w, hh) = (r.right.saturating_sub(r.left), r.bottom.saturating_sub(r.top));
    if w <= 0 || hh <= 0 {
        return Err(NONE);
    }
    if i64::from(w) * i64::from(hh) > MAX_PIXELS {
        return Err("the window is too large for a picture");
    }
    let px = unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, hh);
        let old = SelectObject(dc, bmp.into());
        let drawn = PrintWindow(hwnd(h), dc, WITH_ALL_LAYERS).as_bool();
        SelectObject(dc, old);
        let px = drawn.then(|| {
            let mut px = vec![[0u8; 4]; w as usize * hh as usize];
            let mut info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -hh, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            (GetDIBits(dc, bmp, 0, hh as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) == hh).then_some(px)
        });
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        px.flatten().ok_or(NONE)?
    };
    let scale = drawn_scale(h);
    let own = |n: f64| (n * scale).round().max(0.0) as usize;
    if scale != 1.0 && !(scale > 0.0 && scale < 1.0 && only_corner(&px, w as usize, own(w.into()), own(hh.into()))) {
        return Err("it is not known how Windows scales this window, so a picture would not fit its controls");
    }
    // only what is shown: so a point of the picture and the corner of the window give a point of the screen
    let cut = |from: f64, start: i32, len: f64, all: i32| {
        let a = own(from - f64::from(start)).min(all as usize);
        a..(a + own(len)).min(all as usize)
    };
    let (xs, ys) = (cut(shown[0], r.left, shown[2], w), cut(shown[1], r.top, shown[3], hh));
    let s = Shot { w: xs.len(), h: ys.len(), px: ys.flat_map(|y| &px[y * w as usize..][xs.clone()]).copied().collect(), scale };
    if s.px.is_empty() { Err(NONE) } else { Ok(s) }
}

/// A JPEG of at most `max` bytes that nobody on its way makes smaller, and how many of its pixels one of the screen is.
pub fn jpeg(s: &Shot, max: usize) -> windows::core::Result<(Vec<u8>, f64)> {
    let mut by = f64::from(picture_width(s.w as f64, s.h as f64)) / s.w as f64;
    loop {
        let j = encode(s, by)?;
        if j.len() <= max || by < 0.01 {
            return Ok((j, s.scale * by));
        }
        by *= smaller(j.len(), max);
    }
}

fn encode(s: &Shot, by: f64) -> windows::core::Result<Vec<u8>> {
    const QUALITY: f32 = 0.7;
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let all = factory.CreateBitmapFromMemory(s.w as u32, s.h as u32, &GUID_WICPixelFormat32bppBGR, s.w as u32 * 4, s.px.as_flattened())?;
        let small = factory.CreateBitmapScaler()?;
        let [w, h] = [s.w, s.h].map(|n| (n as f64 * by).round().max(1.0) as u32);
        small.Initialize(&all, w, h, WICBitmapInterpolationModeFant)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut page, mut props) = (None, None);
        encoder.CreateNewFrame(&mut page, &mut props)?;
        let page = page.ok_or_else(windows::core::Error::empty)?;
        if let Some(props) = &props {
            let bag = PROPBAG2 { pstrName: PWSTR(w!("ImageQuality").as_ptr() as *mut u16), ..Default::default() };
            let value = VARIANT { Anonymous: VARIANT_0 { Anonymous: ManuallyDrop::new(VARIANT_0_0 { vt: VT_R4, Anonymous: VARIANT_0_0_0 { fltVal: QUALITY }, ..Default::default() }) } };
            props.Write(1, &bag, &value)?;
        }
        page.Initialize(props.as_ref())?;
        page.SetSize(w, h)?;
        page.SetPixelFormat(&mut GUID_WICPixelFormat24bppBGR.clone())?;   // the one JPEG has itself
        page.WriteSource(&small, std::ptr::null())?;
        page.Commit()?;
        encoder.Commit()?;
        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME)?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let (mut out, mut n) = (vec![0u8; stat.cbSize as usize], 0);
        stream.Read(out.as_mut_ptr().cast(), out.len() as u32, Some(&mut n)).ok()?;
        out.truncate(n as usize);
        Ok(out)
    }
}
