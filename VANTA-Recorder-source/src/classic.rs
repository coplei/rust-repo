//! Interfaz clásica "ultraligera": una ventana Win32 normal con controles nativos.
//! No carga Direct2D ni nada extra. Se crea al abrirla y se destruye al cerrarla.

use std::collections::HashMap;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, HK_OVERLAY, HK_PAUSE, HK_RECORD, HK_SHOT};
use crate::app::{self, State};
use crate::recorder::SCALE_NAMES;
use crate::{hotkeys, overlay};

const ID_MONITOR: i32 = 101;
const ID_FULL: i32 = 102;
const ID_CUSTOM: i32 = 103;
const ID_SELECT: i32 = 104;
const ID_AREA: i32 = 105;
const ID_QUALITY: i32 = 106;
const ID_FPS: i32 = 107;
const ID_SCALE: i32 = 108;
const ID_AUDIO: i32 = 109;
const ID_CURSOR: i32 = 110;
const ID_MINIMIZE: i32 = 111;
const ID_PATH: i32 = 112;
const ID_BROWSE: i32 = 113;
const ID_RECORD: i32 = 114;
const ID_PAUSE: i32 = 115;
const ID_SHOT: i32 = 116;
const ID_OPEN: i32 = 117;
const ID_MORE: i32 = 118;
const ID_STATUS: i32 = 119;
const ID_MIC: i32 = 120;
const ID_MIC_FILTER: i32 = 121;

const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_RESETCONTENT: u32 = 0x014B;
const CB_SETCURSEL: u32 = 0x014E;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const BN_CLICKED: u32 = 0;
const CBN_SELCHANGE: u32 = 1;

const TITLE: &str = "VANTA";

struct Win {
    hwnd: HWND,
    font: HFONT,
    ctl: HashMap<i32, HWND>,
    told_tray: bool,
}

static mut WIN: *mut Win = std::ptr::null_mut();

fn win() -> Option<&'static mut Win> {
    unsafe { WIN.as_mut().filter(|w| !w.hwnd.is_invalid()) }
}

pub fn hwnd() -> Option<HWND> {
    win().map(|w| w.hwnd)
}

fn send(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe { SendMessageW(h, msg, Some(WPARAM(wp)), Some(LPARAM(lp))).0 }
}

fn set_text(h: HWND, s: &str) {
    unsafe {
        let _ = SetWindowTextW(h, &HSTRING::from(s));
    }
}

impl Win {
    fn h(&self, id: i32) -> HWND {
        self.ctl.get(&id).copied().unwrap_or_default()
    }
    fn checked(&self, id: i32) -> bool {
        send(self.h(id), BM_GETCHECK, 0, 0) == 1
    }
    fn set_check(&self, id: i32, on: bool) {
        send(self.h(id), BM_SETCHECK, on as usize, 0);
    }
    fn combo(&self, id: i32) -> usize {
        send(self.h(id), CB_GETCURSEL, 0, 0).max(0) as usize
    }
    fn enable(&self, id: i32, on: bool) {
        unsafe {
            let _ = EnableWindow(self.h(id), on);
        }
    }
}

pub fn toggle() {
    match hwnd() {
        Some(h) if unsafe { IsWindowVisible(h).as_bool() } => hide(),
        _ => show(),
    }
}

pub fn hide() {
    if let Some(h) = hwnd() {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

pub fn show() {
    overlay::close();
    if let Some(h) = hwnd() {
        unsafe {
            let _ = ShowWindow(h, SW_RESTORE);
            let _ = SetForegroundWindow(h);
        }
        return;
    }
    unsafe { create() };
}

unsafe fn create() {
    let cls = w!("VantaClasico");
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(proc_),
        hInstance: hinst.into(),
        lpszClassName: cls,
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        hIcon: app::app_icon(),
        hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as _),
        ..Default::default()
    };
    RegisterClassW(&wc);

    let dpi = GetDpiForSystem();
    let s = move |v: i32| v * dpi as i32 / 96;
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut rc = RECT { left: 0, top: 0, right: s(420), bottom: s(436) };
    let _ = AdjustWindowRectExForDpi(&mut rc, style, false, WS_EX_CONTROLPARENT, dpi);
    let Ok(hwnd) = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        cls,
        &HSTRING::from(TITLE),
        style,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        rc.right - rc.left,
        rc.bottom - rc.top,
        None,
        None,
        Some(hinst.into()),
        None,
    ) else {
        return;
    };
    let font = CreateFontW(
        -(9 * dpi as i32 / 72),
        0, 0, 0, 400, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0,
        w!("Segoe UI"),
    );
    let told = WIN.as_ref().map(|w| w.told_tray).unwrap_or(false);
    if !WIN.is_null() {
        drop(Box::from_raw(WIN));
    }
    WIN = Box::into_raw(Box::new(Win { hwnd, font, ctl: HashMap::new(), told_tray: told }));
    build(&s);
    sync();
    refresh();
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
}

unsafe fn add(class: PCWSTR, text: &str, style: u32, ex: WINDOW_EX_STYLE, r: (i32, i32, i32, i32), id: i32, s: &dyn Fn(i32) -> i32) -> HWND {
    let wn = win().unwrap();
    let h = CreateWindowExW(
        ex,
        class,
        &HSTRING::from(text),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
        s(r.0),
        s(r.1),
        s(r.2),
        s(r.3),
        Some(wn.hwnd),
        Some(HMENU(id as _)),
        None,
        None,
    )
    .unwrap_or_default();
    send(h, WM_SETFONT, wn.font.0 as usize, 1);
    if id != 0 {
        wn.ctl.insert(id, h);
    }
    h
}

unsafe fn build(s: &dyn Fn(i32) -> i32) {
    let none = WINDOW_EX_STYLE(0);
    let tab = WS_TABSTOP.0;
    let (btn, stat, cmb) = (w!("BUTTON"), w!("STATIC"), w!("COMBOBOX"));

    add(stat, "Monitor:", 0, none, (14, 18, 80, 20), 0, s);
    add(cmb, "", tab | WS_VSCROLL.0 | 3, none, (100, 14, 306, 200), ID_MONITOR, s);
    add(stat, "Qué grabar:", 0, none, (14, 52, 84, 20), 0, s);
    add(btn, "Pantalla completa", tab | WS_GROUP.0 | 9, none, (100, 48, 150, 22), ID_FULL, s);
    add(btn, "Área personalizada", 9, none, (100, 72, 150, 22), ID_CUSTOM, s);
    add(btn, "Seleccionar área…", tab | WS_GROUP.0, none, (256, 58, 150, 30), ID_SELECT, s);
    add(stat, "", 0x4000, none, (100, 98, 306, 20), ID_AREA, s);

    add(stat, "Calidad:", 0, none, (14, 132, 80, 20), 0, s);
    let q = add(cmb, "", tab | WS_GROUP.0 | 3, none, (100, 128, 150, 200), ID_QUALITY, s);
    add(stat, "FPS:", 0, none, (268, 132, 36, 20), 0, s);
    let f = add(cmb, "", tab | 3, none, (306, 128, 100, 200), ID_FPS, s);
    add(stat, "Resolución:", 0, none, (14, 166, 84, 20), 0, s);
    let sc = add(cmb, "", tab | 3, none, (100, 162, 150, 200), ID_SCALE, s);

    add(btn, "Sonido del sistema", tab | 3, none, (14, 198, 200, 22), ID_AUDIO, s);
    add(btn, "Mostrar el cursor", tab | 3, none, (226, 198, 180, 22), ID_CURSOR, s);
    add(btn, "Micrófono (tu voz)", tab | 3, none, (14, 222, 200, 22), ID_MIC, s);
    add(btn, "Filtro de ruido", tab | 3, none, (226, 222, 180, 22), ID_MIC_FILTER, s);
    add(btn, "Minimizar esta ventana al empezar a grabar", tab | 3, none, (14, 246, 392, 22), ID_MINIMIZE, s);

    add(stat, "Guardar en:", 0, none, (14, 284, 80, 20), 0, s);
    add(w!("EDIT"), "", tab | 0x80 | 0x800, WS_EX_CLIENTEDGE, (100, 280, 262, 24), ID_PATH, s);
    add(btn, "…", tab, none, (368, 280, 38, 24), ID_BROWSE, s);

    add(btn, "●  Grabar", tab | 1, none, (14, 316, 150, 36), ID_RECORD, s);
    add(btn, "Pausa", tab, none, (172, 316, 110, 36), ID_PAUSE, s);
    add(btn, "Captura", tab, none, (290, 316, 116, 36), ID_SHOT, s);
    add(btn, "Abrir carpeta", tab, none, (14, 358, 150, 30), ID_OPEN, s);
    add(btn, "Atajos de teclado y más ajustes…", tab, none, (172, 358, 234, 30), ID_MORE, s);
    add(stat, "", 0x4000, none, (14, 400, 392, 22), ID_STATUS, s);

    for name in config::QUALITY_NAMES {
        send(q, CB_ADDSTRING, 0, HSTRING::from(name).as_ptr() as isize);
    }
    for v in config::FPS {
        send(f, CB_ADDSTRING, 0, HSTRING::from(format!("{v} fps")).as_ptr() as isize);
    }
    for (i, name) in SCALE_NAMES.iter().enumerate() {
        let label = if i == 0 { "Auto (recomendada)".to_string() } else { name.to_string() };
        send(sc, CB_ADDSTRING, 0, HSTRING::from(label).as_ptr() as isize);
    }
}

/// Copia la configuración actual a los controles.
pub fn sync() {
    let Some(wn) = win() else { return };
    let c = app::core();
    let mon = wn.h(ID_MONITOR);
    send(mon, CB_RESETCONTENT, 0, 0);
    for m in &c.monitors {
        send(mon, CB_ADDSTRING, 0, HSTRING::from(m.label.as_str()).as_ptr() as isize);
    }
    send(mon, CB_SETCURSEL, c.cfg.monitor, 0);
    send(wn.h(ID_QUALITY), CB_SETCURSEL, c.cfg.quality, 0);
    send(wn.h(ID_FPS), CB_SETCURSEL, c.cfg.fps_idx, 0);
    send(wn.h(ID_SCALE), CB_SETCURSEL, c.cfg.scale, 0);
    wn.set_check(ID_FULL, !c.cfg.custom);
    wn.set_check(ID_CUSTOM, c.cfg.custom);
    wn.set_check(ID_AUDIO, c.cfg.audio);
    wn.set_check(ID_MIC, c.cfg.mic);
    wn.set_check(ID_MIC_FILTER, c.cfg.mic_filter);
    wn.set_check(ID_CURSOR, c.cfg.cursor);
    wn.set_check(ID_MINIMIZE, c.cfg.minimize);
    set_text(wn.h(ID_PATH), &c.cfg.out_dir);
    set_text(wn.h(ID_AREA), &app::area_description());
}

/// Actualiza botones y estado según la grabación.
pub fn refresh() {
    let Some(wn) = win() else { return };
    let c = app::core();
    let idle = c.state == State::Idle;
    for id in [ID_MONITOR, ID_FULL, ID_CUSTOM, ID_SELECT, ID_QUALITY, ID_FPS, ID_SCALE, ID_AUDIO, ID_MIC, ID_CURSOR, ID_MINIMIZE, ID_BROWSE] {
        wn.enable(id, idle);
    }
    wn.enable(ID_MIC_FILTER, idle && c.cfg.mic);
    wn.enable(ID_RECORD, c.state != State::Saving);
    wn.enable(ID_PAUSE, c.state == State::Recording);
    set_text(wn.h(ID_RECORD), if idle { "●  Grabar" } else { "■  Detener" });
    set_text(wn.h(ID_PAUSE), if app::is_paused() { "▶  Reanudar" } else { "❚❚  Pausa" });
    tick();
}

pub fn tick() {
    let Some(wn) = win() else { return };
    let c = app::core();
    let hk = |i: usize| hotkeys::name(c.cfg.hotkeys[i]);
    let (status, title) = match c.state {
        State::Idle => (
            if c.status.is_empty() {
                format!("Listo.  {} grabar · {} pausa · {} captura", hk(HK_RECORD), hk(HK_PAUSE), hk(HK_SHOT))
            } else {
                c.status.clone()
            },
            TITLE.to_string(),
        ),
        State::Saving => ("Guardando el archivo…".into(), TITLE.to_string()),
        State::Recording if app::is_paused() => (
            format!("❚❚  En pausa — {}   ({} reanudar)", app::elapsed(), hk(HK_PAUSE)),
            format!("❚❚ {} — {TITLE}", app::elapsed()),
        ),
        State::Recording => (
            format!("●  Grabando — {}   ({} detener)", app::elapsed(), hk(HK_RECORD)),
            format!("● {} — {TITLE}", app::elapsed()),
        ),
    };
    set_text(wn.h(ID_STATUS), &status);
    set_text(wn.hwnd, &title);
}

pub fn on_record_start() {
    let Some(wn) = win() else { return };
    if app::core().cfg.minimize {
        unsafe {
            let _ = ShowWindow(wn.hwnd, SW_MINIMIZE);
        }
    }
}

unsafe fn on_command(id: i32, code: u32) {
    let Some(wn) = win() else { return };
    let c = app::core();
    match (id, code) {
        (ID_RECORD, BN_CLICKED) => app::toggle_record(),
        (ID_PAUSE, BN_CLICKED) => app::toggle_pause(),
        (ID_SHOT, BN_CLICKED) => {
            let _ = ShowWindow(wn.hwnd, SW_MINIMIZE);
            app::screenshot(false);
        }
        (ID_SELECT, BN_CLICKED) | (ID_CUSTOM, BN_CLICKED) if id == ID_SELECT || c.cfg.region.is_none() => {
            let _ = ShowWindow(wn.hwnd, SW_HIDE);
            app::pick_area();
            let _ = ShowWindow(wn.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(wn.hwnd);
            sync();
        }
        (ID_CUSTOM, BN_CLICKED) => {
            c.cfg.custom = true;
            sync();
        }
        (ID_FULL, BN_CLICKED) => {
            c.cfg.custom = false;
            sync();
        }
        (ID_MONITOR, CBN_SELCHANGE) => {
            c.cfg.monitor = wn.combo(ID_MONITOR);
            c.cfg.custom = false;
            sync();
        }
        (ID_QUALITY, CBN_SELCHANGE) => c.cfg.quality = wn.combo(ID_QUALITY),
        (ID_FPS, CBN_SELCHANGE) => c.cfg.fps_idx = wn.combo(ID_FPS),
        (ID_SCALE, CBN_SELCHANGE) => c.cfg.scale = wn.combo(ID_SCALE),
        (ID_AUDIO, BN_CLICKED) => c.cfg.audio = wn.checked(ID_AUDIO),
        (ID_MIC, BN_CLICKED) => {
            c.cfg.mic = wn.checked(ID_MIC);
            wn.enable(ID_MIC_FILTER, c.cfg.mic);
        }
        (ID_MIC_FILTER, BN_CLICKED) => c.cfg.mic_filter = wn.checked(ID_MIC_FILTER),
        (ID_CURSOR, BN_CLICKED) => c.cfg.cursor = wn.checked(ID_CURSOR),
        (ID_MINIMIZE, BN_CLICKED) => c.cfg.minimize = wn.checked(ID_MINIMIZE),
        (ID_BROWSE, BN_CLICKED) => {
            if let Some(d) = app::pick_folder(wn.hwnd) {
                c.cfg.out_dir = d;
                sync();
            }
        }
        (ID_OPEN, BN_CLICKED) => app::open_folder(),
        (ID_MORE, BN_CLICKED) => overlay::open(true),
        _ => return,
    }
    c.cfg.save();
}

extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND => {
                on_command((wp.0 & 0xFFFF) as i32, ((wp.0 >> 16) & 0xFFFF) as u32);
                LRESULT(0)
            }
            WM_CLOSE => {
                // la app sigue en la bandeja para los atajos
                if let Some(wn) = win() {
                    if !wn.told_tray {
                        wn.told_tray = true;
                        let k = hotkeys::name(app::core().cfg.hotkeys[HK_OVERLAY]);
                        app::notify(&format!("Sigue activo en la bandeja · {k} para abrir"), '\u{E946}');
                    }
                }
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                if let Some(wn) = win() {
                    let _ = DeleteObject(wn.font.into());
                    wn.hwnd = HWND::default();
                    wn.ctl.clear();
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
