//! Lista de monitores tal y como los ve DXGI (tarjeta gráfica + salida).

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Dxgi::*;

pub struct MonitorInfo {
    pub adapter: u32,
    pub output: u32,
    pub rect: RECT,
    pub label: String,
}

pub fn enumerate() -> Vec<MonitorInfo> {
    let mut list = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return list };
        let mut a = 0;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                if let Ok(d) = output.GetDesc() {
                    if d.AttachedToDesktop.as_bool() {
                        let r = d.DesktopCoordinates;
                        let primary = r.left == 0 && r.top == 0;
                        let label = format!(
                            "Monitor {} — {}×{}{}",
                            list.len() + 1,
                            r.right - r.left,
                            r.bottom - r.top,
                            if primary { " (principal)" } else { "" }
                        );
                        list.push(MonitorInfo { adapter: a, output: o, rect: r, label });
                    }
                }
                o += 1;
            }
            a += 1;
        }
    }
    list
}

/// Monitor que contiene el centro del rectángulo (o el más cercano).
pub fn index_for_rect(list: &[MonitorInfo], r: &RECT) -> usize {
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    let mut best = 0;
    let mut best_d = i64::MAX;
    for (i, m) in list.iter().enumerate() {
        let m = &m.rect;
        if cx >= m.left && cx < m.right && cy >= m.top && cy < m.bottom {
            return i;
        }
        let dx = (cx - cx.clamp(m.left, m.right - 1)) as i64;
        let dy = (cy - cy.clamp(m.top, m.bottom - 1)) as i64;
        let d = dx * dx + dy * dy;
        if d < best_d {
            best_d = d;
            best = i;
        }
    }
    best
}
