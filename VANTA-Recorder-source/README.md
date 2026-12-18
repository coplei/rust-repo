# VANTA by BySpear · 3.1

![VANTA](docs/overlay.png)

Grabador de pantalla y capturas para Windows 10/11 (64 bits), escrito 100 % en Rust.
Es un solo `.exe` de unos 650 KB: no se instala, no pide cuentas y no usa internet.

## Empezar en 1 minuto
1. **Requisitos:** Windows 10 (versión 1703 o posterior) u 11, de 64 bits. Sirve cualquier PC de los últimos 10 años, aunque no tenga tarjeta gráfica.
2. Descomprime el `.zip` en una carpeta (por ejemplo, `Documentos\VANTA`). No lo abras desde dentro del zip.
3. Abre `VANTA.exe`. Si Windows avisa con «Windows protegió su PC», pulsa **Más información → Ejecutar de todas formas**. Sale porque el programa no tiene firma de pago, no porque tenga nada malo.
4. Aparece el overlay. Elige qué grabar y pulsa **Grabar**, o usa `Ctrl+Alt+R` en cualquier momento. Con `Alt+Z` lo abres y cierras.
5. Tus vídeos y capturas se guardan en `Vídeos\VANTA`.

**En PCs de gama baja:** viene a 30 fps y resolución «Auto», listo para usar. Si al terminar VANTA avisa de fotogramas perdidos, baja la resolución a «75 %», o la calidad a «Media» o «Baja». En juegos, mejor «ventana sin bordes» que «pantalla completa».

**Portátiles con gráfica integrada (Intel Iris Xe / UHD, AMD Radeon integrada):** la gráfica comparte la RAM y el trabajo con el juego, así que grabar siempre cuesta algunos FPS. Para notarlo lo menos posible:
- Graba a **30 fps**: es la mitad de trabajo que 60. Para comparar con OBS, compara los dos a los mismos FPS.
- Calidad **Media**, que pesa menos en disco y en RAM.
- Si el portátil tiene 8 GB, cierra el navegador mientras juegas: el emulador y la gráfica integrada ya usan casi toda la memoria.
- Conecta el cargador y usa el modo de energía «Máximo rendimiento».

**Si un vídeo se corta** (cierre forzado, batería agotada, suspensión, apagón): VANTA 3.1 guarda el vídeo por trozos. La próxima vez que abras VANTA, lo repara solo y avisa con «Se recuperó 1 vídeo». Los vídeos rotos de versiones anteriores (error `0xc00d36c4`) no se pueden recuperar así.

**Para quitarlo:**
1. En Ajustes, desactiva «Iniciar con Windows» si lo activaste.
2. Sal de la app desde la bandeja.
3. Borra `VANTA.exe` y la carpeta `%APPDATA%\VANTA`.

## Uso
Abre `VANTA.exe`. Se queda en la **bandeja del sistema** (junto al reloj) y se controla con atajos de teclado.

| Atajo (por defecto) | Acción |
|---|---|
| `Alt+Z` | Abrir o cerrar el overlay |
| `Ctrl+Alt+R` | Grabar o detener |
| `Ctrl+Alt+P` | Pausar o reanudar |
| `Ctrl+Alt+S` | Captura de pantalla |
| `Ctrl+Alt+A` | Captura de un área |

Para cambiar los atajos: overlay → ⚙ Ajustes → haz clic en un atajo y pulsa la combinación nueva (Esc cancela, Retroceso lo quita).

- **Overlay**: grabar, pausa, capturas, galería, y elegir qué grabar (monitor o área), calidad, FPS, resolución, cursor y audio.
- **Ventana clásica (ultraligera)**: la misma configuración con controles nativos de Windows. Se elige en Ajustes → Interfaz o desde el menú de la bandeja.
- **Indicador «● REC 00:00»** en la esquina mientras grabas. Ni el indicador ni el overlay salen en tus vídeos ni en tus capturas.
- Las capturas también se copian al portapapeles para pegarlas en Discord o WhatsApp.
- **Iniciar con Windows** (opcional): arranca oculto y listo para los atajos.
- Vídeos `VANTA_….mp4` (H.264 + AAC) y capturas `VANTA_Captura_….png`. Carpeta por defecto: `Vídeos\VANTA` (si venías del Grabador Ligero, se conserva tu carpeta).
- Ajustes en `%APPDATA%\VANTA\config.ini`. La primera vez se copian solos los del Grabador Ligero.

## Audio
Tres opciones que se combinan:

| Opción | Qué graba |
|---|---|
| **Sonido del sistema** | Todo lo que suena en tu PC: juego, música, y las voces de tus amigos en Discord |
| **Micrófono (tu voz)** | Tu micrófono predeterminado de Windows |
| **Filtro de ruido** | Solo con micrófono: corta el ruido de fondo (ventilador, teclado suave, zumbido) cuando no hablas, y quita los graves sordos |

- Sistema + micrófono = juego, amigos y tu voz.
- Solo micrófono = únicamente tu voz.
- Ninguno = vídeo sin audio.

El filtro es una puerta de ruido ligera (casi 0 % de CPU). No es una supresión por IA: si hablas mientras suena un ruido fuerte, ese ruido también se oye.

## PCs de gama baja y sin tarjeta gráfica
VANTA elige el codificador automáticamente al grabar:
- **Codificador por hardware** (NVIDIA NVENC, Intel QuickSync, que tienen casi todos los i3/i5 desde 2012, o AMD AMF): la CPU casi no trabaja.
- **Sin codificador por hardware**: entra en **modo ahorro**. Graba como mucho a 720p y 30 fps con el ajuste más rápido, y la conversión de color la sigue haciendo la gráfica integrada.
- Resolución «Auto» baja la resolución del vídeo cuando hace falta. «75 %» y «50 %» la bajan más en PCs muy justas.
- Si la pantalla no cambia, el fotograma no se vuelve a procesar.
- Si se pierden fotogramas, al terminar VANTA avisa y sugiere bajar FPS o resolución.

## Novedades de la 3.1 (tras probarla un amigo con i5-1335U, Iris Xe y 8 GB)
- **Vídeos que ya no se pierden.** Antes, si la grabación no se cerraba bien, el MP4 quedaba entero ilegible (error `0xc00d36c4`). Ahora es un MP4 fragmentado: todo lo grabado hasta el corte se conserva, y VANTA lo rehace como MP4 normal al abrirse (copia sin recodificar, ~1 s).
- **Menos impacto en el juego:**
  - La captura ya no pide prioridad alta en la GPU: en gráficas integradas, esa prioridad le quitaba tiempo al juego.
  - Sin cursor que pintar (p. ej. Free Fire en modo disparo), la imagen va directa al conversor. Es una copia de pantalla completa menos por fotograma (~1 GB/s menos de RAM a 1080p60) y un 30 % menos de motor 3D medido.
  - El codificador por hardware va en modo rápido y sin fotogramas B: en Intel QuickSync usa el bloque fijo de vídeo y no los núcleos que usa el juego.
- No se ha medido en un Iris Xe real. Lo medido aquí está en la tabla de abajo.

## Qué se ha optimizado en la 3.0
- **Ritmo de fotogramas exacto.** La captura ya no depende de la frecuencia del monitor: se copia la imagen justo cuando toca cada fotograma, con un temporizador de alta precisión. Con un monitor de 200 Hz la versión anterior perdía unos 27 de 700 fotogramas a 1080p60; ahora no pierde ninguno. Tampoco copia 200 imágenes por segundo para guardar 60.
- **Menos memoria de vídeo**: una sola textura de trabajo en vez de cuatro. A 1080p60 se pasa de 79 a 54 MB de memoria de GPU.
- **Prioridad multimedia** de Windows (MMCSS) para los hilos de vídeo y audio, y prioridad alta de GPU para la captura.
- **Capturas instantáneas**: se quitaron las esperas fijas. Se espera al compositor de Windows solo si el overlay estaba abierto.
- **UI más rápida**: un solo pincel reutilizado, el logo en caché y los iconos cargados del `.exe`.
- Después de grabar y al cerrar el overlay se devuelve la memoria a Windows.

## Medido en este equipo
Equipo de pruebas: i7-8700, GTX 1660 SUPER, monitor 1080p a 200 Hz, Windows 10.

| Prueba | Grabador Ligero 2.0 | VANTA 3.0 |
|---|---|---|
| Fotogramas perdidos, 1080p60 NVENC (12 s) | 27 de 702 | **0 de 703** |
| Fotogramas perdidos, 3 min 1080p60 + audio | — | **0 de 10 782** |
| Motor 3D de la GPU usado por VANTA, 1080p60 sin cursor (3.0 → 3.1) | — | 1,26 % → **0,87 %** |
| Grabación cortada a los 9 s (3.0 → 3.1) | — | ilegible → **8,4 s recuperados** |
| Memoria de GPU, 1080p60 | 79 MB | **54 MB** |
| De la tecla a la captura PNG guardada | ~80 ms | **16–31 ms** |
| Redibujar el overlay | — | ~3 ms |
| Arranque hasta estar listo | 53 ms | 43 ms |
| RAM en la bandeja, sin hacer nada | 7,0 MB | 6,7 MB |
| RAM grabando, 1080p60 NVENC | ~106 MB privada | ~106 MB privada (en 3 min sube de 106 a 108 MB, sin fugas) |
| CPU grabando, NVENC | < 1 % de un núcleo | < 1 % de un núcleo |
| CPU en modo ahorro, 720p30 | 7–11 % de un núcleo | 11–18 % de un núcleo |
| Desfase audio/vídeo, 3 min | — | 9 ms |

En modo ahorro la CPU varía según lo que se mueve en pantalla, y esta medición es ruidosa. VANTA 3.0 tampoco pierde fotogramas en ese modo (353 de 353), así que codifica más imágenes que antes.

**Gama baja simulada** (mismo equipo, VANTA limitado a 4 hilos como un i3, y en las pruebas «+ juego» un proceso ocupando 2 de esos hilos):

| Prueba | CPU | RAM | Perdidos |
|---|---|---|---|
| Modo ahorro 720p30 | 19 % de un núcleo | 132 MB | 0 de 442 |
| Modo ahorro 720p30 + juego | 12 % de un núcleo | 134 MB | 0 de 439 |
| Hardware 1080p60 + juego | < 1 % | 104 MB | 0 de 877 |

## Limitaciones conocidas
- **No probado en hardware de gama baja real** (i3, Intel UHD, 4 GB). La gama baja se simuló limitando los núcleos en el equipo de arriba, pero sus núcleos y su gráfica siguen siendo más rápidos que los de un i3 con Intel UHD. No hay cifras medidas en un i3 real.
- No funciona en Windows 7, en 8.1 ni en Windows 10 anterior a la versión 1703.
- No hay grabación de repetición instantánea (búfer de «los últimos 30 s»).
- El codificador no se elige a mano: VANTA usa el de hardware si existe y si no el de software.
- La prioridad de GPU no se ha probado con un juego exigente abierto.
- El filtro de voz se comprobó con el micrófono real cortando el ruido de fondo. Que la voz pase se comprobó con una prueba automática, no con una persona hablando.
- El overlay no se ve sobre juegos en **pantalla completa exclusiva**. Usa «ventana sin bordes» o los atajos, que funcionan siempre.
- Si otra app (NVIDIA, Discord, Steam…) ya usa un atajo, Ajustes lo marca en naranja para que elijas otro.
- SmartScreen puede avisar la primera vez porque el `.exe` no está firmado: «Más información → Ejecutar de todas formas».

## Línea de comandos (scripts y pruebas)
```
VANTA.exe --grabar <segundos> <archivo.mp4> [fps] [calidad 0-3] [x,y,ancho,alto]
```
Variables opcionales:
- `VANTA_AUDIO` = `sistema` | `mic` | `ambos` | `nada`
- `VANTA_SIN_FILTRO=1`
- `VANTA_SOFTWARE=1` fuerza el modo ahorro
- `VANTA_PERF=1` escribe tiempos en `%TEMP%\vanta_perf.log`

## Compilar
Requiere Rust (`stable-x86_64-pc-windows-gnu`) y MinGW-w64 (WinLibs) en el PATH, para `dlltool` y `windres`.
```
cargo build --release
cargo test --release
```
Si la ruta del proyecto es muy larga, usa `CARGO_TARGET_DIR` con una ruta corta. Los iconos se regeneran desde el logo con `assets/make_icons.ps1`.

## Código
| Archivo | Qué hace |
|---|---|
| `src/main.rs` | Arranque, instancia única, bucle de mensajes y modo de línea de comandos |
| `src/app.rs` | Núcleo: estado, grabación, capturas, atajos, bandeja, inicio con Windows |
| `src/overlay.rs` | Overlay con la paleta VANTA (Direct2D) |
| `src/classic.rs` | Ventana clásica ultraligera (controles Win32) |
| `src/indicator.rs` | Indicador REC y avisos en pantalla |
| `src/gfx.rs` | Dibujo 2D por software (Direct2D + DirectWrite) e iconos |
| `src/recorder.rs` | Captura DXGI, ritmo de fotogramas, NV12 en GPU, H.264 por hardware o modo ahorro |
| `src/audio.rs` | Audio del sistema y micrófono, mezcla, filtro de voz y AAC |
| `src/screenshot.rs` | Capturas PNG y portapapeles |
| `src/hotkeys.rs`, `src/config.rs` | Atajos globales y ajustes |
| `src/region.rs`, `src/monitors.rs` | Selector de área y lista de monitores |
| `build.rs`, `assets/` | Iconos, logo e información de versión del `.exe` |

Paleta: verde principal `#15DF36`, verde neón `#64FA4A`, verde profundo `#03A22F`, fondo `#000200`, superficie `#171A1D`, grafito `#4B4D50`, texto `#EEEEEE`, texto secundario `#A1A1A1`.

---

## English

Screen recorder and screenshot tool for Windows 10/11 (64-bit), written 100% in Rust.
A single ~650 KB `.exe`: no installer, no account, no internet connection used.

### Get started in 1 minute
1. **Requirements:** Windows 10 (version 1703+) or 11, 64-bit. Runs on any PC from the last 10 years, even without a dedicated GPU.
2. Unzip into a folder (e.g. `Documents\VANTA`). Don't run it from inside the zip.
3. Run `VANTA.exe`. If Windows shows "Windows protected your PC", click **More info → Run anyway** — that's because the binary isn't code-signed (which costs money), not because it does anything harmful.
4. The overlay appears. Pick what to record and hit **Record**, or use `Ctrl+Alt+R` anytime. `Alt+Z` opens/closes the overlay.
5. Videos and screenshots are saved to `Videos\VANTA`.

### Shortcuts (default)
| Shortcut | Action |
|---|---|
| `Alt+Z` | Open/close the overlay |
| `Ctrl+Alt+R` | Start/stop recording |
| `Ctrl+Alt+P` | Pause/resume |
| `Ctrl+Alt+S` | Screenshot |
| `Ctrl+Alt+A` | Capture an area |

All shortcuts are rebindable from the overlay's Settings. There's also a classic, ultra-light native-controls window (switchable in Settings → Interface), a "● REC" on-screen indicator while recording (never baked into the output), clipboard copy for screenshots, optional "Start with Windows", and three audio sources that combine (system sound, microphone, and a lightweight noise gate for the mic — not AI-based suppression).

### Low-end / integrated-GPU PCs
VANTA auto-picks a hardware encoder (NVENC / QuickSync / AMF) when available; without one it falls back to a software "saver mode" capped at 720p/30fps. Output resolution can be scaled down (Auto/75%/50%) and the pacing/encoder settings are tuned to cost as little CPU/GPU time as possible — see the measured numbers in the Spanish section above (`Medido en este equipo`) for exact figures (dropped-frame counts, GPU memory, CPU usage, RAM, encode latency); nothing here is invented, everything was benchmarked on real hardware.

### Known limitations
- Not yet tested on real low-end hardware (i3 / Intel UHD / 4 GB RAM) — low-end behavior above was *simulated* by limiting CPU cores on a faster test machine, so real i3/UHD numbers may differ.
- Doesn't run on Windows 7, 8.1, or Windows 10 before version 1703.
- No instant-replay / rolling buffer mode.
- Hardware vs. software encoder isn't user-selectable; VANTA picks automatically.
- The overlay doesn't render over games in **exclusive fullscreen** — use "borderless window" or the global shortcuts, which always work.
- Windows SmartScreen may warn on first run because the `.exe` isn't code-signed.

### Building from source
Requires Rust (`stable-x86_64-pc-windows-gnu`) and MinGW-w64 (WinLibs) on PATH (for `dlltool`/`windres`):
```
cargo build --release
cargo test --release
```

### Code layout
See the `Código` table above (Spanish section) — file names and their purpose are self-explanatory (`recorder.rs` = DXGI capture/encoding, `audio.rs` = audio mixing/noise gate, `overlay.rs`/`gfx.rs` = UI, `hotkeys.rs`/`config.rs` = shortcuts/settings, etc.).

### License
MIT — see [`LICENSE`](LICENSE).
