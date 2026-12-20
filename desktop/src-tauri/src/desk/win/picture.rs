// The picture of one window, also of a covered one, in the real pixels of the screen. The JPEG is made by Windows itself, ported
// from win/jpeg.rs of the Windows client of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence text is in
// THIRD-PARTY-NOTICES.

use std::mem::ManuallyDrop;
use std::sync::{Mutex, MutexGuard};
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

use super::rules::is_black;
use super::windows::{apart, hwnd};
use crate::desk::look::Frame;

/// Drawing has no limit of its own, and a window draws itself.
const DRAW: Duration = Duration::from_secs(1);

pub struct Shot {
    pub w: usize,
    pub h: usize,
    /// blue, green, red, unused
    pub px: Vec<[u8; 4]>,
}

/// The windows that still draw a picture nobody waits for: such a one is not asked again until it is done.
static DRAWS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

fn draws() -> MutexGuard<'static, Vec<isize>> {
    DRAWS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `shown`: the window without the edge nobody sees. The error says why there is none.
pub fn shot(h: isize, shown: Frame) -> Result<Shot, &'static str> {
    const LATE: &str = "the window did not draw itself in time";
    {
        let mut d = draws();
        if d.contains(&h) {
            return Err(LATE);
        }
        d.push(h);
    }
    let s = apart(DRAW, move || {
        let s = draw(h, shown);
        draws().retain(|d| *d != h);
        s
    });
    let s = s.ok_or(LATE)?.ok_or("Windows gave no picture of the window")?;
    if is_black(&s.px) { Err("the window shows only black in a picture") } else { Ok(s) }
}

fn draw(h: isize, shown: Frame) -> Option<Shot> {
    const WITH_ALL_LAYERS: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);   // what a browser draws by the graphics card too; has no name in the headers
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(hwnd(h), &mut r).ok()?;
        let (w, hh) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || hh <= 0 {
            return None;
        }
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, hh);
        let old = SelectObject(dc, bmp.into());
        let drawn = PrintWindow(hwnd(h), dc, WITH_ALL_LAYERS).as_bool();
        SelectObject(dc, old);
        let mut px = vec![[0u8; 4]; w as usize * hh as usize];
        let mut info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -hh, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let lines = GetDIBits(dc, bmp, 0, hh as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        // only what is shown: so a point of the picture plus the window's corner is a point of the screen
        let cut = |from: f64, start: i32, len: f64, all: i32| {
            let a = (from as i32 - start).clamp(0, all) as usize;
            a..(a + len.max(0.0) as usize).min(all as usize)
        };
        let (xs, ys) = (cut(shown[0], r.left, shown[2], w), cut(shown[1], r.top, shown[3], hh));
        let s = Shot { w: xs.len(), h: ys.len(), px: ys.flat_map(|y| &px[y * w as usize..][xs.clone()]).copied().collect() };
        (drawn && lines == hh && !s.px.is_empty()).then_some(s)
    }
}

pub fn jpeg(s: &Shot) -> windows::core::Result<Vec<u8>> {
    const QUALITY: f32 = 0.7;
    let stride = (s.w * 3).next_multiple_of(4);
    let mut rows = vec![0u8; stride * s.h];
    for (row, px) in rows.chunks_mut(stride).zip(s.px.chunks(s.w)) {
        row.chunks_exact_mut(3).zip(px).for_each(|(to, p)| to.copy_from_slice(&p[..3]));
    }
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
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
        page.SetSize(s.w as u32, s.h as u32)?;
        page.SetPixelFormat(&mut GUID_WICPixelFormat24bppBGR.clone())?;   // the one JPEG has itself
        page.WritePixels(s.h as u32, stride as u32, &rows)?;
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
