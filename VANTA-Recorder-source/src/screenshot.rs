//! Capturas de pantalla: GDI (una sola copia) -> PNG con WIC (incluido en Windows)
//! y, opcionalmente, al portapapeles.

use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;

pub struct Pixels {
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u8>, // de arriba abajo, 4 bytes por píxel
}

/// Copia un rectángulo del escritorio (coordenadas físicas).
pub fn grab(r: RECT) -> Result<Pixels, String> {
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    if w <= 0 || h <= 0 {
        return Err("Área vacía".into());
    }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = match CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(mem);
                ReleaseDC(None, screen);
                return Err(e.message().to_string());
            }
        };
        let old = SelectObject(mem, bmp.into());
        let ok = BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0));
        let len = (w * h * 4) as usize;
        let bgra = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        ok.map_err(|e| e.message().to_string())?;
        Ok(Pixels { w, h, bgra })
    }
}

pub fn save_png(p: &Pixels, path: &str) -> Result<(), String> {
    let e = |x: windows::core::Error| format!("No se pudo guardar la captura: {}", x.message());
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(e)?;
        let stream = f.CreateStream().map_err(e)?;
        stream.InitializeFromFilename(&HSTRING::from(path), 0x4000_0000 /*GENERIC_WRITE*/).map_err(e)?;
        let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).map_err(e)?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache).map_err(e)?;
        let mut frame = None;
        let mut props = None;
        enc.CreateNewFrame(&mut frame, &mut props).map_err(e)?;
        let frame = frame.ok_or("WIC")?;
        frame.Initialize(props.as_ref()).map_err(e)?;
        frame.SetSize(p.w as u32, p.h as u32).map_err(e)?;
        let mut fmt = GUID_WICPixelFormat32bppBGR;
        frame.SetPixelFormat(&mut fmt).map_err(e)?;
        frame.WritePixels(p.h as u32, (p.w * 4) as u32, &p.bgra).map_err(e)?;
        frame.Commit().map_err(e)?;
        enc.Commit().map_err(e)?;
    }
    Ok(())
}

/// Pone la imagen en el portapapeles (CF_DIB, de abajo arriba).
pub fn to_clipboard(p: &Pixels, owner: HWND) -> bool {
    unsafe {
        let hdr = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: p.w,
            biHeight: p.h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: (p.w * p.h * 4) as u32,
            ..Default::default()
        };
        let hsize = std::mem::size_of::<BITMAPINFOHEADER>();
        let total = hsize + p.bgra.len();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total) else { return false };
        let dst = GlobalLock(hmem) as *mut u8;
        if dst.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        std::ptr::copy_nonoverlapping(&hdr as *const _ as *const u8, dst, hsize);
        let row = (p.w * 4) as usize;
        for y in 0..p.h as usize {
            let src = &p.bgra[(p.h as usize - 1 - y) * row..][..row];
            std::ptr::copy_nonoverlapping(src.as_ptr(), dst.add(hsize + y * row), row);
        }
        let _ = GlobalUnlock(hmem);
        if OpenClipboard(Some(owner)).is_err() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(8 /*CF_DIB*/, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(Some(hmem));
        }
        ok
    }
}
