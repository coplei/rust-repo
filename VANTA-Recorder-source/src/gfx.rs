//! Dibujo con Direct2D + DirectWrite sobre ventanas "layered" (transparencia por píxel).
//! Solo se redibuja cuando algo cambia (ratón, estado), nunca en bucle.

use std::collections::HashMap;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Gfx {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    formats: HashMap<(u32, u32, u8, bool), IDWriteTextFormat>,
}

static mut GFX: *mut Gfx = std::ptr::null_mut();

/// Fábricas de Direct2D/DirectWrite (se crean la primera vez que se necesitan).
pub fn gfx() -> &'static mut Gfx {
    unsafe {
        if GFX.is_null() {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).expect("Direct2D");
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).expect("DirectWrite");
            GFX = Box::into_raw(Box::new(Gfx { d2d, dw, formats: HashMap::new() }));
        }
        &mut *GFX
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> R {
        R { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> R {
        R::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

fn color(c: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 16) & 0xFF) as f32 / 255.0,
        g: ((c >> 8) & 0xFF) as f32 / 255.0,
        b: (c & 0xFF) as f32 / 255.0,
        a: ((c >> 24) & 0xFF) as f32 / 255.0,
    }
}

pub struct Painter<'a> {
    rt: &'a ID2D1DCRenderTarget,
    /// Un solo pincel por superficie: se cambia de color en vez de crear uno por figura.
    solid: &'a ID2D1SolidColorBrush,
    bitmaps: std::cell::RefCell<&'a mut HashMap<isize, ID2D1Bitmap>>,
}

impl Painter<'_> {
    fn brush(&self, c: u32) -> Option<&ID2D1SolidColorBrush> {
        unsafe { self.solid.SetColor(&color(c)) };
        Some(self.solid)
    }

    /// Dibuja un icono (HICON, a todo color y con transparencia) escalado al rectángulo.
    pub fn image(&self, icon: HICON, r: R) {
        let mut cache = self.bitmaps.borrow_mut();
        let key = icon.0 as isize;
        if !cache.contains_key(&key) {
            match bitmap_from_icon(self.rt, icon) {
                Some(b) => {
                    cache.insert(key, b);
                }
                None => return,
            }
        }
        unsafe {
            self.rt.DrawBitmap(&cache[&key], Some(&r.d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    }
    pub fn fill_rr(&self, r: R, rad: f32, c: u32) {
        if let Some(b) = self.brush(c) {
            unsafe {
                self.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: rad, radiusY: rad }, b);
            }
        }
    }
    pub fn stroke_rr(&self, r: R, rad: f32, c: u32, width: f32) {
        if let Some(b) = self.brush(c) {
            let r = r.inset(width / 2.0);
            unsafe {
                self.rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: rad, radiusY: rad }, b, width, None);
            }
        }
    }
    pub fn circle(&self, x: f32, y: f32, rad: f32, c: u32) {
        if let Some(b) = self.brush(c) {
            unsafe {
                self.rt.FillEllipse(&D2D1_ELLIPSE { point: windows_numerics::Vector2 { X: x, Y: y }, radiusX: rad, radiusY: rad }, b);
            }
        }
    }
    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, c: u32, width: f32) {
        if let Some(b) = self.brush(c) {
            unsafe {
                self.rt.DrawLine(windows_numerics::Vector2 { X: x1, Y: y1 }, windows_numerics::Vector2 { X: x2, Y: y2 }, b, width, None);
            }
        }
    }
    /// Texto en una línea, centrado verticalmente, con "…" si no cabe.
    pub fn text(&self, s: &str, r: R, size: f32, weight: u32, c: u32, align: Align) {
        self.draw_str(s, r, size, weight, c, align, false);
    }
    /// Icono de la fuente Segoe MDL2 Assets (incluida en Windows 10/11).
    pub fn icon(&self, glyph: char, r: R, size: f32, c: u32) {
        self.draw_str(&glyph.to_string(), r, size, 400, c, Align::Center, true);
    }
    #[allow(clippy::too_many_arguments)]
    fn draw_str(&self, s: &str, r: R, size: f32, weight: u32, c: u32, align: Align, icon: bool) {
        let Some(fmt) = format(size, weight, align, icon) else { return };
        let Some(b) = self.brush(c) else { return };
        let text: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.rt.DrawText(
                &text,
                &fmt,
                &r.d2d(),
                b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

/// HICON -> bitmap de Direct2D (vía WIC, con alfa premultiplicado).
fn bitmap_from_icon(rt: &ID2D1DCRenderTarget, icon: HICON) -> Option<ID2D1Bitmap> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let src = wic.CreateBitmapFromHICON(icon).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)
            .ok()?;
        rt.CreateBitmapFromWicBitmap(&conv, None).ok()
    }
}

fn format(size: f32, weight: u32, align: Align, icon: bool) -> Option<IDWriteTextFormat> {
    let g = gfx();
    let key = ((size * 10.0) as u32, weight, align as u8, icon);
    if let Some(f) = g.formats.get(&key) {
        return Some(f.clone());
    }
    unsafe {
        let family = if icon { w!("Segoe MDL2 Assets") } else { w!("Segoe UI") };
        let f = g
            .dw
            .CreateTextFormat(family, None, DWRITE_FONT_WEIGHT(weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("es-es"))
            .ok()?;
        let _ = f.SetTextAlignment(match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        });
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        if let Ok(sign) = g.dw.CreateEllipsisTrimmingSign(&f) {
            let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = f.SetTrimming(&t, &sign);
        }
        g.formats.insert(key, f.clone());
        Some(f)
    }
}

/// Superficie de una ventana layered: bitmap en memoria + render target de Direct2D.
pub struct Surface {
    pub hwnd: HWND,
    pub w: i32, // píxeles
    pub h: i32,
    pub scale: f32,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    rt: Option<ID2D1DCRenderTarget>,
    solid: Option<ID2D1SolidColorBrush>,
    bitmaps: HashMap<isize, ID2D1Bitmap>,
}

impl Surface {
    pub fn new(hwnd: HWND) -> Surface {
        Surface {
            hwnd,
            w: 0,
            h: 0,
            scale: 1.0,
            mem: HDC::default(),
            bmp: HBITMAP::default(),
            old: HGDIOBJ::default(),
            rt: None,
            solid: None,
            bitmaps: HashMap::new(),
        }
    }

    /// Libera la memoria del bitmap (cuando la ventana se oculta).
    pub fn release(&mut self) {
        unsafe {
            if !self.mem.is_invalid() {
                SelectObject(self.mem, self.old);
                let _ = DeleteObject(self.bmp.into());
                let _ = DeleteDC(self.mem);
            }
        }
        self.mem = HDC::default();
        self.bmp = HBITMAP::default();
        self.bitmaps.clear();
        self.solid = None;
        self.rt = None;
        self.w = 0;
        self.h = 0;
    }

    fn ensure(&mut self, w: i32, h: i32, scale: f32) -> bool {
        if self.rt.is_some() && self.w == w && self.h == h && self.scale == scale {
            return true;
        }
        self.release();
        unsafe {
            let screen = GetDC(None);
            self.mem = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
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
            let Ok(bmp) = CreateDIBSection(Some(self.mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                return false;
            };
            self.bmp = bmp;
            self.old = SelectObject(self.mem, bmp.into());
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                // por software: paneles pequeños, así no se carga el driver de la GPU en la app
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let Ok(rt) = gfx().d2d.CreateDCRenderTarget(&props) else { return false };
            let rc = RECT { left: 0, top: 0, right: w, bottom: h };
            if rt.BindDC(self.mem, &rc).is_err() {
                return false;
            }
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let Ok(solid) = rt.CreateSolidColorBrush(&color(0xFFFFFFFF), None) else { return false };
            self.solid = Some(solid);
            self.rt = Some(rt);
        }
        self.w = w;
        self.h = h;
        self.scale = scale;
        true
    }

    /// Dibuja (en DIPs) y muestra la ventana en (x, y) de pantalla, tamaño en DIPs.
    pub fn paint(&mut self, x: i32, y: i32, wd: f32, hd: f32, scale: f32, f: impl FnOnce(&Painter)) {
        let t0 = perf().then(std::time::Instant::now);
        let w = (wd * scale).ceil() as i32;
        let h = (hd * scale).ceil() as i32;
        if !self.ensure(w, h, scale) {
            return;
        }
        let rt = self.rt.clone().unwrap();
        let solid = self.solid.clone().unwrap();
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            f(&Painter { rt: &rt, solid: &solid, bitmaps: std::cell::RefCell::new(&mut self.bitmaps) });
            if rt.EndDraw(None, None).is_err() {
                // dispositivo perdido: se recrea en el próximo dibujo
                self.release();
                return;
            }
            let screen = GetDC(None);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                Some(screen),
                Some(&POINT { x, y }),
                Some(&SIZE { cx: w, cy: h }),
                Some(self.mem),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ReleaseDC(None, screen);
        }
        if let Some(t0) = t0 {
            perf_log(&format!("dibujo {}x{} px: {:.2} ms", w, h, t0.elapsed().as_secs_f64() * 1000.0));
        }
    }
}

// ---------------------------------------------------------------- medición (VANTA_PERF=1)

static PERF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Registro de tiempos para medir la interfaz (solo si existe la variable VANTA_PERF).
pub fn perf() -> bool {
    *PERF.get_or_init(|| std::env::var("VANTA_PERF").is_ok())
}

pub fn perf_log(msg: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("vanta_perf.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{msg}");
    }
}

// ---------------------------------------------------------------- utilidades de ventana

static mut EXCLUSION_OK: bool = true;

/// Excluye la ventana de las grabaciones y capturas (Windows 10 2004 o posterior).
pub fn exclude_from_capture(hwnd: HWND) {
    if std::env::var("VANTA_VISIBLE_EN_CAPTURAS").is_ok() {
        unsafe { EXCLUSION_OK = false };
        return; // solo para pruebas
    }
    unsafe {
        if SetWindowDisplayAffinity(hwnd, WINDOW_DISPLAY_AFFINITY(0x11)).is_err() {
            EXCLUSION_OK = false; // Windows antiguo: las capturas esperan a que se oculten
        }
    }
}

/// ¿Las ventanas propias quedan fuera de las capturas?
pub fn capture_exclusion_works() -> bool {
    unsafe { EXCLUSION_OK }
}

/// Espera al siguiente fotograma del compositor (~16 ms), para que un cambio ya se vea.
pub fn wait_frame() {
    unsafe {
        let _ = windows::Win32::Graphics::Dwm::DwmFlush();
    }
}

/// Rectángulo y escala del monitor bajo el ratón.
pub fn monitor_under_cursor() -> (RECT, f32) {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        monitor_at(p)
    }
}

pub fn monitor_at(p: POINT) -> (RECT, f32) {
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    unsafe {
        let hm = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hm, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcMonitor, dx as f32 / 96.0)
    }
}

/// Registra una clase de ventana sencilla (ignora si ya existe).
pub fn register_class(name: PCWSTR, proc_: WNDPROC, cursor: PCWSTR) {
    unsafe {
        let hinst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: proc_,
            hInstance: hinst.into(),
            lpszClassName: name,
            hCursor: LoadCursorW(None, cursor).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    }
}