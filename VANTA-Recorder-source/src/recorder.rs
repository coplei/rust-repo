//! Núcleo de grabación.
//!
//! Todo el vídeo se queda en la GPU:
//!   DXGI Desktop Duplication  ->  textura BGRA (solo el área elegida)
//!   -> cursor dibujado encima con GDI sobre la propia textura
//!   -> D3D11 Video Processor: BGRA -> NV12 + escalado (en la GPU, también en gráficas integradas)
//!   -> Media Foundation: H.264 por hardware (NVENC / QuickSync / AMF)
//!   -> archivo .mp4
//!
//! Si el PC no tiene codificador por hardware se activa el "modo ahorro":
//! salida a 720p como máximo, 30 fps como máximo y codificador ajustado a velocidad.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, GUID, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::audio;

pub const WM_REC_DONE: u32 = WM_APP + 1;
const RING: usize = 4;

/// Escala de salida: 0 = automática, 1 = 100 %, 2 = 75 %, 3 = 50 %.
pub const SCALE_NAMES: [&str; 4] = ["Auto", "100 %", "75 %", "50 %"];

pub struct Settings {
    pub adapter: u32,
    pub output: u32,
    pub region: RECT, // coordenadas de escritorio
    pub fps: u32,
    pub quality: usize,
    pub scale: usize,
    pub audio: bool, // sonido del sistema
    pub mic: bool,
    pub mic_filter: bool,
    pub cursor: bool,
    pub path: String,
}

// ---------------------------------------------------------------- reloj compartido

#[derive(Default)]
struct ClockState {
    start: Option<Instant>,
    paused_total: Duration,
    paused_at: Option<Instant>,
}

pub struct Shared {
    pub stop: AtomicBool,
    /// El hilo de vídeo terminó (archivo cerrado).
    pub done: AtomicBool,
    clock: Mutex<ClockState>,
    pub error: Mutex<Option<String>>,
    pub warning: Mutex<Option<String>>,
    /// Descripción del codificador usado (para mostrarla en la interfaz).
    pub encoder: Mutex<String>,
    /// Fotogramas escritos y fotogramas que no llegaron a tiempo (saltados).
    pub frames: AtomicU64,
    pub dropped: AtomicU64,
}

impl Shared {
    /// Tiempo de grabación (no avanza mientras está en pausa).
    pub fn now(&self) -> Duration {
        let c = self.clock.lock().unwrap();
        match c.start {
            None => Duration::ZERO,
            Some(s) => {
                let end = c.paused_at.unwrap_or_else(Instant::now);
                end.saturating_duration_since(s).saturating_sub(c.paused_total)
            }
        }
    }
    pub fn is_paused(&self) -> bool {
        self.clock.lock().unwrap().paused_at.is_some()
    }
    pub fn set_paused(&self, p: bool) {
        let mut c = self.clock.lock().unwrap();
        if p {
            if c.paused_at.is_none() {
                c.paused_at = Some(Instant::now());
            }
        } else if let Some(at) = c.paused_at.take() {
            c.paused_total += at.elapsed();
        }
    }
    fn begin(&self) {
        let mut c = self.clock.lock().unwrap();
        let paused = c.paused_at.is_some();
        let now = Instant::now();
        *c = ClockState { start: Some(now), paused_total: Duration::ZERO, paused_at: paused.then_some(now) };
    }
}

/// El Sink Writer se usa desde el hilo de vídeo y el de audio.
pub struct SharedWriter(pub Mutex<IMFSinkWriter>);
unsafe impl Send for SharedWriter {}
unsafe impl Sync for SharedWriter {}

pub struct Recording {
    pub shared: Arc<Shared>,
    pub path: String,
    pub region: RECT,
}

impl Recording {
    pub fn start(s: Settings, notify: isize) -> Recording {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            done: AtomicBool::new(false),
            clock: Mutex::new(ClockState::default()),
            error: Mutex::new(None),
            warning: Mutex::new(None),
            encoder: Mutex::new(String::new()),
            frames: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        });
        let sh = shared.clone();
        let path = s.path.clone();
        let region = s.region;
        std::thread::Builder::new()
            .name("video".into())
            .spawn(move || {
                let r = run(&s, &sh);
                let ok = r.is_ok();
                if let Err(e) = r {
                    *sh.error.lock().unwrap() = Some(e);
                }
                sh.done.store(true, Ordering::SeqCst);
                unsafe {
                    let _ = PostMessageW(Some(HWND(notify as _)), WM_REC_DONE, WPARAM(ok as usize), LPARAM(0));
                }
            })
            .expect("hilo de vídeo");
        Recording { shared, path, region }
    }

    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------- utilidades

pub trait Ctx<T> {
    fn ctx(self, what: &str) -> Result<T, String>;
}
impl<T> Ctx<T> for windows::core::Result<T> {
    fn ctx(self, what: &str) -> Result<T, String> {
        self.map_err(|e| format!("{what}: {} (0x{:08X})", e.message().trim(), e.code().0 as u32))
    }
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

/// Bitrate según calidad, resolución y fps (bits por píxel).
fn bitrate(w: u32, h: u32, fps: u32, quality: usize) -> u32 {
    let bpp = [0.045, 0.08, 0.13, 0.22][quality.min(3)];
    let b = (w as f64) * (h as f64) * (fps as f64) * bpp;
    b.clamp(1_000_000.0, 80_000_000.0) as u32
}

/// Nombre del codificador H.264 por hardware, si el PC tiene uno.
/// Debe llamarse con Media Foundation iniciado.
/// (Variable de entorno VANTA_SOFTWARE=1 para simular un PC sin él.)
pub fn hardware_encoder() -> Option<String> {
    if std::env::var("VANTA_SOFTWARE").is_ok() {
        return None;
    }
    unsafe {
        let out = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        let flags = MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0);
        if MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&out), &mut list, &mut n).is_err() || list.is_null() {
            return None;
        }
        let mut name = None;
        for i in 0..n as usize {
            let a = std::ptr::read(list.add(i));
            if name.is_none() {
                if let Some(a) = &a {
                    let mut p = windows::core::PWSTR::null();
                    let mut len = 0u32;
                    if a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut p, &mut len).is_ok() {
                        name = Some(p.to_string().unwrap_or_default().replace(" MFT", ""));
                        CoTaskMemFree(Some(p.0 as _));
                    } else {
                        name = Some("Hardware".into());
                    }
                }
            }
        }
        CoTaskMemFree(Some(list as _));
        name
    }
}

/// Tamaño de salida según la escala elegida y si hay codificador por hardware.
fn output_size(w: u32, h: u32, scale: usize, hw: bool) -> (u32, u32) {
    let f = match scale {
        2 => 0.75,
        3 => 0.5,
        1 => 1.0,
        _ if !hw && h > 720 => 720.0 / h as f64, // automático sin GPU: 720p máx.
        _ => 1.0,
    };
    let ow = (((w as f64) * f).round() as u32).max(64) & !1;
    let oh = (((h as f64) * f).round() as u32).max(64) & !1;
    (ow.min(w), oh.min(h))
}

// ---------------------------------------------------------------- hilo principal

fn run(s: &Settings, sh: &Arc<Shared>) -> Result<(), String> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ctx("COM")?;
        // prioridad "Capture" del programador multimedia (MMCSS): Windows le da CPU a tiempo
        // aunque un juego esté usando todos los núcleos (clave en i3 de 2-4 núcleos)
        let trace = |m: &str| {
            if crate::gfx::perf() {
                crate::gfx::perf_log(m);
            }
        };
        trace("video: antes de MMCSS");
        let mut task = 0u32;
        let mmcss = AvSetMmThreadCharacteristicsW(w!("Capture"), &mut task).ok();
        trace("video: después de MMCSS");
        if mmcss.is_none() {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
        if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
            CoUninitialize();
            return Err(format!("Media Foundation no disponible: {}", e.message()));
        }
        trace("video: MF iniciado");
        let r = record(s, sh);
        trace("video: grabación terminada");
        let _ = MFShutdown();
        if let Some(h) = mmcss {
            let _ = AvRevertMmThreadCharacteristics(h);
        }
        CoUninitialize();
        if r.is_err() {
            let _ = std::fs::remove_file(&s.path); // no dejar archivos rotos
        }
        r
    }
}

unsafe fn create_device(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_9_3];
    let mut last = String::new();
    for flags in [
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    ] {
        let mut dev = None;
        let mut ctx = None;
        match D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            flags,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        ) {
            Ok(()) => return Ok((dev.unwrap(), ctx.unwrap())),
            Err(e) => last = e.message().to_string(),
        }
    }
    Err(format!("No se pudo iniciar Direct3D 11: {last}"))
}

/// Conversor BGRA -> NV12 (con escalado) en la GPU.
struct Converter {
    vctx: ID3D11VideoContext,
    vp: ID3D11VideoProcessor,
    inputs: Vec<ID3D11VideoProcessorInputView>,
    outputs: Vec<ID3D11VideoProcessorOutputView>,
    nv12: Vec<ID3D11Texture2D>,
}

impl Converter {
    #[allow(clippy::too_many_arguments)]
    unsafe fn new(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        ring: &[ID3D11Texture2D],
        w: u32,
        h: u32,
        ow: u32,
        oh: u32,
        fps: u32,
        outputs_n: usize,
    ) -> windows::core::Result<Self> {
        let vdev: ID3D11VideoDevice = device.cast()?;
        let vctx: ID3D11VideoContext = ctx.cast()?;
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL { Numerator: fps, Denominator: 1 },
            InputWidth: w,
            InputHeight: h,
            OutputFrameRate: DXGI_RATIONAL { Numerator: fps, Denominator: 1 },
            OutputWidth: ow,
            OutputHeight: oh,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let en = vdev.CreateVideoProcessorEnumerator(&desc)?;
        let caps = en.CheckVideoProcessorFormat(DXGI_FORMAT_NV12)?;
        if caps & (D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32) == 0 {
            return Err(windows::core::Error::from(E_NOTIMPL));
        }
        let vp = vdev.CreateVideoProcessor(&en, 0)?;

        let mut inputs = Vec::new();
        for t in ring {
            let d = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 } },
            };
            let mut v = None;
            vdev.CreateVideoProcessorInputView(t, &en, &d, Some(&mut v))?;
            inputs.push(v.unwrap());
        }

        let td = D3D11_TEXTURE2D_DESC {
            Width: ow,
            Height: oh,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut outputs = Vec::new();
        let mut nv12 = Vec::new();
        for _ in 0..outputs_n {
            let mut t = None;
            device.CreateTexture2D(&td, None, Some(&mut t))?;
            let t = t.unwrap();
            let d = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } },
            };
            let mut v = None;
            vdev.CreateVideoProcessorOutputView(&t, &en, &d, Some(&mut v))?;
            outputs.push(v.unwrap());
            nv12.push(t);
        }

        // entrada: RGB 0-255. salida: YCbCr BT.709, rango 16-235
        vctx.VideoProcessorSetStreamColorSpace(&vp, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
        vctx.VideoProcessorSetOutputColorSpace(&vp, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0b100 | (1 << 4) });
        vctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        let src = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        let dst = RECT { left: 0, top: 0, right: ow as i32, bottom: oh as i32 };
        vctx.VideoProcessorSetStreamSourceRect(&vp, 0, true, Some(&src));
        vctx.VideoProcessorSetStreamDestRect(&vp, 0, true, Some(&dst));
        vctx.VideoProcessorSetOutputTargetRect(&vp, true, Some(&dst));
        vctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);

        Ok(Converter { vctx, vp, inputs, outputs, nv12 })
    }

    /// Convierte la textura de trabajo `input` en la NV12 número `out`.
    unsafe fn convert(&self, input: usize, out: usize) -> windows::core::Result<()> {
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(self.inputs[input].clone())),
            ..Default::default()
        };
        let r = self.vctx.VideoProcessorBlt(&self.vp, &self.outputs[out], 0, std::slice::from_ref(&stream));
        ManuallyDrop::drop(&mut stream.pInputSurface);
        r
    }
}

unsafe fn record(s: &Settings, sh: &Arc<Shared>) -> Result<(), String> {
    // --- GPU y monitor
    let factory: IDXGIFactory1 = CreateDXGIFactory1().ctx("DXGI")?;
    let adapter = factory.EnumAdapters1(s.adapter).ctx("No se encontró la tarjeta gráfica")?;
    let output: IDXGIOutput1 = adapter
        .EnumOutputs(s.output)
        .ctx("No se encontró el monitor")?
        .cast()
        .ctx("IDXGIOutput1")?;
    let mon = output.GetDesc().ctx("Monitor")?.DesktopCoordinates;

    // área (recortada al monitor, dimensiones pares para H.264)
    let left = s.region.left.max(mon.left);
    let top = s.region.top.max(mon.top);
    let right = s.region.right.min(mon.right);
    let bottom = s.region.bottom.min(mon.bottom);
    let w = ((right - left).max(0) as u32) & !1;
    let h = ((bottom - top).max(0) as u32) & !1;
    if w < 64 || h < 64 {
        return Err("El área seleccionada es demasiado pequeña (mínimo 64×64).".into());
    }
    let src_box = D3D11_BOX {
        left: (left - mon.left) as u32,
        top: (top - mon.top) as u32,
        front: 0,
        right: (left - mon.left) as u32 + w,
        bottom: (top - mon.top) as u32 + h,
        back: 1,
    };

    // --- ¿codificador por hardware? Si no, modo ahorro
    let hw = hardware_encoder();
    let fps = if hw.is_some() { s.fps } else { s.fps.min(30) };
    let (ow, oh) = output_size(w, h, s.scale, hw.is_some());

    let (device, ctx) = create_device(&adapter)?;
    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
        let _ = mt.SetMultithreadProtected(true);
    }
    // prioridad de GPU normal: en gráficas integradas (Intel Iris/UHD) la GPU se comparte con el
    // juego, y una prioridad alta le quitaba FPS al juego para dárselos a la grabación
    let mut dup = Some(output.DuplicateOutput(&device).ctx(
        "No se pudo capturar el monitor (¿otra app a pantalla completa exclusiva o GPU híbrida?)",
    )?);

    // --- texturas BGRA (todas en la GPU)
    let mut td = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: 0,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    // la imagen capturada también puede entrar directa al conversor (cuando no hay cursor que pintar)
    td.BindFlags = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
    let mut stage = None;
    device.CreateTexture2D(&td, None, Some(&mut stage)).ctx("Textura")?;
    let stage: ID3D11Texture2D = stage.unwrap();
    td.MiscFlags = D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32;
    let new_tex = |td: &D3D11_TEXTURE2D_DESC| -> Result<ID3D11Texture2D, String> {
        let mut t = None;
        device.CreateTexture2D(td, None, Some(&mut t)).ctx("Textura")?;
        Ok(t.unwrap())
    };
    let mut ring = vec![new_tex(&td)?];

    // conversión NV12 en GPU; si el driver no la ofrece, se deja a Media Foundation (sin escalado).
    // Con conversión basta UNA textura BGRA de trabajo (la GPU ejecuta en orden, así que la
    // conversión la lee antes de que se vuelva a escribir); el codificador recibe las NV12, que
    // sí van en anillo. Ahorra 3 texturas de pantalla completa (~24 MB a 1080p; en gráficas
    // integradas esa memoria es RAM del sistema).
    let conv = if std::env::var("VANTA_SIN_VP").is_ok() {
        None
    } else {
        let mut inputs = ring.clone();
        inputs.push(stage.clone());
        Converter::new(&device, &ctx, &inputs, w, h, ow, oh, fps, RING).ok()
    };
    let stage_in = ring.len(); // índice de la imagen capturada en el conversor
    if conv.is_none() {
        while ring.len() < RING {
            ring.push(new_tex(&td)?);
        }
    }
    let (ow, oh) = if conv.is_some() { (ow, oh) } else { (w, h) };

    // --- Sink writer (MP4)
    let mut token = 0u32;
    let mut mgr: Option<IMFDXGIDeviceManager> = None;
    MFCreateDXGIDeviceManager(&mut token, &mut mgr).ctx("MF DXGI manager")?;
    let mgr = mgr.unwrap();
    mgr.ResetDevice(&device, token).ctx("MF ResetDevice")?;

    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 4).ctx("MF atributos")?;
    let attrs = attrs.unwrap();
    attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, hw.is_some() as u32).ctx("MF")?;
    attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &mgr).ctx("MF")?;
    // MP4 fragmentado: el vídeo se guarda por trozos y se puede ver aunque la grabación se corte
    // (app cerrada a la fuerza, apagón, suspensión, error del driver...). Un MP4 normal solo es
    // reproducible si se cierra bien al final (si no: error 0xc00d36c4 al abrirlo).
    attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_FMPEG4).ctx("MF")?;
    if hw.is_none() {
        attrs.SetUINT32(&MF_LOW_LATENCY, 1).ctx("MF")?; // menos fotogramas en cola = menos RAM
    }

    let writer = MFCreateSinkWriterFromURL(&HSTRING::from(s.path.as_str()), None, &attrs)
        .ctx("No se pudo crear el archivo de vídeo")?;

    let out = MFCreateMediaType().ctx("MF")?;
    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ctx("MF")?;
    out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).ctx("MF")?;
    out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate(ow, oh, fps, s.quality)).ctx("MF")?;
    out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).ctx("MF")?;
    out.SetUINT32(&MF_MT_MPEG2_PROFILE, if hw.is_some() { 100 } else { 77 }).ctx("MF")?; // High / Main
    out.SetUINT64(&MF_MT_FRAME_SIZE, pack(ow, oh)).ctx("MF")?;
    out.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1)).ctx("MF")?;
    out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1)).ctx("MF")?;
    if conv.is_some() {
        out.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32).ctx("MF")?;
    }
    let vstream = writer.AddStream(&out).ctx("No se pudo crear el codificador H.264")?;

    let inp = MFCreateMediaType().ctx("MF")?;
    inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ctx("MF")?;
    inp.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).ctx("MF")?;
    inp.SetUINT64(&MF_MT_FRAME_SIZE, pack(ow, oh)).ctx("MF")?;
    inp.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1)).ctx("MF")?;
    inp.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1)).ctx("MF")?;
    inp.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1).ctx("MF")?;
    if conv.is_some() {
        inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).ctx("MF")?;
        inp.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32).ctx("MF")?;
        inp.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32).ctx("MF")?;
    } else {
        inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32).ctx("MF")?;
        inp.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4).ctx("MF")?;
    }
    writer
        .SetInputMediaType(vstream, &inp, None)
        .ctx("El codificador no acepta el formato de entrada")?;
    if hw.is_none() {
        tune_software(&writer, vstream);
    } else {
        tune_hardware(&writer, vstream);
    }

    *sh.encoder.lock().unwrap() = format!(
        "{} · {}×{} · {} fps",
        hw.clone().unwrap_or_else(|| "Software (modo ahorro)".into()),
        ow,
        oh,
        fps
    );

    // --- audio: sonido del sistema y/o micrófono (si una fuente falla, se graba sin ella)
    let mut audio_in = None;
    let mut astream = 0u32;
    if s.audio || s.mic {
        let (input, warn) = audio::AudioIn::open(s.audio, s.mic, s.mic_filter);
        *sh.warning.lock().unwrap() = warn;
        if let Some(input) = input {
            match audio::add_stream(&writer) {
                Ok(idx) => {
                    astream = idx;
                    audio_in = Some(input);
                }
                Err(e) => *sh.warning.lock().unwrap() = Some(format!("sin audio: {}", e.message())),
            }
        }
    }

    writer.BeginWriting().ctx("No se pudo empezar a escribir el vídeo")?;
    let writer = Arc::new(SharedWriter(Mutex::new(writer)));

    // primer fotograma antes de arrancar el reloj
    let mut have = false;
    for _ in 0..20 {
        if let Some(d) = &dup {
            if grab(d, &ctx, &stage, &src_box, 100)? {
                have = true;
                break;
            }
        }
    }

    sh.begin();
    let audio_thread = audio_in.map(|lb| {
        let w = writer.clone();
        let sh2 = sh.clone();
        std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || lb.run(w, astream, sh2))
            .expect("hilo de audio")
    });

    // --- bucle de fotogramas (ritmo constante, sin espera activa)
    let fps64 = fps as u64;
    let mut n: u64 = 0;
    let mut frames_written: u64 = 0;
    let mut ring_i = 0usize;
    let mut cursors: HashMap<isize, (i32, i32)> = HashMap::new();
    let origin = (left, top);
    let mut result: Result<(), String> = Ok(());
    let mut dirty = true;
    let mut last_tex: Option<usize> = None;
    let mut last_cursor: Option<CursorState> = None;
    let perf = crate::gfx::perf();
    let mut last_wait = (0u32, 0f64); // (pedido, real) de la última espera, para medir
    let timer = Pacer::new();
    let mut retry = Instant::now();

    while !sh.stop.load(Ordering::Relaxed) {
        if sh.is_paused() {
            std::thread::sleep(Duration::from_millis(30));
            continue;
        }
        let now = sh.now().as_nanos() as u64;
        let deadline = n * 1_000_000_000 / fps64;

        if now >= deadline {
            let tp = Instant::now();
            // la imagen más reciente del escritorio, sin esperar: solo se copia lo que se graba
            // (con un monitor de 144/200 Hz ya no se copian 144/200 imágenes por segundo)
            match &dup {
                Some(d) => match grab(d, &ctx, &stage, &src_box, 0) {
                    Ok(got) => {
                        have |= got;
                        dirty |= got;
                    }
                    Err(_) => dup = None, // ACCESS_LOST: cambio de resolución, UAC, juego en exclusiva...
                },
                None if retry.elapsed() > Duration::from_millis(250) => {
                    retry = Instant::now();
                    dup = output.DuplicateOutput(&device).ok();
                }
                None => {}
            }
            if have {
                // si no cambió ni la pantalla ni el cursor, se reenvía el último
                // fotograma: cero copias, cero conversión (pantalla quieta = casi 0 % CPU)
                // cursor solo si se ve y cae dentro de lo que se graba
                let cur = if s.cursor {
                    cursor_state().filter(|c| c.x > left - 64 && c.y > top - 64 && c.x < left + w as i32 && c.y < top + h as i32)
                } else {
                    None
                };
                let reuse = !dirty && cur == last_cursor && last_tex.is_some();
                let i = if reuse {
                    last_tex.unwrap()
                } else {
                    let i = ring_i;
                    ring_i = (ring_i + 1) % RING;
                    // sin cursor que pintar (p. ej. Free Fire en modo disparo) la imagen capturada va
                    // directa al conversor: una copia de pantalla completa menos por fotograma, que en
                    // gráficas integradas es ancho de banda de RAM que se queda para el juego
                    let work = if conv.is_some() && cur.is_none() {
                        stage_in
                    } else {
                        let work = if conv.is_some() && ring.len() == 1 { 0 } else { i };
                        ctx.CopyResource(&ring[work], &stage);
                        if let Some(ci) = &cur {
                            draw_cursor(&ring[work], ci, origin, &mut cursors);
                        }
                        work
                    };
                    if let Some(c) = &conv {
                        if let Err(e) = c.convert(work, i) {
                            result = Err(format!("Conversión de color: {}", e.message()));
                            break;
                        }
                    }
                    dirty = false;
                    last_cursor = cur;
                    last_tex = Some(i);
                    i
                };
                let tex = match &conv {
                    Some(c) => &c.nv12[i],
                    None => &ring[i],
                };
                if let Err(e) = submit(tex, &writer, vstream, n, fps) {
                    result = Err(e);
                    break;
                }
                frames_written += 1;
                sh.frames.store(frames_written, Ordering::Relaxed);
            }
            // si vamos tarde se saltan huecos en vez de acumular retraso
            let next = now * fps64 / 1_000_000_000 + 1;
            if have && next > n + 1 {
                sh.dropped.fetch_add(next - n - 1, Ordering::Relaxed);
                if perf {
                    crate::gfx::perf_log(&format!(
                        "tarde {:.1} ms | proceso {:.1} ms | espera pedida {} ms, real {:.1} ms",
                        (now - deadline) as f64 / 1e6,
                        tp.elapsed().as_secs_f64() * 1000.0,
                        last_wait.0,
                        last_wait.1
                    ));
                }
            }
            n = next;
            continue;
        }

        // dormir exactamente hasta el siguiente fotograma (temporizador de alta precisión)
        let tw = Instant::now();
        timer.sleep(deadline - now);
        last_wait = (((deadline - now) / 1_000_000) as u32, tw.elapsed().as_secs_f64() * 1000.0);
    }

    sh.stop.store(true, Ordering::SeqCst);
    if let Some(t) = audio_thread {
        let _ = t.join();
    }
    drop(dup);

    let w = writer.0.lock().unwrap();
    if frames_written == 0 {
        let _ = w.Finalize();
        return Err(result.err().unwrap_or_else(|| "No se grabó ningún fotograma.".into()));
    }
    let fin = w.Finalize().ctx("No se pudo cerrar el archivo");
    result.and(fin)
}

/// Espera precisa hasta el próximo fotograma.
/// Windows 10 1803+ tiene temporizadores de alta resolución (~0,5 ms) que no cambian el reloj
/// de todo el sistema; en versiones anteriores se sube la resolución a 1 ms solo mientras se graba.
struct Pacer {
    timer: Option<HANDLE>,
    period: bool,
}

impl Pacer {
    fn new() -> Pacer {
        unsafe {
            // CREATE_WAITABLE_TIMER_HIGH_RESOLUTION = 0x2
            let t = CreateWaitableTimerExW(None, None, 0x2, 0x1F0003).ok();
            let period = t.is_none() && windows::Win32::Media::timeBeginPeriod(1) == 0;
            Pacer { timer: t, period }
        }
    }

    fn sleep(&self, ns: u64) {
        unsafe {
            match self.timer {
                Some(t) => {
                    let due = -((ns / 100).max(1) as i64); // relativo, en unidades de 100 ns
                    if SetWaitableTimer(t, &due, 0, None, None, false).is_ok() {
                        WaitForSingleObject(t, 200);
                    } else {
                        std::thread::sleep(Duration::from_nanos(ns));
                    }
                }
                None => std::thread::sleep(Duration::from_nanos(ns)),
            }
        }
    }
}

impl Drop for Pacer {
    fn drop(&mut self) {
        unsafe {
            if let Some(t) = self.timer {
                let _ = CloseHandle(t);
            }
            if self.period {
                windows::Win32::Media::timeEndPeriod(1);
            }
        }
    }
}

/// ¿Es una grabación de VANTA que se cortó? (MP4 fragmentado sin el índice final `mfra`)
pub fn was_cut(path: &std::path::Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let Ok(len) = f.seek(SeekFrom::End(0)) else { return false };
    if len < 64 * 1024 {
        return false;
    }
    let mut head = [0u8; 4096];
    let mut tail = vec![0u8; 64 * 1024];
    if f.seek(SeekFrom::Start(0)).is_err() || f.read_exact(&mut head).is_err() {
        return false;
    }
    if f.seek(SeekFrom::End(-(tail.len() as i64))).is_err() || f.read_exact(&mut tail).is_err() {
        return false;
    }
    let has = |b: &[u8], t: &[u8; 4]| b.windows(4).any(|w| w == t);
    has(&head, b"mvex") && !has(&tail, b"mfra")
}

/// Rehace como MP4 normal una grabación cortada: copia vídeo y audio tal cual (sin volver a
/// codificar, tarda segundos) y sustituye el archivo solo si todo salió bien.
pub fn repair(path: &str) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).ctx("Media Foundation")?;
        let tmp = format!("{path}.reparando.mp4");
        let r = repair_inner(path, &tmp);
        let _ = MFShutdown();
        match r {
            Ok(()) => {
                std::fs::rename(&tmp, path).map_err(|e| format!("No se pudo sustituir el archivo: {e}"))
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e)
            }
        }
    }
}

unsafe fn repair_inner(src: &str, dst: &str) -> Result<(), String> {
    const ANY_STREAM: u32 = 0xFFFF_FFFE; // MF_SOURCE_READER_ANY_STREAM
    let reader = MFCreateSourceReaderFromURL(&HSTRING::from(src), None).ctx("No se pudo leer el vídeo")?;
    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 1).ctx("MF")?;
    let attrs = attrs.unwrap();
    attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4).ctx("MF")?;
    let writer = MFCreateSinkWriterFromURL(&HSTRING::from(dst), None, &attrs).ctx("No se pudo crear el archivo")?;

    // cada pista del original pasa tal cual (sin descodificar) a la copia
    let mut map: Vec<Option<u32>> = Vec::new();
    for i in 0u32..8 {
        let Ok(t) = reader.GetNativeMediaType(i, 0) else { break };
        let _ = reader.SetStreamSelection(i, true);
        map.push(writer.AddStream(&t).ok());
    }
    if map.iter().all(|m| m.is_none()) {
        return Err("El archivo no tiene pistas legibles".into());
    }
    writer.BeginWriting().ctx("MF")?;
    let mut ended = vec![false; map.len()];
    let mut samples = 0u64;
    while !ended.iter().all(|e| *e) {
        let (mut idx, mut flags, mut ts) = (0u32, 0u32, 0i64);
        let mut sample: Option<IMFSample> = None;
        if reader.ReadSample(ANY_STREAM, 0, Some(&mut idx), Some(&mut flags), Some(&mut ts), Some(&mut sample)).is_err() {
            break; // el final del trozo cortado: se guarda lo leído hasta aquí
        }
        let i = idx as usize;
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 || flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            if i < ended.len() {
                ended[i] = true;
            } else {
                break;
            }
            continue;
        }
        if let (Some(s), Some(Some(out))) = (sample, map.get(i)) {
            writer.WriteSample(*out, &s).ctx("No se pudo copiar el vídeo")?;
            samples += 1;
        }
    }
    if samples == 0 {
        return Err("No había fotogramas que recuperar".into());
    }
    writer.Finalize().ctx("No se pudo cerrar el archivo")
}

/// Codificador por hardware en modo rápido: en Intel QuickSync usa el bloque fijo de vídeo en vez
/// de los núcleos de la gráfica que necesita el juego; sin fotogramas B (menos trabajo y memoria).
unsafe fn tune_hardware(writer: &IMFSinkWriter, stream: u32) {
    let mut api: Option<ICodecAPI> = None;
    let ok = writer.GetServiceForStream(
        stream,
        &GUID::zeroed(),
        &ICodecAPI::IID,
        &mut api as *mut _ as *mut *mut core::ffi::c_void,
    );
    let (Ok(()), Some(api)) = (ok, api) else { return };
    use windows::Win32::System::Variant::{VARIANT, VT_UI4};
    let set_u = |g: &GUID, x: u32| {
        let mut v = VARIANT::default();
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_UI4;
        inner.Anonymous.ulVal = x;
        let _ = api.SetValue(g, &v);
    };
    set_u(&CODECAPI_AVEncCommonQualityVsSpeed, 0);
    set_u(&CODECAPI_AVEncMPVDefaultBPictureCount, 0);
}

/// Ajustes del codificador por software para CPUs modestas.
unsafe fn tune_software(writer: &IMFSinkWriter, stream: u32) {
    let mut api: Option<ICodecAPI> = None;
    let ok = writer.GetServiceForStream(
        stream,
        &GUID::zeroed(),
        &ICodecAPI::IID,
        &mut api as *mut _ as *mut *mut core::ffi::c_void,
    );
    let (Ok(()), Some(api)) = (ok, api) else { return };
    use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_UI4};
    let set = |g: &GUID, ui4: Option<u32>, b: Option<bool>| {
        let mut v = VARIANT::default();
        let inner = &mut *v.Anonymous.Anonymous;
        if let Some(x) = ui4 {
            inner.vt = VT_UI4;
            inner.Anonymous.ulVal = x;
        } else if let Some(x) = b {
            inner.vt = VT_BOOL;
            inner.Anonymous.boolVal = x.into();
        }
        let _ = api.SetValue(g, &v);
    };
    set(&CODECAPI_AVEncCommonQualityVsSpeed, Some(20), None); // prioriza velocidad
    set(&CODECAPI_AVLowLatencyMode, None, Some(true));
    set(&CODECAPI_AVEncMPVDefaultBPictureCount, Some(0), None);
}

/// Intenta obtener un fotograma nuevo del escritorio y copiar el área a `stage`.
/// Devuelve Ok(true) si hay imagen nueva, Ok(false) si no hubo cambios (timeout).
unsafe fn grab(
    dup: &IDXGIOutputDuplication,
    ctx: &ID3D11DeviceContext,
    stage: &ID3D11Texture2D,
    bx: &D3D11_BOX,
    timeout: u32,
) -> Result<bool, String> {
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut res: Option<IDXGIResource> = None;
    match dup.AcquireNextFrame(timeout, &mut info, &mut res) {
        Ok(()) => {
            let mut got = false;
            if info.LastPresentTime != 0 {
                if let Some(r) = res {
                    if let Ok(tex) = r.cast::<ID3D11Texture2D>() {
                        ctx.CopySubresourceRegion(stage, 0, 0, 0, 0, &tex, 0, Some(bx));
                        got = true;
                    }
                }
            }
            let _ = dup.ReleaseFrame();
            Ok(got)
        }
        Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => Ok(false),
        Err(e) => Err(e.message().to_string()),
    }
}

#[derive(PartialEq, Clone, Copy)]
struct CursorState {
    handle: isize,
    x: i32,
    y: i32,
}

/// Cursor visible actual (None si está oculto).
unsafe fn cursor_state() -> Option<CursorState> {
    let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
    if GetCursorInfo(&mut ci).is_err() || (ci.flags.0 & CURSOR_SHOWING.0) == 0 || ci.hCursor.is_invalid() {
        return None;
    }
    Some(CursorState { handle: ci.hCursor.0 as isize, x: ci.ptScreenPos.x, y: ci.ptScreenPos.y })
}

unsafe fn submit(tex: &ID3D11Texture2D, writer: &SharedWriter, stream: u32, n: u64, fps: u32) -> Result<(), String> {
    let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false).ctx("Buffer de vídeo")?;
    if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
        if let Ok(len) = b2.GetContiguousLength() {
            let _ = buf.SetCurrentLength(len);
        }
    }
    let sample = MFCreateSample().ctx("MF")?;
    sample.AddBuffer(&buf).ctx("MF")?;
    sample.SetSampleTime((n as i64) * 10_000_000 / fps as i64).ctx("MF")?;
    sample.SetSampleDuration(10_000_000 / fps as i64).ctx("MF")?;
    writer
        .0
        .lock()
        .unwrap()
        .WriteSample(stream, &sample)
        .ctx("Error al codificar el vídeo")
}

/// Dibuja el cursor sobre la textura (GDI directamente en la GPU).
unsafe fn draw_cursor(tex: &ID3D11Texture2D, ci: &CursorState, origin: (i32, i32), cache: &mut HashMap<isize, (i32, i32)>) {
    let hc = HICON(ci.handle as _);
    let (hx, hy) = *cache.entry(ci.handle).or_insert_with(|| {
        let mut ii = ICONINFO::default();
        if GetIconInfo(hc, &mut ii).is_ok() {
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(ii.hbmMask.into());
            }
            if !ii.hbmColor.is_invalid() {
                let _ = DeleteObject(ii.hbmColor.into());
            }
            (ii.xHotspot as i32, ii.yHotspot as i32)
        } else {
            (0, 0)
        }
    });
    let Ok(surf) = tex.cast::<IDXGISurface1>() else { return };
    let Ok(hdc) = surf.GetDC(false) else { return };
    let _ = DrawIconEx(hdc, ci.x - hx - origin.0, ci.y - hy - origin.1, hc, 0, 0, 0, None, DI_NORMAL);
    let _ = surf.ReleaseDC(None);
}
