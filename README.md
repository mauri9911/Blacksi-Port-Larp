# Blacksi Port - Larp

Fork optimizado de [`gamingwithhomie/larp`](https://github.com/gamingwithhomie/larp) (`v1.2.0+`) para correr **GTA VI (Xbox Series X|S)** de forma nativa en PC con máximo rendimiento, estabilidad y **Multijugador Online/LAN integrado (Blacksi MP)**.

> **Última Release:** [`v3.6.0 (Larp v1.2.0 PGO + Blacksi MP)`](https://github.com/mauri9911/Blacksi-Port-Larp/releases/tag/v3.6.0)

---

## Optimizaciones propias de Blacksi Port

- **Compilación PGO + `dist` (`znver4`)**: Binario `larp.exe` compilado con `lto = "fat"`, `codegen-units = 1`, `target-cpu=znver4` y **Profile-Guided Optimization (`-C profile-use`)** perfilado en mundo abierto real (Series X).
- **`LARP_APU_ASYNC` (`crates/larp-hle/src/modules/apu.rs`)**: Pool dedicado de 4 threads (`larp-apu-0..3`) para `DECODE_OPUS`, `DECODE_CONVERT_OPUS` y `CONVERT_PCM` en orden FIFO estricto (activo por defecto; `LARP_APU_ASYNC=0` lo desactiva).
- **Coalescing en `heapfeed::send()` (`crates/larp-gpu/src/heapfeed.rs`)**: Fusiona copias contiguas `CopyUp` en la misma arena, reduciendo llamadas D3D12 `CopyBufferRegion` y overhead COM.
- **`safecopy` AVX2 `128 B/iter` (`crates/larp-gpu/src/safecopy.rs`)**: Reemplaza `rep movsb` por copias vectorizadas AVX2 + cola SSE2 con `vzeroupper` y cobertura VEH completa.
- **Integración Upstream `v1.2.0`**:
  - `RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES` en RayQuery (mayor FPS de Ray Tracing en GPU).
  - `RangeSet` lock-free, `shadow` AVX2, `slotfree` O(1), `watch` zero-alloc, `LARP_TEXTURE_AT_CACHE=1` y PSOs gráficos residentes (`LARP_KEEP_DRAWN_PIPELINES=1`).
  - Bypass de TAA interno cuando DLSS/FSR está activo, MFG Unlocker integrado (`2x`–`6x`), DualSense PS5 completo y `F10` Export/Import.

### Rendimiento verificado (Ryzen 5 7500X3D + RTX 5060 Ti 16 GB + NVMe)
- **Series X (NVMe, RT ON):** Media **`30.21 FPS`** | Mediana **`30.40 FPS`** | P1 **`26.50 FPS`** | CPU `preparing` **`5.09 ms`** | `copies` `0.00 ms` | **`0` crashes**.
- **Series S (NVMe, RT ON):** Mediana **`30.20 FPS`** | P10 **`29.70 FPS`** | Máx **`31.20 FPS`** | CPU `preparing` **`5.52 ms`** | **`0` crashes**.
- **Gameplay real (DLSS FG 3x):** `120–158 FPS` fluidos en interiores y exteriores.

---

## Blacksi MP — Multijugador Online / LAN (`mods/blacksi-mp` + `mods/blacksi-mp-server`)

### Servidor Dedicado (`blacksi-mp-server.exe` v1.0.0)
- **Arquitectura OneSync + SQLite WAL (`blacksi_mp.db`)**: Persistencia real en hilo asíncrono dedicado sin bloquear nunca el loop UDP de **`30 Hz`**.
- **Hasta 32 jugadores simultáneos** con etiquetado `ID <n>`, aviso instantáneo `BYE <n>` y query `STATUS` en vivo para el launcher.
- **Estado autoritativo del mundo:** Hora, clima, policía (`Q`), hasta **`64` autos + `64` NPCs** en radio de **`180 m`**, con envío de snapshot completo al entrar y **`RESTORE`** automático de última posición guardada.
- **Registro / Login con PIN:** Tabla `accounts` en SQLite con hash FNV-1a 64-bit (`AUTH_OK` / `AUTH_FAIL`) para proteger el nombre de cada jugador.
- **Modos de ejecución:**
  - VPS dedicado: `blacksi-mp-server.exe --vps --port 27960`
  - Host LAN: `blacksi-mp-server.exe`
  - Puente Cliente (lanzado automáticamente por `blacksi-launcher.exe`): `blacksi-mp-server.exe --connect <IP>:27960`

### Cliente Multijugador (`mods\blacksi_mp.dll`, sobre `viper v0.2.22`)
- **Red UDP autocontenida (`mods/blacksi-mp/src/net.rs`)** sobre `ws2_32.dll` (sin parches locales en `viper`).
- **Selector de Servidores + Lobby (`F5`):**
  - Cámara frontal cinematográfica (`450 ms`, `2.2 m`, FOV `42°`) + bloqueo de movimiento (`stand_still`) mientras personalizás **Nombre**, **PIN**, **Ropa**, **Zona de Spawn** y **Hora (Host)**.
  - **Starter Pack automático** al entrar al mapa: `$9,999,999`, todas las armas del juego (`9999` balas), salud al máximo y `10` armaduras.
- **Sincronización a `30 Hz`:** Velocidad real `(vx, vy, vz)` + `Gait::Blend`/`Sprint` + `turn_to` animado, autos compartidos, ropa de jugador y NPCs (`NO`), nametag nativo Scaleform con ping real del otro jugador (`Nombre [XXms]`).
- **HUD de Ping + Chat estilo SA-MP:** Ping propio fijo arriba a la izquierda (`Blacksi MP · Ping: XX ms`) + últimas 6 líneas de chat (`T` para escribir) + MOTD **`Blacksi MP Beta (v0.9.2)`**.
- **Controles:** Todas las teclas nativas (`WASD`, `F`, apuntar, disparar) intactas + **`F5`** Menú MP/Lobby, **`F4`** Emotes/Acciones rápidas, **`T`** Chat, **`Shift+F6`** Ir al otro jugador.

---

## Launcher y Mods (`launcher-app/` + `mods/`)

- **`blacksi-launcher.exe`**: Interfaz propia (WebView2) apuntando a `mauri9911/Blacksi-Port-Larp`. Configura automáticamente:
  - `LARP_AUDIO_LOCK=1`, `LARP_APU_ASYNC=1`, `LARP_KEEP_DRAWN_PIPELINES=1`, `LARP_TEXTURE_AT_CACHE=1`, `LARP_PIPELINE_WORKERS=10` (12+ hilos), `LARP_MFG_UNLOCKER=1` (NVIDIA) y caché NVMe (`C:\larp-cache`).
  - Lanza automáticamente el puente UDP en segundo plano hacia el servidor dedicado MP sin abrir ventanas extra.
- **Mods incluidos en `mods\`:**
  - `blacksi_mp.dll` — Multijugador Online/LAN completo.
  - `blacksi_bench.dll` — Telemetría y benchmarking nativo.

---

## Créditos
Basado en [`gamingwithhomie/larp`](https://github.com/gamingwithhomie/larp) y [`viper-community/viper`](https://github.com/viper-community/viper).
