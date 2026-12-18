//! Estado central de la app y todas las acciones (grabar, pausar, capturar, atajos, bandeja).
//! Todo corre en el hilo de la interfaz; la grabación tiene sus propios hilos.

use std::sync::atomic::Ordering;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup, MFSTARTUP_LITE, MF_VERSION};
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, Config, HK_COUNT};
use crate::recorder::{self, Recording, Settings, WM_REC_DONE};
use crate::{classic, gfx, hotkeys, indicator, monitors, overlay, region, screenshot};

pub const WM_TRAY: u32 = WM_APP + 10;
pub const WM_SHOW_UI: u32 = WM_APP + 11;
const WM_REPAIRED: u32 = WM_APP + 12;
pub const CTL_CLASS: PCWSTR = w!("VantaCtl");
const TIMER_TICK: usize = 1;
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("VANTA");

#[derive(PartialEq, Clone, Copy)]
pub enum State {
    Idle,
    Recording,
    Saving,
}

pub struct Core {
    pub ctl: HWND,
    pub cfg: Config,
    pub monitors: Vec<monitors::MonitorInfo>,
    pub rec: Option<Recording>,
    pub state: State,
    pub last_file: Option<String>,
    pub status: String,
    pub hk_ok: [bool; HK_COUNT],
    pub quitting: bool,
    encoder: Option<Option<String>>,
    taskbar_created: u32,
    icons: [HICON; 3], // bandeja, bandeja grabando, ventana
}

static mut CORE: *mut Core = std::ptr::null_mut();

pub fn core() -> &'static mut Core {
    unsafe { &mut *CORE }
}

pub fn ready() -> bool {
    unsafe { !CORE.is_null() }
}

// ---------------------------------------------------------------- arranque

pub fn init() {
    unsafe {
        gfx::register_class(CTL_CLASS, Some(ctl_proc), IDC_ARROW);
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let ctl = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CTL_CLASS,
            w!("VANTA"),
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
        .expect("ventana de control");

        let c = Box::new(Core {
            ctl,
            cfg: Config::load(),
            monitors: monitors::enumerate(),
            rec: None,
            state: State::Idle,
            last_file: None,
            status: String::new(),
            hk_ok: [true; HK_COUNT],
            quitting: false,
            encoder: None,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            icons: [load_icon(1, true), load_icon(2, true), load_icon(1, false)],
        });
        CORE = Box::into_raw(c);
        let c = core();
        if c.cfg.monitor >= c.monitors.len() {
            c.cfg.monitor = 0;
        }
        // la versión anterior (Grabador Ligero) arrancaba con Windows: pasa a VANTA
        if remove_run_value(w!("GrabadorLigero")) {
            set_autostart(true);
        }
        // si el exe se movió de carpeta, la entrada de inicio se actualiza
        if is_autostart() {
            set_autostart(true);
        }
        apply_hotkeys();
        tray_add();
        repair_cut_recordings(c.ctl, c.cfg.out_dir.clone());
    }
}

/// Al arrancar, en segundo plano: los vídeos de VANTA que se cortaron (app cerrada a la fuerza,
/// apagón, suspensión...) se rehacen como MP4 normal para que se abran en cualquier reproductor.
fn repair_cut_recordings(ctl: HWND, dir: String) {
    let h = ctl.0 as isize;
    let _ = std::thread::Builder::new().name("reparar".into()).spawn(move || {
        let (ok, fail) = repair_dir(&dir);
        if ok + fail > 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_REPAIRED, WPARAM(ok), LPARAM(fail as isize));
            }
        }
    });
}

/// Repara los vídeos cortados de la última semana en `dir`. Devuelve (reparados, fallidos).
pub fn repair_dir(dir: &str) -> (usize, usize) {
    let week = std::time::Duration::from_secs(7 * 24 * 3600);
    let Ok(rd) = std::fs::read_dir(dir) else { return (0, 0) };
    let (mut ok, mut fail) = (0usize, 0usize);
    for e in rd.flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !(name.starts_with("VANTA_") && name.ends_with(".mp4")) || name.contains(".reparando") {
            continue;
        }
        let recent = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map_or(false, |a| a < week);
        if recent && crate::recorder::was_cut(&p) {
            match crate::recorder::repair(&p.to_string_lossy()) {
                Ok(()) => ok += 1,
                Err(_) => fail += 1,
            }
        }
    }
    (ok, fail)
}

/// Avisa si algún atajo no se pudo registrar (lo usa otra app).
pub fn hotkey_warning() -> Option<String> {
    let c = core();
    let bad: Vec<String> = (0..HK_COUNT)
        .filter(|&i| !c.hk_ok[i] && c.cfg.hotkeys[i].vk != 0)
        .map(|i| hotkeys::name(c.cfg.hotkeys[i]))
        .collect();
    (!bad.is_empty()).then(|| format!("{} ya lo usa otra app. Cámbialo en Ajustes.", bad.join(", ")))
}

pub fn apply_hotkeys() {
    let c = core();
    c.hk_ok = hotkeys::register_all(c.ctl, &c.cfg.hotkeys);
}

// ---------------------------------------------------------------- interfaz

pub fn show_ui() {
    if core().cfg.classic {
        classic::show();
    } else {
        overlay::open(false);
    }
}

fn toggle_ui() {
    if core().cfg.classic {
        classic::toggle();
    } else {
        overlay::toggle();
    }
}

/// Redibuja todo lo visible tras un cambio de estado.
pub fn refresh() {
    classic::refresh();
    overlay::refresh();
    indicator::update();
    tray_update();
}

/// Mensaje breve: aviso en pantalla (o globo de la bandeja si el indicador está desactivado).
pub fn notify(text: &str, icon: char) {
    let c = core();
    c.status = text.to_string();
    if c.cfg.indicator {
        indicator::toast(text, icon);
    } else {
        tray_balloon(text);
    }
    classic::refresh();
    overlay::refresh();
}

pub fn encoder_name() -> String {
    let c = core();
    if c.encoder.is_none() {
        unsafe {
            let ok = MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok();
            c.encoder = Some(recorder::hardware_encoder());
            if ok {
                let _ = MFShutdown();
            }
        }
    }
    match c.encoder.clone().flatten() {
        Some(n) => format!("{n} (por hardware)"),
        None => "Software — modo ahorro automático (720p, 30 fps máx.)".into(),
    }
}

// ---------------------------------------------------------------- grabación

pub fn toggle_record() {
    match core().state {
        State::Idle => start_recording(),
        State::Recording => stop_recording(),
        State::Saving => {}
    }
}

/// Monitor y rectángulo que se van a grabar.
pub fn target() -> Option<(usize, RECT)> {
    let c = core();
    if c.monitors.is_empty() {
        c.monitors = monitors::enumerate();
    }
    if c.monitors.is_empty() {
        return None;
    }
    Some(match (c.cfg.custom, c.cfg.region) {
        (true, Some(r)) => {
            let rect = RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] };
            (monitors::index_for_rect(&c.monitors, &rect), rect)
        }
        _ => {
            let i = c.cfg.monitor.min(c.monitors.len() - 1);
            (i, c.monitors[i].rect)
        }
    })
}

fn timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

fn ensure_dir() -> Result<String, String> {
    let c = core();
    std::fs::create_dir_all(&c.cfg.out_dir)
        .map_err(|e| format!("No se pudo crear la carpeta {}: {e}", c.cfg.out_dir))?;
    Ok(c.cfg.out_dir.trim_end_matches('\\').to_string())
}

pub fn start_recording() {
    let c = core();
    if c.state != State::Idle {
        return;
    }
    c.monitors = monitors::enumerate(); // por si se conectó/desconectó un monitor
    let Some((mi, region)) = target() else {
        notify("No se detectó ningún monitor", '\u{E783}');
        return;
    };
    let dir = match ensure_dir() {
        Ok(d) => d,
        Err(e) => {
            notify(&e, '\u{E783}');
            return;
        }
    };
    let m = &c.monitors[mi];
    let settings = Settings {
        adapter: m.adapter,
        output: m.output,
        region,
        fps: config::FPS[c.cfg.fps_idx.min(2)],
        quality: c.cfg.quality,
        scale: c.cfg.scale,
        audio: c.cfg.audio,
        mic: c.cfg.mic,
        mic_filter: c.cfg.mic_filter,
        cursor: c.cfg.cursor,
        path: format!("{dir}\\VANTA_{}.mp4", timestamp()),
    };
    c.cfg.save();
    overlay::close();
    c.rec = Some(Recording::start(settings, c.ctl.0 as isize));
    c.state = State::Recording;
    c.status = "Grabando…".into();
    unsafe {
        SetTimer(Some(c.ctl), TIMER_TICK, 1000, None);
    }
    classic::on_record_start();
    refresh();
}

pub fn stop_recording() {
    let c = core();
    if let (State::Recording, Some(r)) = (c.state, &c.rec) {
        r.stop();
        c.state = State::Saving;
        c.status = "Guardando…".into();
        refresh();
    }
}

pub fn toggle_pause() {
    let c = core();
    if c.state != State::Recording {
        return;
    }
    if let Some(r) = &c.rec {
        r.shared.set_paused(!r.shared.is_paused());
    }
    refresh();
}

pub fn is_paused() -> bool {
    core().rec.as_ref().map(|r| r.shared.is_paused()).unwrap_or(false)
}

pub fn elapsed() -> String {
    let d = core().rec.as_ref().map(|r| r.shared.now()).unwrap_or_default();
    let t = d.as_secs();
    format!("{:02}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
}

fn on_done(ok: bool) {
    let c = core();
    unsafe {
        let _ = KillTimer(Some(c.ctl), TIMER_TICK);
    }
    let Some(rec) = c.rec.take() else { return };
    c.state = State::Idle;
    let warn = rec.shared.warning.lock().unwrap().take();
    if ok {
        let mb = std::fs::metadata(&rec.path).map(|m| m.len() as f64 / 1_048_576.0).unwrap_or(0.0);
        let name = rec.path.rsplit('\\').next().unwrap_or("").to_string();
        c.last_file = Some(rec.path.clone());
        let mut msg = format!("Vídeo guardado: {name} ({mb:.1} MB)");
        let frames = rec.shared.frames.load(Ordering::Relaxed);
        let dropped = rec.shared.dropped.load(Ordering::Relaxed);
        if dropped * 100 > (frames + dropped).max(1) {
            // más de un 1 %: el PC no dio abasto; se sugiere bajar FPS o resolución
            msg.push_str(&format!(" — {dropped} fotogramas perdidos, prueba con menos FPS o resolución"));
        }
        if let Some(w) = warn {
            msg.push_str(&format!(" — {w}"));
        }
        notify(&msg, '\u{E73E}');
    } else {
        let err = rec.shared.error.lock().unwrap().take().unwrap_or_else(|| "Error desconocido".into());
        notify(&format!("La grabación falló: {err}"), '\u{E783}');
    }
    refresh();
    trim_memory();
    if c.quitting {
        quit();
    }
}

/// Devuelve a Windows la memoria que ya no se usa (tras grabar o cerrar el overlay).
pub fn trim_memory() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

// ---------------------------------------------------------------- capturas y área

pub fn screenshot(area: bool) {
    let was_open = overlay::is_open();
    overlay::close();
    if was_open {
        gfx::wait_frame(); // que el overlay desaparezca de la pantalla
    }
    let rect = if area {
        match region::select() {
            Some(r) => r,
            None => return,
        }
    } else {
        gfx::monitor_under_cursor().0
    };
    // Las ventanas de VANTA están excluidas de las capturas, así que se copia la pantalla al
    // instante. Solo en Windows antiguos (sin esa función) hay que esperar a que se oculten.
    if !gfx::capture_exclusion_works() && (area || was_open) {
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    let dir = match ensure_dir() {
        Ok(d) => d,
        Err(e) => {
            notify(&e, '\u{E783}');
            return;
        }
    };
    let path = format!("{dir}\\VANTA_Captura_{}.png", timestamp());
    let result = screenshot::grab(rect).and_then(|px| {
        screenshot::save_png(&px, &path)?;
        Ok(core().cfg.clipboard && screenshot::to_clipboard(&px, core().ctl))
    });
    match result {
        Ok(clip) => {
            core().last_file = Some(path);
            notify(if clip { "Captura guardada y copiada al portapapeles" } else { "Captura guardada" }, '\u{E722}');
        }
        Err(e) => notify(&e, '\u{E783}'),
    }
}

/// Abre el selector de área. Devuelve true si se eligió una.
pub fn pick_area() -> bool {
    let c = core();
    match region::select() {
        Some(r) => {
            c.cfg.region = Some([r.left, r.top, r.right, r.bottom]);
            c.cfg.custom = true;
            if !c.monitors.is_empty() {
                c.cfg.monitor = monitors::index_for_rect(&c.monitors, &r);
            }
            c.cfg.save();
            true
        }
        None => false,
    }
}

pub fn area_description() -> String {
    let c = core();
    match (c.cfg.custom, c.cfg.region) {
        (true, Some(r)) => format!("Área personalizada de {} × {} en ({}, {})", (r[2] - r[0]) & !1, (r[3] - r[1]) & !1, r[0], r[1]),
        _ => match c.monitors.get(c.cfg.monitor) {
            Some(m) => format!("Monitor {} completo · {} × {}", c.cfg.monitor + 1, m.rect.right - m.rect.left, m.rect.bottom - m.rect.top),
            None => "Sin monitor".into(),
        },
    }
}

pub fn open_folder() {
    let c = core();
    let _ = std::fs::create_dir_all(&c.cfg.out_dir);
    unsafe {
        match c.last_file.as_ref().filter(|f| std::path::Path::new(f).exists()) {
            Some(f) => {
                let args = HSTRING::from(format!("/select,\"{f}\""));
                ShellExecuteW(None, w!("open"), w!("explorer.exe"), &args, PCWSTR::null(), SW_SHOWNORMAL);
            }
            None => {
                ShellExecuteW(None, w!("open"), &HSTRING::from(c.cfg.out_dir.as_str()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
            }
        }
    }
}

pub fn pick_folder(owner: HWND) -> Option<String> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dlg.GetOptions().ok()?;
        dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        dlg.SetTitle(w!("Carpeta donde guardar vídeos y capturas")).ok()?;
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(core().cfg.out_dir.as_str()), None) {
            let _ = dlg.SetFolder(&item);
        }
        dlg.Show(Some(owner)).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

// ---------------------------------------------------------------- inicio con Windows

pub fn is_autostart() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_QUERY_VALUE, &mut key).is_err() {
            return false;
        }
        let ok = RegQueryValueExW(key, RUN_NAME, None, None, None, None).is_ok();
        let _ = RegCloseKey(key);
        ok
    }
}

/// Borra una entrada de inicio con Windows. Devuelve true si existía.
fn remove_run_value(name: PCWSTR) -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key).is_err() {
            return false;
        }
        let ok = RegDeleteValueW(key, name).is_ok();
        let _ = RegCloseKey(key);
        ok
    }
}

pub fn set_autostart(on: bool) {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key).is_err() {
            return;
        }
        if on {
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            let cmd: Vec<u16> = format!("\"{exe}\" --segundo-plano").encode_utf16().chain([0]).collect();
            let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
            let _ = RegSetValueExW(key, RUN_NAME, None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(key, RUN_NAME);
        }
        let _ = RegCloseKey(key);
    }
}

// ---------------------------------------------------------------- salir

pub fn quit() {
    let c = core();
    if c.state != State::Idle {
        // primero se termina y guarda la grabación; on_done vuelve a llamar a quit()
        c.quitting = true;
        stop_recording();
        return;
    }
    c.cfg.save();
    overlay::close();
    hotkeys::unregister_all(c.ctl);
    tray_remove();
    unsafe {
        let _ = DestroyWindow(c.ctl);
        PostQuitMessage(0);
    }
}

// ---------------------------------------------------------------- bandeja del sistema

fn tray_data() -> NOTIFYICONDATAW {
    let c = core();
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: c.ctl,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: c.icons[(c.state != State::Idle) as usize],
        ..Default::default()
    };
    let tip = match c.state {
        State::Idle => "VANTA".to_string(),
        State::Recording if is_paused() => format!("VANTA — en pausa {}", elapsed()),
        State::Recording => format!("VANTA — grabando {}", elapsed()),
        State::Saving => "VANTA — guardando…".to_string(),
    };
    for (i, ch) in tip.encode_utf16().take(nid.szTip.len() - 1).enumerate() {
        nid.szTip[i] = ch;
    }
    nid
}

fn tray_add() {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &tray_data());
    }
}

fn tray_update() {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &tray_data());
    }
}

fn tray_remove() {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &tray_data());
    }
}

fn tray_balloon(text: &str) {
    let mut nid = tray_data();
    nid.uFlags |= NIF_INFO;
    for (i, ch) in text.encode_utf16().take(nid.szInfo.len() - 1).enumerate() {
        nid.szInfo[i] = ch;
    }
    for (i, ch) in "VANTA".encode_utf16().enumerate() {
        nid.szInfoTitle[i] = ch;
    }
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn tray_menu() {
    let c = core();
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let item = |id: usize, text: &str, checked: bool, enabled: bool| {
            let mut f = MF_STRING;
            if checked {
                f |= MF_CHECKED;
            }
            if !enabled {
                f |= MF_GRAYED;
            }
            let _ = AppendMenuW(m, f, id, &HSTRING::from(text));
        };
        let hk = |i: usize| hotkeys::name(c.cfg.hotkeys[i]);
        item(1, &format!("Abrir\t{}", hk(config::HK_OVERLAY)), false, true);
        let rec_txt = if c.state == State::Idle { "Grabar" } else { "Detener grabación" };
        item(2, &format!("{rec_txt}\t{}", hk(config::HK_RECORD)), false, c.state != State::Saving);
        item(3, &format!("Captura de pantalla\t{}", hk(config::HK_SHOT)), false, true);
        item(4, "Abrir carpeta", false, true);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        item(5, "Interfaz: overlay", !c.cfg.classic, true);
        item(6, "Interfaz: ventana clásica (ultraligera)", c.cfg.classic, true);
        item(7, "Iniciar con Windows", is_autostart(), true);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        item(9, "Salir", false, true);

        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(c.ctl);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, p.x, p.y, None, c.ctl, None);
        let _ = PostMessageW(Some(c.ctl), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(m);
        match cmd.0 {
            1 => show_ui(),
            2 => toggle_record(),
            3 => screenshot(false),
            4 => open_folder(),
            5 => {
                c.cfg.classic = false;
                c.cfg.save();
                classic::hide();
                overlay::open(false);
            }
            6 => {
                c.cfg.classic = true;
                c.cfg.save();
                overlay::close();
                classic::show();
            }
            7 => set_autostart(!is_autostart()),
            9 => quit(),
            _ => {}
        }
    }
}

/// Icono de VANTA incrustado en el .exe (1 = normal, 2 = grabando), al tamaño justo
/// para la bandeja según los DPI (`small`) o grande para la ventana.
fn load_icon(id: u16, small: bool) -> HICON {
    // LoadImageW existe en todas las versiones de Windows (LoadIconMetric necesita comctl32 v6
    // y, enlazado de forma estática, impediría que el programa arrancara)
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let (cx, cy) = if small {
            (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON))
        } else {
            (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON))
        };
        LoadImageW(Some(hinst.into()), PCWSTR(id as usize as *const u16), IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    }
}

pub fn app_icon() -> HICON {
    core().icons[2]
}

// ---------------------------------------------------------------- ventana de control

extern "system" fn ctl_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if !ready() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let c = core();
        match msg {
            WM_HOTKEY => {
                match wp.0.wrapping_sub(1) {
                    config::HK_OVERLAY => toggle_ui(),
                    config::HK_RECORD => toggle_record(),
                    config::HK_PAUSE => toggle_pause(),
                    config::HK_SHOT => screenshot(false),
                    config::HK_SHOT_AREA => screenshot(true),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_TIMER => {
                indicator::update();
                classic::tick();
                overlay::refresh();
                tray_update();
                LRESULT(0)
            }
            WM_REC_DONE => {
                on_done(wp.0 != 0);
                LRESULT(0)
            }
            WM_TRAY => {
                match (lp.0 & 0xFFFF) as u32 {
                    WM_LBUTTONUP => show_ui(),
                    WM_RBUTTONUP | WM_CONTEXTMENU => tray_menu(),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_REPAIRED => {
                let (ok, fail) = (wp.0, lp.0);
                let msg = if fail == 0 {
                    format!("Se recuperó {ok} vídeo que se había cortado")
                } else {
                    format!("Recuperados {ok} vídeos cortados; {fail} no se pudieron arreglar")
                };
                notify(&msg, '\u{E90F}');
                LRESULT(0)
            }
            WM_SHOW_UI => {
                show_ui();
                LRESULT(0)
            }
            WM_ENDSESSION if wp.0 != 0 => {
                // Windows se apaga: cerrar bien el vídeo en curso
                if let Some(r) = &c.rec {
                    r.stop();
                    for _ in 0..100 {
                        if r.shared.done.load(Ordering::SeqCst) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                }
                c.cfg.save();
                tray_remove();
                LRESULT(0)
            }
            m if m == c.taskbar_created && m != 0 => {
                tray_add(); // el explorador se reinició
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
