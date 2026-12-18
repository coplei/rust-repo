//! Ajustes guardados en %APPDATA%\VANTA\config.ini (texto plano clave=valor).

use std::path::PathBuf;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_Videos, SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};

pub const FPS: [u32; 3] = [24, 30, 60];
pub const QUALITY_NAMES: [&str; 4] = ["Baja", "Media", "Alta", "Máxima"];

/// Combinación de teclas. vk = 0 significa "sin asignar".
/// mods: 1 = Alt, 2 = Ctrl, 4 = Shift, 8 = Win (igual que RegisterHotKey).
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

pub const HK_OVERLAY: usize = 0;
pub const HK_RECORD: usize = 1;
pub const HK_PAUSE: usize = 2;
pub const HK_SHOT: usize = 3;
pub const HK_SHOT_AREA: usize = 4;
pub const HK_COUNT: usize = 5;
pub const HK_NAMES: [&str; HK_COUNT] = [
    "Abrir / cerrar el overlay",
    "Grabar / detener",
    "Pausar / reanudar",
    "Captura de pantalla",
    "Captura de un área",
];
const HK_KEYS: [&str; HK_COUNT] = ["hk_overlay", "hk_record", "hk_pause", "hk_shot", "hk_shot_area"];

pub struct Config {
    pub monitor: usize,
    pub custom: bool,
    pub region: Option<[i32; 4]>, // left, top, right, bottom (coordenadas de escritorio)
    pub quality: usize,
    pub fps_idx: usize,
    pub scale: usize, // 0 auto, 1 100 %, 2 75 %, 3 50 %
    pub audio: bool,     // sonido del sistema
    pub mic: bool,       // micrófono (tu voz)
    pub mic_filter: bool, // filtro de ruido del micrófono
    pub cursor: bool,
    pub minimize: bool,
    pub out_dir: String,
    pub hotkeys: [Hotkey; HK_COUNT],
    pub classic: bool,   // interfaz clásica (ventana) en lugar del overlay
    pub indicator: bool, // indicador REC y avisos en pantalla
    pub clipboard: bool, // copiar capturas al portapapeles
}

impl Default for Config {
    fn default() -> Self {
        Config {
            monitor: 0,
            custom: false,
            region: None,
            quality: 2,
            fps_idx: 1, // 30 fps de inicio: ligero en gráficas integradas; 60 se elige en un clic
            scale: 0,
            audio: true,
            mic: false,
            mic_filter: true,
            cursor: true,
            minimize: true,
            out_dir: default_dir(),
            hotkeys: [
                Hotkey { mods: 1, vk: b'Z' as u32 },     // Alt+Z
                Hotkey { mods: 1 | 2, vk: b'R' as u32 }, // Ctrl+Alt+R
                Hotkey { mods: 1 | 2, vk: b'P' as u32 }, // Ctrl+Alt+P
                Hotkey { mods: 1 | 2, vk: b'S' as u32 }, // Ctrl+Alt+S
                Hotkey { mods: 1 | 2, vk: b'A' as u32 }, // Ctrl+Alt+A
            ],
            classic: false,
            indicator: true,
            clipboard: true,
        }
    }
}

fn default_dir() -> String {
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Videos, KNOWN_FOLDER_FLAG(0), None) {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            if !s.is_empty() {
                return format!("{s}\\VANTA");
            }
        }
    }
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into());
    format!("{home}\\Videos\\VANTA")
}

fn path() -> Option<PathBuf> {
    let base = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(base).join("VANTA").join("config.ini"))
}

/// Ajustes de la versión anterior (Grabador Ligero), para no perderlos al actualizar.
fn old_path() -> Option<PathBuf> {
    let base = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(base).join("GrabadorLigero").join("config.ini"))
}

impl Config {
    pub fn load() -> Self {
        let mut c = Config::default();
        let Some(p) = path() else { return c };
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(_) => match old_path().and_then(|o| std::fs::read_to_string(o).ok()) {
                Some(t) => t,
                None => return c,
            },
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            if let Some(i) = HK_KEYS.iter().position(|x| *x == k) {
                if let Some((m, vk)) = v.split_once(':') {
                    c.hotkeys[i] = Hotkey { mods: m.parse().unwrap_or(0), vk: vk.parse().unwrap_or(0) };
                }
                continue;
            }
            match k {
                "monitor" => c.monitor = v.parse().unwrap_or(0),
                "custom" => c.custom = v == "1",
                "quality" => c.quality = v.parse::<usize>().unwrap_or(2).min(3),
                "fps" => c.fps_idx = v.parse::<usize>().unwrap_or(1).min(2),
                "scale" => c.scale = v.parse::<usize>().unwrap_or(0).min(3),
                "audio" => c.audio = v == "1",
                "mic" => c.mic = v == "1",
                "mic_filter" => c.mic_filter = v == "1",
                "cursor" => c.cursor = v == "1",
                "minimize" => c.minimize = v == "1",
                "classic" => c.classic = v == "1",
                "indicator" => c.indicator = v == "1",
                "clipboard" => c.clipboard = v == "1",
                "out_dir" if !v.is_empty() => c.out_dir = v.to_string(),
                "region" => {
                    let n: Vec<i32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if n.len() == 4 && n[2] > n[0] && n[3] > n[1] {
                        c.region = Some([n[0], n[1], n[2], n[3]]);
                    }
                }
                _ => {}
            }
        }
        if c.region.is_none() {
            c.custom = false;
        }
        c
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let b = |x: bool| if x { "1" } else { "0" };
        let region = self
            .region
            .map(|r| format!("{},{},{},{}", r[0], r[1], r[2], r[3]))
            .unwrap_or_default();
        let mut text = format!(
            "monitor={}\ncustom={}\nregion={}\nquality={}\nfps={}\nscale={}\naudio={}\nmic={}\nmic_filter={}\ncursor={}\nminimize={}\nclassic={}\nindicator={}\nclipboard={}\nout_dir={}\n",
            self.monitor,
            b(self.custom),
            region,
            self.quality,
            self.fps_idx,
            self.scale,
            b(self.audio),
            b(self.mic),
            b(self.mic_filter),
            b(self.cursor),
            b(self.minimize),
            b(self.classic),
            b(self.indicator),
            b(self.clipboard),
            self.out_dir
        );
        for (i, h) in self.hotkeys.iter().enumerate() {
            text.push_str(&format!("{}={}:{}\n", HK_KEYS[i], h.mods, h.vk));
        }
        let _ = std::fs::write(p, text);
    }
}
