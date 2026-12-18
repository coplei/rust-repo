//! Audio con WASAPI -> una sola pista AAC.
//!   - Sonido del sistema: lo que suena por los altavoces (juego, Discord, música) en modo loopback.
//!   - Micrófono: tu voz, con un filtro de ruido opcional (paso alto + puerta de ruido).
//! Windows convierte cada fuente a 48 kHz / 16 bits / estéreo (AUTOCONVERTPCM).
//! Un solo hilo lee las dos fuentes cada 10 ms, las coloca en la línea de tiempo de la
//! grabación según el reloj y las mezcla. La memoria usada está acotada (~150 ms de audio).

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use windows::core::{w, Result};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

use crate::recorder::{Shared, SharedWriter};

const RATE: u64 = 48_000;
const CH: usize = 2;
/// Si una fuente no entrega nada durante este tiempo (silencio), salta al presente.
const GAP: u64 = RATE / 10; // 100 ms
/// Si una fuente va por delante del reloj (deriva de su reloj interno), se descarta.
const AHEAD: u64 = RATE / 20; // 50 ms

struct Source {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    /// Posición (en fotogramas de audio) donde va la siguiente muestra de esta fuente.
    pos: u64,
    filter: Option<VoiceFilter>,
}

/// Entrada de audio de una grabación: una o dos fuentes.
pub struct AudioIn {
    sources: Vec<Source>,
}
unsafe impl Send for AudioIn {}

impl AudioIn {
    /// Abre las fuentes pedidas. Devuelve también un aviso si alguna falló.
    pub fn open(system: bool, mic: bool, mic_filter: bool) -> (Option<AudioIn>, Option<String>) {
        let mut sources = Vec::new();
        let mut warn = Vec::new();
        if system {
            match unsafe { open_source(false) } {
                Ok(s) => sources.push(s),
                Err(e) => warn.push(format!("sin sonido del sistema ({})", e.message().trim())),
            }
        }
        if mic {
            match unsafe { open_source(true) } {
                Ok(mut s) => {
                    if mic_filter {
                        s.filter = Some(VoiceFilter::new());
                    }
                    sources.push(s)
                }
                Err(e) => warn.push(format!("sin micrófono ({})", e.message().trim())),
            }
        }
        let warn = (!warn.is_empty()).then(|| warn.join(", "));
        ((!sources.is_empty()).then_some(AudioIn { sources }), warn)
    }

    pub fn run(mut self, writer: Arc<SharedWriter>, stream: u32, sh: Arc<Shared>) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            // prioridad de audio del programador multimedia de Windows (MMCSS)
            let mut task = 0u32;
            let mmcss = AvSetMmThreadCharacteristicsW(w!("Audio"), &mut task).ok();
            if mmcss.is_none() {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            }
            if let Err(e) = self.pump(&writer, stream, &sh) {
                *sh.warning.lock().unwrap() = Some(format!("el audio se detuvo: {}", e.message()));
            }
            for s in &self.sources {
                let _ = s.client.Stop();
            }
            if let Some(h) = mmcss {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
            CoUninitialize();
        }
    }

    unsafe fn pump(&mut self, writer: &SharedWriter, stream: u32, sh: &Shared) -> Result<()> {
        for s in &self.sources {
            s.client.Start()?;
        }
        let mut written: u64 = 0; // fotogramas ya enviados al codificador
        let mut mix: Vec<i32> = Vec::with_capacity((RATE as usize / 4) * CH); // desde `written`
        let mut out: Vec<i16> = Vec::with_capacity((RATE as usize / 4) * CH);
        let mut tmp: Vec<i16> = Vec::with_capacity(RATE as usize / 10 * CH);
        loop {
            let stopping = sh.stop.load(Ordering::Relaxed);
            let paused = sh.is_paused();
            let now = sh.now().as_nanos() as u64 * RATE / 1_000_000_000;

            for s in &mut self.sources {
                loop {
                    let next = s.capture.GetNextPacketSize()?;
                    if next == 0 {
                        break;
                    }
                    let mut data = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    s.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    let n = frames as usize;
                    if !paused && n > 0 {
                        if s.pos + GAP < now {
                            s.pos = now; // venía de un silencio sin datos
                        }
                        if s.pos <= now + AHEAD {
                            tmp.clear();
                            if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                                tmp.resize(n * CH, 0);
                            } else {
                                tmp.extend_from_slice(std::slice::from_raw_parts(data as *const i16, n * CH));
                            }
                            if let Some(f) = &mut s.filter {
                                f.process(&mut tmp);
                            }
                            // colocar en la mezcla (ignorando lo que ya se escribió)
                            let skip = written.saturating_sub(s.pos) as usize;
                            if skip < n {
                                let off = (s.pos + skip as u64 - written) as usize * CH;
                                let need = off + (n - skip) * CH;
                                if mix.len() < need {
                                    mix.resize(need, 0);
                                }
                                for (m, v) in mix[off..need].iter_mut().zip(&tmp[skip * CH..]) {
                                    *m += *v as i32;
                                }
                            }
                            s.pos += n as u64;
                        }
                    }
                    s.capture.ReleaseBuffer(frames)?;
                }
                // fuente en silencio (Windows no entrega nada): avanza sola
                if !paused && s.pos + GAP < now {
                    s.pos = now;
                }
            }

            if !paused || stopping {
                let ready = if stopping {
                    self.sources.iter().map(|s| s.pos).max().unwrap_or(written)
                } else {
                    self.sources.iter().map(|s| s.pos).min().unwrap_or(written)
                };
                let n = ready.saturating_sub(written) as usize;
                if n >= 480 || (stopping && n > 0) {
                    if mix.len() < n * CH {
                        mix.resize(n * CH, 0);
                    }
                    out.clear();
                    out.extend(mix[..n * CH].iter().map(|&v| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16));
                    mix.drain(..n * CH);
                    write(writer, stream, &out, &mut written)?;
                }
            }

            if stopping {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

unsafe fn open_source(mic: bool) -> Result<Source> {
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let dev = en.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole)?;
    let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
    let fmt = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: CH as u16,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * 4,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    if !mic {
        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    }
    client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &fmt, None)?; // búfer de 200 ms
    let capture: IAudioCaptureClient = client.GetService()?;
    Ok(Source { client, capture, pos: 0, filter: None })
}

unsafe fn write(writer: &SharedWriter, stream: u32, pcm: &[i16], pos: &mut u64) -> Result<()> {
    let bytes = (pcm.len() * 2) as u32;
    let buf = MFCreateMemoryBuffer(bytes)?;
    let mut p = std::ptr::null_mut();
    buf.Lock(&mut p, None, None)?;
    std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, p, bytes as usize);
    buf.Unlock()?;
    buf.SetCurrentLength(bytes)?;
    let frames = (pcm.len() / CH) as u64;
    let sample = MFCreateSample()?;
    sample.AddBuffer(&buf)?;
    sample.SetSampleTime((*pos * 10_000_000 / RATE) as i64)?;
    sample.SetSampleDuration((frames * 10_000_000 / RATE) as i64)?;
    writer.0.lock().unwrap().WriteSample(stream, &sample)?;
    *pos += frames;
    Ok(())
}

/// Añade la pista AAC (192 kbps) al archivo.
pub fn add_stream(writer: &IMFSinkWriter) -> Result<u32> {
    unsafe {
        let out = MFCreateMediaType()?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        out.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        out.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
        out.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CH as u32)?;
        out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
        let idx = writer.AddStream(&out)?;

        let inp = MFCreateMediaType()?;
        inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        inp.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        inp.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        inp.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
        inp.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CH as u32)?;
        inp.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        inp.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE as u32 * 4)?;
        writer.SetInputMediaType(idx, &inp, None)?;
        Ok(idx)
    }
}

// ---------------------------------------------------------------- filtro de voz

/// Filtro de ruido para el micrófono, pensado para costar casi nada de CPU:
///  1. Paso alto (~90 Hz): quita zumbidos, golpes en la mesa y ruido grave del ventilador.
///  2. Puerta de ruido: cuando no hablas, baja el micrófono a casi cero (teclado, ventilador,
///     ruido de fondo). Se abre rápido al hablar y se cierra suave tras una pausa.
pub struct VoiceFilter {
    hp_x: [f32; CH],
    hp_y: [f32; CH],
    gain: f32,
    open: bool,
    hold: u32, // muestras que quedan antes de empezar a cerrar
}

impl VoiceFilter {
    const HP_A: f32 = 0.98835; // RC / (RC + dt), corte en ~90 Hz a 48 kHz
    const OPEN: f32 = 0.0126 * 32768.0; // -38 dBFS (RMS)
    const CLOSE: f32 = 0.0063 * 32768.0; // -44 dBFS
    const HOLD: u32 = (RATE as u32 * 3) / 10; // 300 ms
    const FLOOR: f32 = 0.03; // -30 dB cuando está cerrada
    const ATTACK: f32 = 1.0 / (48.0 * 3.0); // abre en ~3 ms
    const RELEASE: f32 = 1.0 / (48.0 * 40.0); // cierra en ~120 ms

    pub fn new() -> Self {
        VoiceFilter { hp_x: [0.0; CH], hp_y: [0.0; CH], gain: Self::FLOOR, open: false, hold: 0 }
    }

    pub fn process(&mut self, pcm: &mut [i16]) {
        let frames = pcm.len() / CH;
        if frames == 0 {
            return;
        }
        // 1) paso alto y energía del bloque
        let mut energy = 0.0f64;
        let mut buf = [0f32; CH];
        for f in 0..frames {
            for c in 0..CH {
                let x = pcm[f * CH + c] as f32;
                let y = Self::HP_A * (self.hp_y[c] + x - self.hp_x[c]);
                self.hp_x[c] = x;
                self.hp_y[c] = y;
                buf[c] = y;
            }
            let mono = (buf[0] + buf[1]) * 0.5;
            energy += (mono * mono) as f64;
            pcm[f * CH] = buf[0].clamp(-32768.0, 32767.0) as i16;
            pcm[f * CH + 1] = buf[1].clamp(-32768.0, 32767.0) as i16;
        }
        let rms = (energy / frames as f64).sqrt() as f32;

        // 2) decidir abrir / cerrar (con histéresis y tiempo de espera)
        if rms >= Self::OPEN || (self.open && rms >= Self::CLOSE) {
            self.open = true;
            self.hold = Self::HOLD;
        } else if self.hold > frames as u32 {
            self.hold -= frames as u32;
        } else {
            self.hold = 0;
            self.open = false;
        }

        // 3) aplicar la ganancia con rampas suaves (sin chasquidos)
        let target = if self.open { 1.0 } else { Self::FLOOR };
        let rate = if self.open { Self::ATTACK } else { Self::RELEASE };
        for f in 0..frames {
            self.gain += (target - self.gain) * rate;
            if (self.gain - target).abs() < 1e-4 {
                self.gain = target;
            }
            for c in 0..CH {
                let v = pcm[f * CH + c] as f32 * self.gain;
                pcm[f * CH + c] = v as i16;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: f32, frames: usize) -> Vec<i16> {
        (0..frames)
            .flat_map(|i| {
                let v = (amp * 32767.0 * (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / 48_000.0).sin()) as i16;
                [v, v]
            })
            .collect()
    }

    fn rms(p: &[i16]) -> f32 {
        (p.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / p.len() as f64).sqrt() as f32
    }

    #[test]
    fn voz_pasa_ruido_se_corta() {
        let mut f = VoiceFilter::new();
        // ruido de fondo bajo (-55 dBFS): debe quedar casi en cero
        let mut quiet = tone(0.0018, 48_000);
        for chunk in quiet.chunks_mut(960) {
            f.process(chunk);
        }
        let q = rms(&quiet[48_000..]);
        // voz normal (-20 dBFS): debe pasar casi entera
        let mut loud = tone(0.1, 48_000);
        for chunk in loud.chunks_mut(960) {
            f.process(chunk);
        }
        let l = rms(&loud[9_600..]);
        let l_in = rms(&tone(0.1, 48_000));
        assert!(q < 3.0, "ruido residual demasiado alto: {q}");
        assert!(l > l_in * 0.9, "la voz se atenuó: {l} de {l_in}");
    }

    #[test]
    fn quita_continua() {
        let mut f = VoiceFilter::new();
        f.open = true;
        f.gain = 1.0;
        f.hold = u32::MAX;
        let mut dc = vec![8000i16; 48_000 * CH];
        for chunk in dc.chunks_mut(960) {
            f.process(chunk);
        }
        assert!(rms(&dc[40_000 * CH..]) < 50.0);
    }
}
