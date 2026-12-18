//! Indicador "● REC 00:00:12" en la esquina y avisos breves ("Captura guardada").
//! Ventana que deja pasar los clics, no roba el foco y no sale en las grabaciones.
//! Solo se redibuja una vez por segundo mientras se graba.

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{self, State};
use crate::gfx::{self, Align, Surface, R};

const TIMER_TOAST: usize = 1;

struct Ind {
    hwnd: HWND,
    surf: Surface,
    toast: Option<(String, char)>,
    shown: bool,
}

static mut IND: *mut Ind = std::ptr::null_mut();

fn ind() -> &'static mut Ind {
    unsafe {
        if IND.is_null() {
            let cls = w!("VantaIndicador");
            gfx::register_class(cls, Some(proc_), IDC_ARROW);
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                cls,
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .unwrap_or_default();
            gfx::exclude_from_capture(hwnd);
            IND = Box::into_raw(Box::new(Ind { hwnd, surf: Surface::new(hwnd), toast: None, shown: false }));
        }
        &mut *IND
    }
}

pub fn toast(text: &str, icon: char) {
    let i = ind();
    i.toast = Some((text.to_string(), icon));
    unsafe {
        SetTimer(Some(i.hwnd), TIMER_TOAST, 3000, None);
    }
    update();
}

/// Redibuja (o esconde) según el estado actual.
pub fn update() {
    let c = app::core();
    let recording = c.state != State::Idle && c.cfg.indicator;
    // sin nada que mostrar: no se crea nada (cero memoria)
    unsafe {
        if IND.is_null() && !recording {
            return;
        }
    }
    let i = ind();
    if i.toast.is_none() && !recording {
        if i.shown {
            unsafe {
                let _ = ShowWindow(i.hwnd, SW_HIDE);
            }
            i.surf.release();
            i.shown = false;
        }
        return;
    }

    // monitor: el que se graba, o el del ratón para los avisos
    let (mon, scale) = match (&c.rec, recording) {
        (Some(r), true) => gfx::monitor_at(POINT { x: (r.region.left + r.region.right) / 2, y: (r.region.top + r.region.bottom) / 2 }),
        _ => gfx::monitor_under_cursor(),
    };

    let (text, icon, kind) = match &i.toast {
        Some((t, ic)) => (t.clone(), *ic, 0),
        None => {
            let paused = app::is_paused();
            let t = match c.state {
                State::Saving => "Guardando…".to_string(),
                _ if paused => format!("PAUSA  {}", app::elapsed()),
                _ => format!("REC  {}", app::elapsed()),
            };
            (t, if paused { '\u{E769}' } else { ' ' }, if paused { 2 } else { 1 })
        }
    };
    let chars = text.chars().count() as f32;
    let (wd, hd) = if kind == 0 { ((chars * 7.4 + 64.0).clamp(200.0, 560.0), 44.0) } else { (chars * 8.2 + 46.0, 34.0) };
    let margin = 18.0 * scale;
    let x = mon.right - (wd * scale) as i32 - margin as i32;
    let y = mon.top + margin as i32;

    i.surf.paint(x, y, wd, hd, scale, |p| {
        let r = R::new(0.0, 0.0, wd, hd);
        p.fill_rr(r, hd / 2.0, 0xEB000200); // fondo VANTA
        p.stroke_rr(r, hd / 2.0, if kind == 0 { 0x8003A22F } else { 0x804B4D50 }, 1.0);
        match kind {
            0 => {
                p.circle(22.0, hd / 2.0, 13.0, 0x3315DF36);
                p.icon(icon, R::new(9.0, 0.0, 26.0, hd), 13.0, 0xFF64FA4A);
                p.text(&text, R::new(44.0, 0.0, wd - 58.0, hd), 13.0, 500, 0xFFEEEEEE, Align::Left);
            }
            1 => {
                p.circle(19.0, hd / 2.0, 6.0, 0xFFFF3B3B); // el punto rojo de REC se mantiene (convención universal)
                p.text(&text, R::new(32.0, 0.0, wd - 40.0, hd), 13.5, 600, 0xFFEEEEEE, Align::Left);
            }
            _ => {
                p.icon(icon, R::new(8.0, 0.0, 22.0, hd), 11.0, 0xFFFFC857);
                p.text(&text, R::new(32.0, 0.0, wd - 40.0, hd), 13.5, 600, 0xFFFFC857, Align::Left);
            }
        }
    });
    if !i.shown {
        unsafe {
            let _ = ShowWindow(i.hwnd, SW_SHOWNOACTIVATE);
        }
        i.shown = true;
    }
}

extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER if wp.0 == TIMER_TOAST => {
                let _ = KillTimer(Some(hwnd), TIMER_TOAST);
                if !IND.is_null() {
                    ind().toast = None;
                    update();
                }
                LRESULT(0)
            }
            WM_NCHITTEST => LRESULT(-1), // HTTRANSPARENT
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
