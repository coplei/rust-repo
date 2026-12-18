//! VANTA by BySpear — grabador de pantalla y capturas para Windows 10/11.
//! Vive en la bandeja del sistema; se maneja con atajos y un overlay (o la ventana clásica).

#![windows_subsystem = "windows"]

mod audio;
mod classic;
mod config;
mod app;
mod gfx;
mod hotkeys;
mod indicator;
mod monitors;
mod overlay;
mod recorder;
mod region;
mod screenshot;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::ApplicationInstallationAndServicing::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use recorder::{Recording, Settings, WM_REC_DONE};

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let args: Vec<String> = std::env::args().collect();
        if args.len() == 3 && args[1] == "--reparar" {
            let r = recorder::repair(&args[2]);
            let _ = std::fs::write(format!("{}.log", args[2]), format!("reparar={r:?}\n"));
            std::process::exit(if r.is_ok() { 0 } else { 1 });
        }
        if args.len() == 3 && args[1] == "--reparar-carpeta" {
            let (ok, fail) = app::repair_dir(&args[2]);
            println!("reparados={ok} fallidos={fail}");
            std::process::exit(0);
        }
        if args.len() >= 4 && args[1] == "--grabar" {
            std::process::exit(cli(&args));
        }
        let background = args.iter().any(|a| a == "--segundo-plano");

        // una sola copia: si ya está abierta, se le pide que muestre su interfaz
        let _mutex = CreateMutexW(None, false, w!("VANTA_Instancia"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(app::CTL_CLASS, None) {
                let _ = PostMessageW(Some(h), app::WM_SHOW_UI, WPARAM(0), LPARAM(0));
            }
            return;
        }

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        enable_visual_styles();
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);

        app::init();
        if let Some(w) = app::hotkey_warning() {
            app::notify(&w, '\u{E7BA}');
        }
        if background {
            let k = hotkeys::name(app::core().cfg.hotkeys[config::HK_OVERLAY]);
            if app::core().cfg.indicator {
                app::notify(&format!("VANTA activo · {k} para abrir"), '\u{E7C8}');
            }
        } else {
            app::show_ui();
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let dlg = classic::hwnd().map(|h| IsDialogMessageW(h, &msg).as_bool()).unwrap_or(false);
            if !dlg {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// Modo sin ventana:
///   VANTA.exe --grabar <segundos> <archivo.mp4> [fps] [calidad 0-3] [x,y,ancho,alto]
/// Graba el monitor principal (o el área indicada) y escribe el resultado en <archivo>.log.
fn cli(args: &[String]) -> i32 {
    let secs: u64 = args[2].parse().unwrap_or(5);
    let path = args[3].clone();
    let fps: u32 = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(30);
    let quality: usize = args.get(5).and_then(|v| v.parse().ok()).unwrap_or(2);
    let mons = monitors::enumerate();
    let Some(m) = mons.iter().find(|m| m.rect.left == 0 && m.rect.top == 0).or(mons.first()) else { return 2 };
    let mut region = m.rect;
    if let Some(r) = args.get(6) {
        let v: Vec<i32> = r.split(',').filter_map(|x| x.parse().ok()).collect();
        if v.len() == 4 {
            region = RECT { left: v[0], top: v[1], right: v[0] + v[2], bottom: v[1] + v[3] };
        }
    }
    let mi = monitors::index_for_rect(&mons, &region);
    let scale = std::env::var("VANTA_ESCALA").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let hwnd = unsafe {
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)
            .unwrap_or_default()
    };
    // fuentes de audio para pruebas: VANTA_AUDIO = "sistema" (por defecto), "mic", "ambos" o "nada"
    let src = std::env::var("VANTA_AUDIO").unwrap_or_else(|_| "sistema".into());
    let (audio, mic) = match src.as_str() {
        "mic" => (false, true),
        "ambos" => (true, true),
        "nada" => (false, false),
        _ => (true, false),
    };
    let mic_filter = std::env::var("VANTA_SIN_FILTRO").is_err();
    let rec = Recording::start(
        Settings {
            adapter: mons[mi].adapter,
            output: mons[mi].output,
            region,
            fps,
            quality,
            scale,
            audio,
            mic,
            mic_filter,
            cursor: true,
            path: path.clone(),
        },
        hwnd.0 as isize,
    );
    std::thread::sleep(std::time::Duration::from_secs(secs));
    rec.stop();
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_REC_DONE {
                break;
            }
            DispatchMessageW(&msg);
        }
    }
    let sh = &rec.shared;
    let err = sh.error.lock().unwrap().take();
    let log = format!(
        "archivo={path}\ncodificador={}\nfotogramas={}\nperdidos={}\nok={}\nerror={}\naviso={}\nbytes={}\n",
        sh.encoder.lock().unwrap(),
        sh.frames.load(std::sync::atomic::Ordering::Relaxed),
        sh.dropped.load(std::sync::atomic::Ordering::Relaxed),
        err.is_none(),
        err.clone().unwrap_or_default(),
        sh.warning.lock().unwrap().clone().unwrap_or_default(),
        std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
    );
    let _ = std::fs::write(format!("{path}.log"), log);
    if err.is_none() { 0 } else { 1 }
}

/// Activa los controles con estilo moderno (Common Controls v6) sin necesitar manifiesto.
unsafe fn enable_visual_styles() {
    let mut dir = [0u16; 260];
    let n = GetSystemDirectoryW(Some(&mut dir)) as usize;
    if n == 0 || n >= dir.len() {
        return;
    }
    dir[n] = 0;
    let ctx = ACTCTXW {
        cbSize: std::mem::size_of::<ACTCTXW>() as u32,
        // RESOURCE_NAME_VALID | SET_PROCESS_DEFAULT | ASSEMBLY_DIRECTORY_VALID
        dwFlags: 0x08 | 0x10 | 0x04,
        lpSource: w!("shell32.dll"),
        lpAssemblyDirectory: PCWSTR(dir.as_ptr()),
        lpResourceName: PCWSTR(124 as *const u16),
        ..Default::default()
    };
    if let Ok(h) = CreateActCtxW(&ctx) {
        let mut cookie = 0usize;
        let _ = ActivateActCtx(Some(h), &mut cookie);
    }
}
