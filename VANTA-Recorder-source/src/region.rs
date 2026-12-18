//! Selector de área: oscurece la pantalla y deja arrastrar un rectángulo.
//! Clic sin arrastrar = monitor completo bajo el ratón. Esc / clic derecho = cancelar.

use std::cell::RefCell;

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const KEY: COLORREF = COLORREF(0x00FF00FF); // magenta = transparente

#[derive(Default)]
struct Sel {
    dragging: bool,
    a: POINT,
    b: POINT,
    done: bool,
    result: Option<RECT>,
    w: i32,
    h: i32,
    vx: i32,
    vy: i32,
}

thread_local! {
    static ST: RefCell<Sel> = RefCell::new(Sel::default());
}

fn norm(a: POINT, b: POINT) -> RECT {
    RECT { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x) + 1, bottom: a.y.max(b.y) + 1 }
}

fn pt(lp: LPARAM) -> POINT {
    POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 }
}

/// Devuelve el área elegida en coordenadas de escritorio.
pub fn select() -> Option<RECT> {
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let cls = w!("VantaSeleccion");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: hinst.into(),
            lpszClassName: cls,
            hCursor: LoadCursorW(None, IDC_CROSS).ok()?,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        ST.with(|s| *s.borrow_mut() = Sel { w: vw, h: vh, vx, vy, ..Default::default() });

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls,
            w!("Seleccionar área"),
            WS_POPUP,
            vx,
            vy,
            vw,
            vh,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .ok()?;
        let _ = SetLayeredWindowAttributes(hwnd, KEY, 115, LWA_ALPHA | LWA_COLORKEY);
        crate::gfx::exclude_from_capture(hwnd); // así la captura de área es instantánea
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));

        let mut msg = MSG::default();
        while !ST.with(|s| s.borrow().done) {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let r = ST.with(|s| s.borrow().result)?;
        Some(RECT { left: r.left + vx, top: r.top + vy, right: r.right + vx, bottom: r.bottom + vy })
    }
}

fn finish(hwnd: HWND, result: Option<RECT>) {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.result = result;
        s.done = true;
    });
    unsafe {
        let _ = ReleaseCapture();
        let _ = DestroyWindow(hwnd);
    }
}

extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_LBUTTONDOWN => {
                let p = pt(lp);
                ST.with(|s| {
                    let mut s = s.borrow_mut();
                    s.dragging = true;
                    s.a = p;
                    s.b = p;
                });
                SetCapture(hwnd);
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let p = pt(lp);
                let drag = ST.with(|s| {
                    let mut s = s.borrow_mut();
                    if s.dragging {
                        s.b = p;
                    }
                    s.dragging
                });
                if drag {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (r, vx, vy) = ST.with(|s| {
                    let mut s = s.borrow_mut();
                    s.dragging = false;
                    (norm(s.a, pt(lp)), s.vx, s.vy)
                });
                if r.right - r.left < 8 || r.bottom - r.top < 8 {
                    // clic simple: monitor completo bajo el ratón
                    let p = POINT { x: r.left + vx, y: r.top + vy };
                    let hm = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                    if GetMonitorInfoW(hm, &mut mi).as_bool() {
                        let m = mi.rcMonitor;
                        finish(hwnd, Some(RECT { left: m.left - vx, top: m.top - vy, right: m.right - vx, bottom: m.bottom - vy }));
                    } else {
                        finish(hwnd, None);
                    }
                } else {
                    finish(hwnd, Some(r));
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                finish(hwnd, None);
                LRESULT(0)
            }
            WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => {
                finish(hwnd, None);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                ST.with(|s| s.borrow_mut().done = true);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

unsafe fn paint(hwnd: HWND) {
    let (w, h, vx, vy, sel) = ST.with(|s| {
        let s = s.borrow();
        (s.w, s.h, s.vx, s.vy, s.dragging.then(|| norm(s.a, s.b)))
    });
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mem = CreateCompatibleDC(Some(hdc));
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    let old = SelectObject(mem, bmp.into());

    let black = CreateSolidBrush(COLORREF(0));
    FillRect(mem, &RECT { left: 0, top: 0, right: w, bottom: h }, black);
    let _ = DeleteObject(black.into());

    let font = CreateFontW(-22, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
    let oldf = SelectObject(mem, font.into());
    SetBkMode(mem, TRANSPARENT);
    SetTextColor(mem, COLORREF(0x00EEEEEE));

    if let Some(r) = sel {
        let red = CreateSolidBrush(COLORREF(0x0036DF15)); // verde VANTA #15DF36
        for i in 1..=3 {
            let o = RECT { left: r.left - i, top: r.top - i, right: r.right + i, bottom: r.bottom + i };
            FrameRect(mem, &o, red);
        }
        let _ = DeleteObject(red.into());
        let key = CreateSolidBrush(KEY);
        FillRect(mem, &r, key);
        let _ = DeleteObject(key.into());
        let mut txt: Vec<u16> = format!("{} × {}", (r.right - r.left) & !1, (r.bottom - r.top) & !1).encode_utf16().collect();
        let ty = if r.top > 34 { r.top - 32 } else { r.bottom + 6 };
        let mut tr = RECT { left: r.left, top: ty, right: r.left + 300, bottom: ty + 28 };
        DrawTextW(mem, &mut txt, &mut tr, DT_LEFT | DT_SINGLELINE);
    } else {
        // instrucciones en el monitor principal
        let pw = GetSystemMetrics(SM_CXSCREEN);
        let ph = GetSystemMetrics(SM_CYSCREEN);
        let mut txt: Vec<u16> = "Arrastra para elegir el área   ·   Clic = monitor completo   ·   Esc = cancelar"
            .encode_utf16()
            .collect();
        let mut tr = RECT { left: -vx, top: -vy + ph / 2 - 20, right: -vx + pw, bottom: -vy + ph / 2 + 20 };
        DrawTextW(mem, &mut txt, &mut tr, DT_CENTER | DT_SINGLELINE | DT_VCENTER);
    }

    let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
    SelectObject(mem, oldf);
    let _ = DeleteObject(font.into());
    SelectObject(mem, old);
    let _ = DeleteObject(bmp.into());
    let _ = DeleteDC(mem);
    let _ = EndPaint(hwnd, &ps);
}
