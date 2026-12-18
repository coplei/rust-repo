//! Atajos de teclado globales (funcionan aunque la app no tenga el foco).

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::config::{Hotkey, HK_COUNT};

/// Los identificadores de RegisterHotKey son 1..=HK_COUNT (índice + 1).
pub fn register_all(hwnd: HWND, keys: &[Hotkey; HK_COUNT]) -> [bool; HK_COUNT] {
    let mut ok = [true; HK_COUNT];
    unregister_all(hwnd);
    for (i, h) in keys.iter().enumerate() {
        if h.vk == 0 {
            continue;
        }
        ok[i] = unsafe {
            RegisterHotKey(Some(hwnd), i as i32 + 1, HOT_KEY_MODIFIERS(h.mods | MOD_NOREPEAT.0), h.vk).is_ok()
        };
    }
    ok
}

pub fn unregister_all(hwnd: HWND) {
    for i in 0..HK_COUNT {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), i as i32 + 1);
        }
    }
}

/// Modificadores pulsados ahora mismo (formato RegisterHotKey).
pub fn current_mods() -> u32 {
    let down = |vk: VIRTUAL_KEY| unsafe { (GetKeyState(vk.0 as i32) as u16 & 0x8000) != 0 };
    let mut m = 0;
    if down(VK_MENU) {
        m |= 1;
    }
    if down(VK_CONTROL) {
        m |= 2;
    }
    if down(VK_SHIFT) {
        m |= 4;
    }
    if down(VK_LWIN) || down(VK_RWIN) {
        m |= 8;
    }
    m
}

pub fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// Teclas que se permiten sin Ctrl/Alt/Shift (no estorban al escribir).
pub fn allowed_alone(vk: u32) -> bool {
    matches!(vk, 0x70..=0x87 /*F1-F24*/ | 0x2C /*ImprPant*/ | 0x13 /*Pausa*/ | 0x91 /*BloqDespl*/)
}

pub fn name(h: Hotkey) -> String {
    if h.vk == 0 {
        return "Sin asignar".into();
    }
    let mut s = String::new();
    if h.mods & 2 != 0 {
        s.push_str("Ctrl+");
    }
    if h.mods & 1 != 0 {
        s.push_str("Alt+");
    }
    if h.mods & 4 != 0 {
        s.push_str("Shift+");
    }
    if h.mods & 8 != 0 {
        s.push_str("Win+");
    }
    s.push_str(&key_name(h.vk));
    s
}

fn key_name(vk: u32) -> String {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        0x20 => "Espacio".into(),
        0x2C => "ImprPant".into(),
        0x13 => "Pausa".into(),
        0x91 => "BloqDespl".into(),
        0x2D => "Insert".into(),
        0x2E => "Supr".into(),
        0x24 => "Inicio".into(),
        0x23 => "Fin".into(),
        0x21 => "RePág".into(),
        0x22 => "AvPág".into(),
        0x25 => "←".into(),
        0x26 => "↑".into(),
        0x27 => "→".into(),
        0x28 => "↓".into(),
        0xC0 => "º".into(),
        _ => unsafe {
            let sc = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
            let mut buf = [0u16; 32];
            let n = GetKeyNameTextW((sc << 16) as i32, &mut buf);
            if n > 0 {
                String::from_utf16_lossy(&buf[..n as usize])
            } else {
                format!("Tecla {vk}")
            }
        },
    }
}
