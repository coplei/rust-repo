//! Overlay estilo "barra de juego": se abre con un atajo (Alt+Z por defecto) encima de todo,
//! oscurece la pantalla y muestra un panel con grabar, pausa, capturas, área, calidad y ajustes.
//! No sale en las grabaciones ni en las capturas. Solo se redibuja al mover el ratón o
//! cambiar algo; cerrado no consume nada (se libera su memoria de dibujo).

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, Hotkey, HK_COUNT, HK_NAMES};
use crate::app::{self, State};
use crate::gfx::{self, Align, Painter, Surface, R};
use crate::recorder::SCALE_NAMES;
use crate::{classic, hotkeys};

// paleta oficial de VANTA (0xAARRGGBB)
const BG: u32 = 0xF7000200; // Background #000200
const SURFACE: u32 = 0xFF171A1D; // Surface #171A1D
const SURFACE_HOVER: u32 = 0xFF22262A;
const GRAPHITE: u32 = 0xFF4B4D50; // Graphite #4B4D50
const BORDER: u32 = 0x664B4D50;
const TILE: u32 = SURFACE;
const TILE_HOVER: u32 = SURFACE_HOVER;
const CHIP: u32 = SURFACE;
const CHIP_HOVER: u32 = SURFACE_HOVER;
const TXT: u32 = 0xFFEEEEEE; // Primary Text #EEEEEE
const SUB: u32 = 0xFFA1A1A1; // Secondary Text #A1A1A1
const ACC: u32 = 0xFF15DF36; // Primary Green #15DF36
const NEON: u32 = 0xFF64FA4A; // Neon Green #64FA4A
const DEEP: u32 = 0xFF03A22F; // Deep Green #03A22F
const ON_ACC: u32 = 0xFF000200; // texto sobre verde
const ACC_SOFT: u32 = 0x2615DF36;
const WARN: u32 = 0xFFFFB547; // avisos (atajo ocupado)
const DANGER: u32 = 0xFFC42B3B; // botón cerrar al pasar el ratón

const PW: f32 = 780.0; // ancho del panel en DIPs
const PAD: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Close,
    Settings,
    Back,
    Record,
    Pause,
    Shot,
    ShotArea,
    Folder,
    Monitor(usize),
    Custom,
    PickArea,
    Quality(usize),
    Fps(usize),
    Scale(usize),
    Audio,
    Mic,
    MicFilter,
    Cursor,
    Hotkey(usize),
    Autostart,
    Indicator,
    Clipboard,
    ChangeDir,
    Classic(bool),
    Exit,
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Home,
    Settings,
}

struct Ov {
    dim: HWND,
    panel: HWND,
    surf: Surface,
    view: View,
    hits: Vec<(R, Act)>,
    hover: Option<Act>,
    press: Option<Act>,
    capturing: Option<usize>,
    mon: RECT,
    scale: f32,
    open: bool,
    modal: bool,
    tracking: bool,
    note: Option<String>,
    autostart: bool,
}

static mut OV: *mut Ov = std::ptr::null_mut();

fn ov() -> &'static mut Ov {
    unsafe {
        if OV.is_null() {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let dim_cls = w!("VantaFondo");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(dim_proc),
                hInstance: hinst.into(),
                lpszClassName: dim_cls,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: CreateSolidBrush(COLORREF(0x00000000)),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let dim = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                dim_cls,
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
            let _ = SetLayeredWindowAttributes(dim, COLORREF(0), 150, LWA_ALPHA);

            let cls = w!("VantaOverlay");
            gfx::register_class(cls, Some(panel_proc), IDC_ARROW);
            let panel = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                cls,
                w!("VANTA"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(dim), // por encima del fondo
                None,
                Some(hinst.into()),
                None,
            )
            .unwrap_or_default();
            gfx::exclude_from_capture(dim);
            gfx::exclude_from_capture(panel);
            OV = Box::into_raw(Box::new(Ov {
                dim,
                panel,
                surf: Surface::new(panel),
                view: View::Home,
                hits: Vec::new(),
                hover: None,
                press: None,
                capturing: None,
                mon: RECT::default(),
                scale: 1.0,
                open: false,
                modal: false,
                tracking: false,
                note: None,
                autostart: false,
            }));
        }
        &mut *OV
    }
}

pub fn is_open() -> bool {
    unsafe { !OV.is_null() && ov().open }
}

pub fn toggle() {
    if is_open() {
        close();
    } else {
        open(false);
    }
}

/// Abre el overlay en el monitor del ratón (`settings` = directamente en Ajustes).
pub fn open(settings: bool) {
    classic::hide();
    let o = ov();
    let (mon, scale) = gfx::monitor_under_cursor();
    o.mon = mon;
    o.scale = scale;
    o.view = if settings { View::Settings } else { View::Home };
    o.hover = None;
    o.note = app::hotkey_warning();
    o.autostart = app::is_autostart();
    unsafe {
        let _ = SetWindowPos(
            o.dim,
            Some(HWND_TOPMOST),
            mon.left,
            mon.top,
            mon.right - mon.left,
            mon.bottom - mon.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    o.open = true;
    render();
    unsafe {
        let _ = ShowWindow(o.panel, SW_SHOW);
        let _ = SetForegroundWindow(o.panel);
        let _ = SetFocus(Some(o.panel));
    }
}

pub fn close() {
    unsafe {
        if OV.is_null() {
            return;
        }
    }
    let o = ov();
    if !o.open {
        return;
    }
    o.open = false;
    if o.capturing.take().is_some() {
        app::apply_hotkeys();
    }
    unsafe {
        let _ = ShowWindow(o.panel, SW_HIDE);
        let _ = ShowWindow(o.dim, SW_HIDE);
    }
    o.surf.release();
    o.hits.clear();
    app::trim_memory();
}

pub fn refresh() {
    if is_open() {
        render();
    }
}

fn render() {
    let o = ov();
    let ph = match o.view {
        View::Home => 584.0,
        View::Settings => 680.0,
    };
    let mw = (o.mon.right - o.mon.left) as f32;
    let mh = (o.mon.bottom - o.mon.top) as f32;
    let x = o.mon.left + ((mw - PW * o.scale) / 2.0) as i32;
    let y = o.mon.top + ((mh - ph * o.scale) * 0.30).max(0.0) as i32;
    let mut hits = Vec::new();
    let ui = Ui { hover: o.hover, capturing: o.capturing, note: o.note.clone(), autostart: o.autostart };
    let view = o.view;
    o.surf.paint(x, y, PW, ph, o.scale, |p| {
        let mut d = Draw { p, hits: &mut hits, ui: &ui };
        d.panel(ph);
        match view {
            View::Home => d.home(),
            View::Settings => d.settings(),
        }
    });
    o.hits = hits;
}

struct Ui {
    hover: Option<Act>,
    capturing: Option<usize>,
    note: Option<String>,
    autostart: bool,
}

struct Draw<'a, 'b> {
    p: &'a Painter<'b>,
    hits: &'a mut Vec<(R, Act)>,
    ui: &'a Ui,
}

impl Draw<'_, '_> {
    fn hot(&self, a: Act) -> bool {
        self.ui.hover == Some(a)
    }
    fn hit(&mut self, r: R, a: Act) {
        self.hits.push((r, a));
    }

    fn panel(&mut self, ph: f32) {
        let r = R::new(0.0, 0.0, PW, ph);
        self.p.fill_rr(r, 16.0, BG);
        self.p.stroke_rr(r, 16.0, BORDER, 1.0);
    }

    fn header(&mut self, title: &str, back: bool) {
        let p = self.p;
        if back {
            let r = R::new(PAD - 6.0, 16.0, 34.0, 34.0);
            if self.hot(Act::Back) {
                p.fill_rr(r, 8.0, CHIP_HOVER);
            }
            p.icon('\u{E72B}', r, 14.0, TXT);
            self.hit(r, Act::Back);
            p.text(title, R::new(PAD + 36.0, 16.0, 400.0, 34.0), 18.0, 600, TXT, Align::Left);
        } else {
            // logo + VANTA / BY BYSPEAR
            p.image(app::app_icon(), R::new(PAD - 2.0, 15.0, 36.0, 36.0));
            p.text(title, R::new(PAD + 44.0, 13.0, 300.0, 24.0), 20.0, 800, TXT, Align::Left);
            p.text("BY", R::new(PAD + 45.0, 36.0, 30.0, 14.0), 9.5, 600, TXT, Align::Left);
            p.text("BYSPEAR", R::new(PAD + 62.0, 36.0, 100.0, 14.0), 9.5, 700, ACC, Align::Left);
        }
        let mut x = PW - PAD - 34.0;
        let close = R::new(x, 16.0, 34.0, 34.0);
        if self.hot(Act::Close) {
            p.fill_rr(close, 8.0, DANGER);
        }
        p.icon('\u{E8BB}', close, 12.0, TXT);
        self.hit(close, Act::Close);
        if !back {
            x -= 40.0;
            let set = R::new(x, 16.0, 34.0, 34.0);
            if self.hot(Act::Settings) {
                p.fill_rr(set, 8.0, CHIP_HOVER);
            }
            p.icon('\u{E713}', set, 15.0, TXT);
            self.hit(set, Act::Settings);
        }
    }

    fn label(&self, s: &str, x: f32, y: f32) {
        self.p.text(s, R::new(x, y, PW - x - PAD, 18.0), 12.0, 600, SUB, Align::Left);
    }

    #[allow(clippy::too_many_arguments)]
    fn tile(&mut self, r: R, glyph: char, title: &str, sub: &str, accent: bool, enabled: bool, act: Act) {
        let p = self.p;
        let hot = enabled && self.hot(act);
        p.fill_rr(r, 12.0, if hot { TILE_HOVER } else { TILE });
        p.stroke_rr(r, 12.0, if accent { NEON } else if hot { DEEP } else { 0x334B4D50 }, if accent { 1.5 } else { 1.0 });
        let cx = r.x + r.w / 2.0;
        let (bg, fg) = if !enabled {
            (0x144B4D50, 0x55EEEEEE)
        } else if accent || act == Act::Record {
            (if hot { NEON } else { ACC }, ON_ACC)
        } else {
            (if hot { 0x3315DF36 } else { 0x224B4D50 }, if hot { NEON } else { TXT })
        };
        p.circle(cx, r.y + 42.0, 24.0, bg);
        p.icon(glyph, R::new(cx - 24.0, r.y + 18.0, 48.0, 48.0), 19.0, fg);
        p.text(title, R::new(r.x + 6.0, r.y + 76.0, r.w - 12.0, 22.0), 14.0, 600, if enabled { TXT } else { 0x66EEEEEE }, Align::Center);
        p.text(sub, R::new(r.x + 6.0, r.y + 99.0, r.w - 12.0, 18.0), 11.5, 400, if accent { NEON } else { SUB }, Align::Center);
        if enabled {
            self.hit(r, act);
        }
    }

    fn chip(&mut self, r: R, label: &str, selected: bool, act: Act, icon: Option<char>) {
        self.chip_ex(r, label, selected, true, act, icon);
    }

    fn chip_ex(&mut self, r: R, label: &str, selected: bool, enabled: bool, act: Act, icon: Option<char>) {
        let p = self.p;
        let hot = enabled && self.hot(act);
        let bg = match (selected, hot) {
            (true, true) => NEON,
            (true, false) => ACC,
            (false, true) => CHIP_HOVER,
            (false, false) => CHIP,
        };
        p.fill_rr(r, 8.0, if enabled { bg } else { 0x80171A1D });
        if !selected {
            p.stroke_rr(r, 8.0, if hot { DEEP } else { 0x404B4D50 }, 1.0);
        }
        let fg = if !enabled {
            0x66A1A1A1
        } else if selected {
            ON_ACC
        } else {
            TXT
        };
        match icon {
            Some(g) => {
                p.icon(g, R::new(r.x + 8.0, r.y, 22.0, r.h), 13.0, fg);
                p.text(label, R::new(r.x + 32.0, r.y, r.w - 38.0, r.h), 13.0, 500, fg, Align::Left);
            }
            None => p.text(label, r, 13.0, 500, fg, Align::Center),
        }
        if enabled {
            self.hit(r, act);
        }
    }

    /// Fila con interruptor (switch) a la derecha.
    fn switch_row(&mut self, y: f32, label: &str, desc: &str, on: bool, act: Act) {
        let p = self.p;
        let row = R::new(PAD, y, PW - 2.0 * PAD, 40.0);
        if self.hot(act) {
            p.fill_rr(row, 8.0, SURFACE);
        }
        p.text(label, R::new(PAD + 10.0, y, 360.0, 22.0), 14.0, 500, TXT, Align::Left);
        p.text(desc, R::new(PAD + 10.0, y + 20.0, 520.0, 18.0), 11.5, 400, SUB, Align::Left);
        let sx = PW - PAD - 54.0;
        let s = R::new(sx, y + 9.0, 44.0, 22.0);
        p.fill_rr(s, 11.0, if on { ACC } else { GRAPHITE });
        p.circle(if on { sx + 33.0 } else { sx + 11.0 }, y + 20.0, 8.0, if on { ON_ACC } else { TXT });
        self.hit(row, act);
    }

    fn home(&mut self) {
        let c = app::core();
        let rec = c.state != State::Idle;
        let paused = app::is_paused();
        let hk = |i: usize| hotkeys::name(c.cfg.hotkeys[i]);
        self.header("VANTA", false);

        // --- fila de acciones
        let gap = 12.0;
        let tw = (PW - 2.0 * PAD - 4.0 * gap) / 5.0;
        let ty = 66.0;
        let th = 126.0;
        let t = |i: f32| R::new(PAD + i * (tw + gap), ty, tw, th);
        let (rg, rt, rs) = match c.state {
            State::Idle => ('\u{E7C8}', "Grabar".to_string(), hk(config::HK_RECORD)),
            State::Recording => ('\u{E71A}', "Detener".to_string(), format!("● {}", app::elapsed())),
            State::Saving => ('\u{E74E}', "Guardando…".to_string(), String::new()),
        };
        self.tile(t(0.0), rg, &rt, &rs, rec, c.state != State::Saving, Act::Record);
        let (pg, pt) = if paused { ('\u{E768}', "Reanudar") } else { ('\u{E769}', "Pausa") };
        self.tile(t(1.0), pg, pt, &hk(config::HK_PAUSE), false, c.state == State::Recording, Act::Pause);
        self.tile(t(2.0), '\u{E722}', "Captura", &hk(config::HK_SHOT), false, true, Act::Shot);
        self.tile(t(3.0), '\u{F407}', "Captura de área", &hk(config::HK_SHOT_AREA), false, true, Act::ShotArea);
        self.tile(t(4.0), '\u{E8B7}', "Galería", "Abrir carpeta", false, true, Act::Folder);

        // --- qué grabar
        let mut y = ty + th + 22.0;
        self.label("QUÉ GRABAR", PAD, y);
        y += 22.0;
        let mut x = PAD;
        for i in 0..c.monitors.len().min(4) {
            let r = R::new(x, y, 112.0, 34.0);
            self.chip(r, &format!("Monitor {}", i + 1), !c.cfg.custom && c.cfg.monitor == i, Act::Monitor(i), Some('\u{E7F4}'));
            x += 120.0;
        }
        self.chip(R::new(x, y, 162.0, 34.0), "Área personalizada", c.cfg.custom, Act::Custom, Some('\u{E7A8}'));
        x += 170.0;
        self.chip(R::new(x, y, 128.0, 34.0), "Elegir área…", false, Act::PickArea, Some('\u{E70F}'));
        y += 40.0;
        self.p.text(&app::area_description(), R::new(PAD, y, PW - 2.0 * PAD, 18.0), 12.0, 400, SUB, Align::Left);

        // --- calidad / fps
        y += 30.0;
        self.label("CALIDAD", PAD, y);
        self.label("FPS", PAD + 352.0, y);
        y += 22.0;
        for (i, q) in config::QUALITY_NAMES.iter().enumerate() {
            self.chip(R::new(PAD + i as f32 * 84.0, y, 78.0, 34.0), q, c.cfg.quality == i, Act::Quality(i), None);
        }
        for (i, f) in config::FPS.iter().enumerate() {
            self.chip(R::new(PAD + 352.0 + i as f32 * 64.0, y, 58.0, 34.0), &f.to_string(), c.cfg.fps_idx == i, Act::Fps(i), None);
        }

        // --- resolución / cursor
        y += 50.0;
        self.label("RESOLUCIÓN DEL VÍDEO", PAD, y);
        self.label("CURSOR", PAD + 352.0, y);
        y += 22.0;
        for (i, s) in SCALE_NAMES.iter().enumerate() {
            self.chip(R::new(PAD + i as f32 * 84.0, y, 78.0, 34.0), s, c.cfg.scale == i, Act::Scale(i), None);
        }
        self.chip(R::new(PAD + 352.0, y, 192.0, 34.0), "Mostrar el cursor", c.cfg.cursor, Act::Cursor, Some('\u{E8B0}'));

        // --- audio: sistema, micrófono y filtro
        y += 50.0;
        self.label("AUDIO", PAD, y);
        let what = match (c.cfg.audio, c.cfg.mic) {
            (true, true) => "Se graba: juego, Discord y música + tu voz",
            (true, false) => "Se graba: juego, Discord y música (sin micrófono)",
            (false, true) => "Se graba: solo tu voz",
            (false, false) => "Sin audio",
        };
        self.p.text(what, R::new(PAD + 70.0, y, PW - 2.0 * PAD - 70.0, 18.0), 12.0, 500, NEON, Align::Left);
        y += 22.0;
        self.chip(
            R::new(PAD, y, 196.0, 34.0),
            "Sonido del sistema",
            c.cfg.audio,
            Act::Audio,
            Some(if c.cfg.audio { '\u{E767}' } else { '\u{E74F}' }),
        );
        self.chip(R::new(PAD + 204.0, y, 196.0, 34.0), "Micrófono (tu voz)", c.cfg.mic, Act::Mic, Some('\u{E720}'));
        self.chip_ex(
            R::new(PAD + 408.0, y, 196.0, 34.0),
            "Filtro de ruido",
            c.cfg.mic && c.cfg.mic_filter,
            c.cfg.mic,
            Act::MicFilter,
            Some('\u{E9E9}'),
        );

        // --- pie
        y += 52.0;
        self.p.line(PAD, y, PW - PAD, y, 0x404B4D50, 1.0);
        // durante la grabación el aviso va en la línea de estado (no tapa ninguna opción)
        let (status, col) = if !c.status.is_empty() {
            (c.status.clone(), SUB)
        } else if rec {
            ("Grabando · los cambios se aplican a la próxima grabación".into(), WARN)
        } else {
            ("Listo".into(), SUB)
        };
        let hint = format!("{} o Esc para cerrar", hk(config::HK_OVERLAY));
        self.p.text(&status, R::new(PAD, y + 8.0, PW - 2.0 * PAD - 220.0, 24.0), 12.0, 400, col, Align::Left);
        self.p.text(&hint, R::new(PW - PAD - 220.0, y + 8.0, 220.0, 24.0), 12.0, 400, SUB, Align::Right);
    }

    fn settings(&mut self) {
        let c = app::core();
        let p = self.p;
        self.header("Ajustes", true);

        let mut y = 66.0;
        self.label("ATAJOS DE TECLADO  ·  haz clic en uno y pulsa la nueva combinación", PAD, y);
        y += 24.0;
        for i in 0..HK_COUNT {
            let row = R::new(PAD, y, PW - 2.0 * PAD, 38.0);
            p.text(HK_NAMES[i], R::new(PAD + 10.0, y, 320.0, 38.0), 14.0, 500, TXT, Align::Left);
            let kr = R::new(PW - PAD - 300.0, y + 3.0, 300.0, 32.0);
            let capturing = self.ui.capturing == Some(i);
            let ok = c.hk_ok[i] || c.cfg.hotkeys[i].vk == 0;
            let hot = self.hot(Act::Hotkey(i));
            p.fill_rr(kr, 8.0, if capturing { ACC_SOFT } else if hot { CHIP_HOVER } else { CHIP });
            p.stroke_rr(kr, 8.0, if capturing { ACC } else if !ok { WARN } else if hot { DEEP } else { 0x404B4D50 }, if capturing || !ok { 1.5 } else { 1.0 });
            let (txt, col) = if capturing {
                ("Pulsa la combinación…  (Esc cancela, Retroceso quita)".to_string(), NEON)
            } else if !ok {
                (format!("{}  ·  en uso por otra app", hotkeys::name(c.cfg.hotkeys[i])), WARN)
            } else {
                (hotkeys::name(c.cfg.hotkeys[i]), TXT)
            };
            p.text(&txt, kr.inset(2.0), if capturing { 12.0 } else { 13.5 }, 600, col, Align::Center);
            self.hit(row, Act::Hotkey(i));
            y += 40.0;
        }
        if let Some(n) = &self.ui.note {
            p.text(n, R::new(PAD, y, PW - 2.0 * PAD, 18.0), 12.0, 500, WARN, Align::Left);
        }

        y += 26.0;
        self.label("GENERAL", PAD, y);
        y += 22.0;
        self.switch_row(y, "Iniciar con Windows", "Arranca oculto en la bandeja, listo para usar con los atajos", self.ui.autostart, Act::Autostart);
        y += 44.0;
        self.switch_row(y, "Indicador en pantalla", "«● REC 00:00» en la esquina y avisos. Nunca sale en tus vídeos", c.cfg.indicator, Act::Indicator);
        y += 44.0;
        self.switch_row(y, "Copiar capturas al portapapeles", "Para pegarlas directamente en WhatsApp, Discord…", c.cfg.clipboard, Act::Clipboard);

        y += 54.0;
        self.label("CARPETA DE VÍDEOS Y CAPTURAS", PAD, y);
        y += 22.0;
        let pr = R::new(PAD, y, PW - 2.0 * PAD - 118.0, 34.0);
        p.fill_rr(pr, 8.0, CHIP);
        p.text(&c.cfg.out_dir, pr.inset(10.0).with_y(pr.y, pr.h), 12.5, 400, TXT, Align::Left);
        self.chip(R::new(PW - PAD - 110.0, y, 110.0, 34.0), "Cambiar…", false, Act::ChangeDir, Some('\u{E8DA}'));

        y += 52.0;
        self.label("INTERFAZ", PAD, y);
        self.label("CODIFICADOR DE VÍDEO", PAD + 400.0, y);
        y += 22.0;
        self.chip(R::new(PAD, y, 120.0, 34.0), "Overlay", !c.cfg.classic, Act::Classic(false), Some('\u{E80A}'));
        self.chip(R::new(PAD + 128.0, y, 236.0, 34.0), "Ventana clásica (ultraligera)", c.cfg.classic, Act::Classic(true), Some('\u{E737}'));
        p.text(&app::encoder_name(), R::new(PAD + 400.0, y, PW - 2.0 * PAD - 400.0, 34.0), 12.0, 500, TXT, Align::Left);

        y += 50.0;
        p.line(PAD, y, PW - PAD, y, 0x404B4D50, 1.0);
        let about = format!("VANTA {} by BySpear  ·  todo en tu PC, sin cuentas ni internet", env!("CARGO_PKG_VERSION"));
        p.text(&about, R::new(PAD, y + 8.0, 500.0, 24.0), 12.0, 400, SUB, Align::Left);
        self.chip(R::new(PW - PAD - 140.0, y + 6.0, 140.0, 30.0), "Salir de la app", false, Act::Exit, Some('\u{E7E8}'));
    }
}

trait WithY {
    fn with_y(self, y: f32, h: f32) -> R;
}
impl WithY for R {
    fn with_y(self, y: f32, h: f32) -> R {
        R::new(self.x, y, self.w, h)
    }
}

// ---------------------------------------------------------------- acciones

fn act(a: Act) {
    let c = app::core();
    let o = ov();
    match a {
        Act::Close => close(),
        Act::Settings => {
            o.view = View::Settings;
            o.hover = None;
            render();
        }
        Act::Back => {
            o.view = View::Home;
            o.hover = None;
            if o.capturing.take().is_some() {
                app::apply_hotkeys();
            }
            render();
        }
        Act::Record => {
            close();
            app::toggle_record();
        }
        Act::Pause => app::toggle_pause(),
        Act::Shot => app::screenshot(false),
        Act::ShotArea => app::screenshot(true),
        Act::Folder => {
            close();
            app::open_folder();
        }
        Act::Monitor(i) => {
            c.cfg.monitor = i;
            c.cfg.custom = false;
            c.cfg.save();
            render();
        }
        Act::Custom if c.cfg.region.is_some() => {
            c.cfg.custom = true;
            c.cfg.save();
            render();
        }
        Act::Custom | Act::PickArea => {
            close();
            app::pick_area();
            open(false);
        }
        Act::Quality(i) => set(|c| c.quality = i),
        Act::Fps(i) => set(|c| c.fps_idx = i),
        Act::Scale(i) => set(|c| c.scale = i),
        Act::Audio => set(|c| c.audio = !c.audio),
        Act::Mic => set(|c| c.mic = !c.mic),
        Act::MicFilter => set(|c| c.mic_filter = !c.mic_filter),
        Act::Cursor => set(|c| c.cursor = !c.cursor),
        Act::Indicator => set(|c| c.indicator = !c.indicator),
        Act::Clipboard => set(|c| c.clipboard = !c.clipboard),
        Act::Hotkey(i) => {
            o.capturing = Some(i);
            o.note = None;
            hotkeys::unregister_all(c.ctl); // para poder pulsar la combinación actual
            render();
        }
        Act::Autostart => {
            app::set_autostart(!o.autostart);
            o.autostart = app::is_autostart();
            render();
        }
        Act::ChangeDir => {
            o.modal = true;
            let picked = app::pick_folder(o.panel);
            o.modal = false;
            if let Some(d) = picked {
                c.cfg.out_dir = d;
                c.cfg.save();
            }
            unsafe {
                let _ = SetForegroundWindow(o.panel);
            }
            render();
        }
        Act::Classic(true) => {
            c.cfg.classic = true;
            c.cfg.save();
            close();
            classic::show();
        }
        Act::Classic(false) => {
            c.cfg.classic = false;
            c.cfg.save();
            render();
        }
        Act::Exit => {
            close();
            app::quit();
        }
    }
}

fn set(f: impl FnOnce(&mut config::Config)) {
    let c = app::core();
    f(&mut c.cfg);
    c.cfg.save();
    render();
}

/// Tecla pulsada mientras se elige un atajo.
fn capture_key(vk: u32) {
    let o = ov();
    let c = app::core();
    let Some(i) = o.capturing else { return };
    if hotkeys::is_modifier(vk) {
        return;
    }
    let mods = hotkeys::current_mods();
    if mods == 0 && vk == VK_ESCAPE.0 as u32 {
        o.capturing = None;
        app::apply_hotkeys();
        render();
        return;
    }
    let new = if mods == 0 && vk == VK_BACK.0 as u32 {
        Hotkey::default()
    } else if mods == 0 && !hotkeys::allowed_alone(vk) {
        o.note = Some("Combínala con Ctrl, Alt o Shift (solas solo se permiten F1–F24, ImprPant y Pausa).".into());
        render();
        return;
    } else {
        Hotkey { mods, vk }
    };
    o.note = None;
    if new.vk != 0 {
        for j in 0..HK_COUNT {
            if j != i && c.cfg.hotkeys[j] == new {
                c.cfg.hotkeys[j] = Hotkey::default();
                o.note = Some(format!("Se quitó de «{}», que tenía la misma combinación.", HK_NAMES[j]));
            }
        }
    }
    c.cfg.hotkeys[i] = new;
    c.cfg.save();
    o.capturing = None;
    app::apply_hotkeys();
    if new.vk != 0 && !c.hk_ok[i] {
        o.note = Some(format!("{} ya lo usa otra app (por ejemplo NVIDIA, Discord o Steam). Elige otra.", hotkeys::name(new)));
    }
    render();
}

// ---------------------------------------------------------------- mensajes

fn hit_at(lp: LPARAM) -> Option<Act> {
    let o = ov();
    let x = (lp.0 & 0xFFFF) as i16 as f32 / o.scale;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / o.scale;
    o.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
}

extern "system" fn panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if OV.is_null() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let o = ov();
        match msg {
            WM_MOUSEMOVE => {
                if !o.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                    o.tracking = true;
                }
                let h = hit_at(lp);
                if h != o.hover {
                    o.hover = h;
                    render();
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                o.tracking = false;
                if o.hover.is_some() {
                    o.hover = None;
                    if o.open {
                        render();
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                o.press = hit_at(lp);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let h = hit_at(lp);
                if h.is_some() && h == o.press.take() {
                    act(h.unwrap());
                }
                LRESULT(0)
            }
            WM_SETCURSOR => {
                let cur = if o.hover.is_some() { IDC_HAND } else { IDC_ARROW };
                SetCursor(LoadCursorW(None, cur).ok());
                LRESULT(1)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wp.0 as u32;
                if o.capturing.is_some() {
                    capture_key(vk);
                } else if vk == VK_ESCAPE.0 as u32 {
                    if o.view == View::Settings {
                        act(Act::Back);
                    } else {
                        close();
                    }
                }
                LRESULT(0)
            }
            WM_CHAR | WM_SYSCHAR | WM_SYSKEYUP => LRESULT(0), // sin pitidos ni menús con Alt
            WM_ACTIVATE => {
                // al hacer clic fuera (otra ventana), se cierra como la barra de juego
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE && o.open && !o.modal {
                    let other = HWND(lp.0 as _);
                    if other != o.dim {
                        close();
                    }
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

extern "system" fn dim_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                close();
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

