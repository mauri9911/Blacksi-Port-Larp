// Secret Americas | Blacksi Port - launcher: una ventana propia (WebView2) sin consola.
#![windows_subsystem = "windows"]

use serde_json::{json, Map, Value};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const NO_WINDOW: u32 = 0x0800_0000;
/// Indice de mods publicado en el repo; solo se instalan zips de este repo.
/// Qué versión está publicada en GitHub: launcher, victory.exe (sha256) y la release.
const MANIFEST: &str = "https://raw.githubusercontent.com/mauri9911/Blacksi-Port-Larp/main/release/manifest.json";
const SAVE_URL: &str = "https://github.com/mauri9911/Blacksi-Port/releases/download/save-prologo/partida-gtavi.zip";
const MOD_INDEX: &str = "https://raw.githubusercontent.com/mauri9911/Blacksi-Port-Larp/main/mods/index.json";
const MOD_URL_PREFIX: &str = "https://github.com/mauri9911/Blacksi-Port-Larp/";

enum UserEvent {
    Reply(String),
    Drag,
    Minimize,
    Close,
}

fn here() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
}
fn config_path() -> PathBuf {
    here().join("blacksi.json")
}

fn defaults() -> Value {
    let base = here();
    let pick = |rel: &str| {
        let p = base.join(rel);
        if p.exists() { p.to_string_lossy().into_owned() } else { String::new() }
    };
    json!({
        "GameExe": "",
        "Runtime": pick("bin\\larp.exe"),
        "DataRoot": base.to_string_lossy().into_owned(),
        "AgilityDir": pick("bin\\D3D12"),
        "StreamlineDir": pick("bin\\dlss"),
        "ViperExe": pick("viper-mods.exe"),
        "Console": "series-s", "Native1440p": false, "Upscaler": "quality", "DlssPreset": "k", "FrameGen": "off",
        "Fullscreen": true, "Af": "16", "Uncapped": true, "NoMotionBlur": true, "NoHeatHaze": true, "NoDecalDefrag": true,
        "Ambient": "1.2", "AmbientAir": "1.5",
        "ThinThreads": "auto", "WideThreads": "auto", "LandThreads": "auto", "BarMb": "auto",
        "Mnk": false, "LogLevel": "warn", "AutoEnter": false, "SkipIntro": true, "ExtraEnv": "", "ModsEnabled": true,
        "MpEnabled": false, "MpHost": false, "MpName": "", "MpPeer": "", "MpPort": "27960",
        "MpServer": "172.96.172.129:27960"
    })
}

fn load_config() -> Value {
    let mut c = defaults();
    if let Ok(text) = std::fs::read_to_string(config_path()) {
        // Tolera el BOM que deja PowerShell.
        if let Ok(Value::Object(saved)) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
            for (k, v) in saved {
                c[k] = v;
            }
        }
    }
    // Sin disco F: (otra PC): los datos del port van al lado del launcher.
    let root = s(&c, "DataRoot");
    if root.is_empty() || !Path::new(&root).ancestors().last().is_some_and(|d| d.exists()) {
        c["DataRoot"] = json!(here().join("data").to_string_lossy());
    }
    c
}

fn s(c: &Value, k: &str) -> String {
    match &c[k] {
        Value::String(v) => v.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}
fn b(c: &Value, k: &str) -> bool {
    c[k].as_bool().unwrap_or(false)
}

/// Lo que mide el launcher del equipo (una vez, por WMI, sin ventana).
fn hardware() -> Value {
    let script = "$c=Get-CimInstance Win32_Processor|Select -First 1;$v=Get-CimInstance Win32_VideoController;$g=($v|?{$_.Name -match 'NVIDIA'}|Select -First 1);if(-not $g){$g=($v|?{$_.Name -match 'Radeon RX|Arc'}|Select -First 1)};if(-not $g){$g=$v|Select -First 1};\
        $r=[math]::Round(((Get-CimInstance Win32_PhysicalMemory|Measure Capacity -Sum).Sum/1GB),0);\
        $vr=0;Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0*' -EA SilentlyContinue|?{$g -and $_.DriverDesc -eq $g.Name}|%{$m=$_.'HardwareInformation.qwMemorySize';if($m){$vr=[math]::Round($m/1GB,0)}};        @{cpu=$c.Name.Trim();cores=[int]$c.NumberOfCores;threads=[int]$c.NumberOfLogicalProcessors;gpu=$(if($g){$g.Name.Trim()}else{'N/D'});vram=$vr;ram=$r;drv=$(if($g){$g.DriverVersion}else{''});os=((Get-CimInstance Win32_OperatingSystem)|%{$_.Caption+' '+$_.BuildNumber})}|ConvertTo-Json -Compress";
    Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .creation_flags(NO_WINDOW)
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or_else(|| json!({"cpu": "N/D", "cores": 6, "gpu": "N/D", "ram": 16}))
}

/// La configuración que conviene para esta PC (botón "Configuración automática"): los ajustes a
/// cambiar y una explicación corta. Reglas medidas en dos PCs (7500X3D + 5060 Ti 16 GB y
/// 8700F + 5060 8 GB): los hilos del port van con los núcleos que le quedan libres al juego, y con
/// 8 GB de video o menos se baja el DLSS y no se usa Frame Generation (sin 30 fps de base no ayuda).
fn auto_config(hw: &Value) -> Value {
    let cores = hw["cores"].as_u64().unwrap_or(6);
    let ram = hw["ram"].as_u64().unwrap_or(16);
    let vram = hw["vram"].as_u64().unwrap_or(0);
    let gpu = hw["gpu"].as_str().unwrap_or("");
    let rtx = gpu.contains("RTX");
    let new_rtx = ["RTX 40", "RTX 50"].iter().any(|g| gpu.contains(g));
    let threads = cores.saturating_sub(2).clamp(2, 6).to_string();
    let big_vram = vram >= 12;
    let console = if big_vram && ram >= 32 && cores >= 8 { "series-x" } else { "series-s" };
    let upscaler = if !rtx { "off" } else if vram > 0 && vram <= 8 { "performance" } else if vram <= 12 { "balanced" } else { "quality" };
    let frame_gen = if new_rtx && big_vram { "2x" } else { "off" };
    let af = if vram > 0 && vram <= 8 { "4" } else { "16" };
    let why = format!(
        "{cores} núcleos → {threads} hilos por grupo; {} de video → {} y Frame Generation {}; {ram} GB de RAM → perfil {}.",
        if vram > 0 { format!("{vram} GB") } else { "memoria desconocida".into() },
        if rtx { format!("DLSS {upscaler}") } else { "sin DLSS (no es RTX)".into() },
        if frame_gen == "off" { "apagado" } else { "2x" },
        if console == "series-x" { "Series X" } else { "Series S" },
    );
    json!({
        "set": {
            "Console": console, "Native1440p": false, "Upscaler": upscaler, "DlssPreset": if rtx { "k" } else { "default" },
            "FrameGen": frame_gen, "Af": af, "Uncapped": true,
            "WideThreads": threads, "LandThreads": threads, "ThinThreads": threads,
        },
        "why": why,
    })
}

fn auto(v: String, fallback: u64) -> String {
    if v.is_empty() || v == "auto" { fallback.to_string() } else { v }
}

/// Las variables VICTORY_* del port para esta configuracion (la receta de BlacksiPort.ps1 v2.2.1).
fn port_env(c: &Value, hw: &Value) -> Map<String, Value> {
    let cores = hw["cores"].as_u64().unwrap_or(6);
    let ram = hw["ram"].as_u64().unwrap_or(16);
    let nvidia = hw["gpu"].as_str().unwrap_or("").contains("NVIDIA");
    let (workers, land) = if cores <= 4 { (4, 4) } else { (6, 8) };
    let root = s(c, "DataRoot");
    let game_dir = Path::new(&s(c, "GameExe")).parent().map(|p| p.display().to_string()).unwrap_or_default();
    let mut e = Map::new();
    let mut set = |k: &str, v: String| {
        e.insert(k.to_string(), Value::String(v));
    };
    for (k, v) in [
        ("VICTORY_D3D12_DRED", "0"), ("VICTORY_THIN", "1"), ("VICTORY_RELAY", "2"), ("VICTORY_RELAY_COPY", "1"),
        ("VICTORY_WIDE_BACK", "1"), ("VICTORY_CARD_REHASH_RUNS", "1"), ("VICTORY_JOIN_COPIES", "1"), ("VICTORY_CARD_STEPS", "2"),
        ("VICTORY_CARD_AWAKE", "0"), ("VICTORY_ASK_EARLY", "2"), ("VICTORY_CARD_BUFFERS_MIN_KB", "64"), ("VICTORY_INDIRECT_WINDOW", "1"),
        ("VICTORY_INDIRECT_BATCH", "2"), ("VICTORY_UPLOAD_AHEAD", "1"), ("VICTORY_SHOW_AFTER", "1"), ("VICTORY_MAP_THREADS", "1"),
        ("VICTORY_WC_NO_BACK", "1"), ("VICTORY_WC_NO_BACK_MIN_KB", "1024"), ("VICTORY_SOFT_VIEWS", "copies"),
        ("VICTORY_TEXTURE_POOL", "1"), ("VICTORY_RIPE_BLOCKS", "0"), ("VICTORY_TEXTURE_NO_WAIT", "1"),
        ("VICTORY_TEXTURE_STAGE_MS", "8"), ("VICTORY_LEVELS_ON_DEMAND", "0"),
        ("VICTORY_PRELUDE_UPLOADS", "1"), ("VICTORY_SHOW_NEW_LATER", "1"),
        ("VICTORY_TABLED_REREAD", "1"), ("VICTORY_QUEUE_HOST_TEXTURES", "0"), ("VICTORY_HEAP_SYNC_FIRST", "1"),
        ("VICTORY_SYNC_IN_PLACE", "1"), ("VICTORY_SPANS_QUICK", "1"), ("VICTORY_SYNC_FINE", "1"),
        ("VICTORY_HEAP_SYNC_AT_SUBMIT", "1"), ("VICTORY_FRESH_OPEN", "1"), ("VICTORY_EARLY_DEPTH", "1"),
        ("VICTORY_PIPELINE_BOOK", "1"), ("VICTORY_WIDE_SPIN", "200"), ("VICTORY_NT_COPY", "1"),
        ("VICTORY_COPY_PARALLEL_KB", "256"), ("VICTORY_WC_BAR", "1"), ("VICTORY_TEXSPK_PASS_MS", "4"),
        ("VICTORY_EARLY_TEXTURES_MS", "4"), ("VICTORY_RECHECK_SOON", "0"), ("VICTORY_PASSES_HOT", "1"),
        ("VICTORY_HELPER_PRIORITY", "1"), ("VICTORY_POOL_DISCARD", "1"), ("VICTORY_BURY_ASIDE", "1"),
        ("VICTORY_FILL_TITLE", "2"), ("VICTORY_PLACED_ORDER", "1"), ("VICTORY_LAND_SKIP", "1"),
        ("VICTORY_AMBIENT_SPECULAR", "1"),
        // Aire interior limitado a la luz de alrededor (de VIctory-Neo): sin rayos, el polvo
        // adentro de las casas se veía como puntos blancos. (VICTORY_AMBIENT_REFLECT desactivado
        // por defecto porque aplastaba los reflejos.)
        ("VICTORY_AMBIENT_ALPHA", "4"),
        // Reutilizar ventanas vivas más largas en la misma celda de 4 MiB (de VictoryX): ahorra VRAM/RAM.
        ("VICTORY_WINDOW_WITHIN", "1"),
    ] {
        set(k, v.to_string());
    }
    set("VICTORY_GAME_DIR", game_dir);
    set("VICTORY_CACHE_DIR", format!("{root}\\cache_fox"));
    set("VICTORY_DATA_DIR", format!("{root}\\data_fox"));
    set("VICTORY_TELEMETRY_FILE", format!("{root}\\state_fox\\telemetry.json"));
    set("VICTORY_POOL_DISCARD_BELOW_MB", if ram <= 18 { "5120" } else { "4096" }.into());
    set("VICTORY_THIN_THREADS", auto(s(c, "ThinThreads"), workers));
    set("VICTORY_WIDE_THREADS", auto(s(c, "WideThreads"), workers));
    set("VICTORY_JOIN_PARTS", auto(s(c, "WideThreads"), workers));
    set("VICTORY_LAND_THREADS", auto(s(c, "LandThreads"), land));
    set("VICTORY_WINDOWS_BAR_MB", auto(s(c, "BarMb"), if ram <= 18 { 512 } else { 4096 }));
    set("VICTORY_LOG", s(c, "LogLevel"));
    set("VICTORY_AMBIENT", s(c, "Ambient"));
    set("VICTORY_AMBIENT_AIR", s(c, "AmbientAir"));
    set("VICTORY_FULLSCREEN", if b(c, "Fullscreen") { "1" } else { "0" }.into());
    if !s(c, "AgilityDir").is_empty() {
        set("VICTORY_D3D12_AGILITY", s(c, "AgilityDir"));
    }
    if !s(c, "StreamlineDir").is_empty() {
        set("VICTORY_STREAMLINE_DIR", s(c, "StreamlineDir"));
    }
    if b(c, "SkipIntro") {
        // Los videos que no se repiten (logos, intro) se saltean (de Vael).
        set("VICTORY_SKIP_BINK", "1".into());
    }
    if b(c, "AutoEnter") {
        set("VICTORY_KEYS", "35:Enter,45:Enter,55:Enter,65:Enter,80:Enter".into());
    }
    // Las tareas del hilo de submit pasan primero en la cola de los hilos anchos (VIcky): +0.38 fps medido.
    set("VICTORY_WIDE_FIRST", "1".into());
    if s(c, "Af") != "off" {
        set("VICTORY_FORCE_AF", s(c, "Af"));
    }
    if b(c, "Uncapped") {
        set("VICTORY_FRAME_INTERVAL_MS", "0".into());
    }
    if b(c, "Native1440p") {
        set("VICTORY_NATIVE_1440P", "1".into());
    }
    let out: Vec<&str> = [("NoDecalDefrag", "02384a60fda6f2d0"), ("NoHeatHaze", "731a39171b568298"), ("NoMotionBlur", "51e19585b4753814")]
        .into_iter()
        .filter(|(k, _)| b(c, k))
        .map(|(_, h)| h)
        .collect();
    if !out.is_empty() {
        set("VICTORY_LEAVE_OUT", out.join(","));
    }
    // VICTORY_POOL_SMALL=0: medido en RTX 5060 Ti que =1 degrada copies 3.5x y copying back 4x.
    set("VICTORY_POOL_SMALL", "0".into());
    // La versión del port en el título de la ventana del juego.
    set("BLACKSI_VERSION", VERSION.into());
    let upscaler = s(c, "Upscaler");
    if upscaler == "off" || !nvidia {
        set("VICTORY_DLSS", "0".into());
        set("VICTORY_FRAMEGEN", "0".into());
    } else {
        // DLAA nunca en series-s.
        let mode = if upscaler == "dlaa" && s(c, "Console") == "series-s" { "quality".into() } else { upscaler };
        set("VICTORY_DLSS", "1".into());
        set("VICTORY_DLSS_MODE", mode);
        set("VICTORY_DLSS_PRESET", s(c, "DlssPreset"));
        let fg = s(c, "FrameGen");
        if fg == "off" {
            set("VICTORY_FRAMEGEN", "0".into());
        } else {
            set("VICTORY_FRAMEGEN", "1".into());
            set("VICTORY_FRAMEGEN_FRAMES", fg.trim_end_matches('x').into());
        }
    }
    if b(c, "Mnk") {
        let bind = Path::new(&s(c, "Runtime")).with_file_name("bindings.ini");
        if bind.exists() {
            set("VICTORY_MNK_BINDINGS", bind.display().to_string());
        }
    }
    // Variables extra del usuario: ganan sobre todo.
    for line in s(c, "ExtraEnv").lines() {
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if !k.is_empty() && k.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                set(k, v.trim().to_string());
            }
        }
    }
    e
}

fn launch(c: &Value, hw: &Value) -> Result<String, String> {
    let game = s(c, "GameExe");
    let runtime = s(c, "Runtime");
    if !Path::new(&game).exists() {
        return Err("Elegí el ejecutable del juego.".into());
    }
    if !Path::new(&runtime).exists() {
        return Err("Elegí el victory.exe del port.".into());
    }
    // Sin salida de audio el juego nunca vacía su cola de audio y frena en la carga (assert en
    // +0x4dcbc9d, Marvisak/VIctory#222): pasa con el audio solo por HDMI y el monitor apagado.
    if !has_audio_output() {
        return Err("No hay ninguna salida de audio activa (¿monitor HDMI apagado?). Sin audio el juego crashea en la carga: prendé el monitor o conectá auriculares/parlantes.".into());
    }
    let is_larp = runtime.to_ascii_lowercase().ends_with("larp.exe");
    let root = PathBuf::from(s(c, "DataRoot"));
    if is_larp {
        let larp_root = Path::new(&runtime).parent().and_then(Path::parent).unwrap_or(root.as_path());
        for d in ["cache", "data", "logs", "mods"] {
            let _ = std::fs::create_dir_all(larp_root.join(d));
        }
        let _ = Command::new("taskkill").args(["/f", "/im", "larp.exe"]).creation_flags(NO_WINDOW).output();
        let log = std::fs::File::create(larp_root.join("logs").join("play.log")).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&runtime);
        let console = s(c, "Console");
        let args = vec!["run", game.as_str(), "--console", console.as_str(), "--execute"];
        cmd.args(&args);
        cmd.current_dir(Path::new(&game).parent().unwrap_or(Path::new(".")));
        for (k, _) in std::env::vars() {
            if k.starts_with("LARP_") {
                cmd.env_remove(k);
            }
        }
        let bin_dir = Path::new(&runtime).parent().unwrap_or(larp_root);
        cmd.env("BLACKSI_VERSION", VERSION);
        let cache_dir = if Path::new("C:\\larp-cache").exists() { PathBuf::from("C:\\larp-cache") } else { larp_root.join("cache") };
        cmd.env("LARP_CACHE_DIR", cache_dir);
        cmd.env("LARP_DATA_DIR", larp_root.join("data"));
        cmd.env("LARP_DLSS_PATH", bin_dir.join("dlss"));
        cmd.env("LARP_FSR_PATH", bin_dir.join("fsr"));
        cmd.env("LARP_FRAME_RATE", if b(c, "Uncapped") { "60" } else { "30" });
        cmd.env("LARP_DISPLAY_MODE", if b(c, "Fullscreen") { "borderless" } else { "windowed" });
        cmd.env("LARP_NO_MODS", if b(c, "ModsEnabled") { "0" } else { "1" });
        cmd.env("LARP_AUDIO_LOCK", "1");
        cmd.env("LARP_APU_ASYNC", "1");
        cmd.env("LARP_KEEP_DRAWN_PIPELINES", "1");
        cmd.env("LARP_TEXTURE_AT_CACHE", "1");
        let mp_bridge = larp_root.join("blacksi-mp-server.exe");
        if mp_bridge.exists() {
            let vps = s(c, "MpServer");
            let target = if vps.is_empty() { "172.96.172.129:27960" } else { vps.as_str() };
            let _ = Command::new(&mp_bridge)
                .args(["--connect", target])
                .creation_flags(NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        if hw["gpu"].as_str().unwrap_or("").to_ascii_lowercase().contains("nvidia") {
            cmd.env("LARP_MFG_UNLOCKER", "1");
        }
        if hw["threads"].as_u64().unwrap_or(8) >= 12 {
            cmd.env("LARP_PIPELINE_WORKERS", "10");
        }
        if b(c, "AutoEnter") {
            let script = larp_root.join("auto_enter.txt");
            if !script.exists() {
                let _ = std::fs::write(&script, "35s press A 200\n45s press A 200\n55s press A 200\n65s press A 200\n80s press A 200\n");
            }
            cmd.env("LARP_INPUT_SCRIPT", script);
        }
        cmd.env("LARP_LOG", s(c, "LogLevel"));
        let out: Vec<&str> = [("NoDecalDefrag", "02384a60fda6f2d0"), ("NoHeatHaze", "731a39171b568298"), ("NoMotionBlur", "51e19585b4753814")]
            .into_iter()
            .filter(|(k, _)| b(c, k))
            .map(|(_, h)| h)
            .collect();
        if !out.is_empty() {
            cmd.env("LARP_LEAVE_OUT", out.join(","));
        }
        for line in s(c, "ExtraEnv").lines() {
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim();
                if !k.is_empty() && k.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                    cmd.env(k, v.trim());
                }
            }
        }
        cmd.stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?)).stderr(Stdio::from(log)).creation_flags(NO_WINDOW);
        cmd.spawn().map_err(|e| format!("No arrancó larp.exe: {e}"))?;
        return Ok(if b(c, "ModsEnabled") { "Lanzado Blacksi Port - Larp (con mods\\)".into() } else { "Lanzado Blacksi Port - Larp".into() });
    }
    for d in ["cache_fox", "data_fox", "state_fox"] {
        let _ = std::fs::create_dir_all(root.join(d));
    }
    let _ = Command::new("taskkill").args(["/f", "/im", "victory.exe"]).creation_flags(NO_WINDOW).output();
    let log = std::fs::File::create(root.join("ultima_corrida_fox.log")).map_err(|e| e.to_string())?;
    let viper = s(c, "ViperExe");
    let with_mods = b(c, "ModsEnabled") && !viper.is_empty() && Path::new(&viper).exists();
    // Con mods: viper-mods arma <juego>.viper con todo lo de <juego>\mods y se corre esa copia.
    let target = if with_mods {
        let out = Command::new(&viper).arg(&game).creation_flags(NO_WINDOW).output().map_err(|e| format!("VIper no arrancó: {e}"))?;
        if !out.status.success() {
            return Err(format!("VIper no pudo cargar los mods: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    } else {
        game.clone()
    };
    let mut cmd = Command::new(&runtime);
    cmd.args(["run", target.as_str(), "--console", s(c, "Console").as_str(), "--execute"]);
    if with_mods {
        // La copia de VIper tiene otro hash: así el port igual le aplica los parches de DLSS/1440p.
        cmd.env("VICTORY_VIPER_COPY", "1");
    }
    cmd.current_dir(Path::new(&game).parent().unwrap_or(Path::new(".")));
    for (k, _) in std::env::vars() {
        if k.starts_with("VICTORY_") {
            cmd.env_remove(k);
        }
    }
    for (k, v) in port_env(c, hw) {
        cmd.env(k, v.as_str().unwrap_or_default());
    }
    cmd.stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?)).stderr(Stdio::from(log)).creation_flags(NO_WINDOW);
    cmd.spawn().map_err(|e| format!("No arrancó: {e}"))?;
    Ok(if with_mods { "Lanzado con mods (VIper)".into() } else { "Lanzado".into() })
}

/// Si Windows tiene al menos una salida de audio presente (endpoints de render `{0.0.0...}`).
/// Si la consulta falla, se asume que sí, para no bloquear el lanzamiento por un error propio.
fn has_audio_output() -> bool {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", "@(Get-PnpDevice -Class AudioEndpoint -PresentOnly -Status OK -ErrorAction SilentlyContinue | ? { $_.InstanceId -like '*{0.0.0.00000000}*' }).Count"])
        .creation_flags(NO_WINDOW)
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().parse::<u32>().map_or(true, |n| n > 0),
        _ => true,
    }
}

fn ver_num(v: &str) -> Vec<u32> {
    v.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Compara el launcher y el victory.exe locales con el manifiesto publicado en GitHub.
fn verify(c: &Value) -> Result<Value, String> {
    use sha2::{Digest, Sha256};
    let m: Value = serde_json::from_slice(&http_get(MANIFEST)?).map_err(|e| e.to_string())?;
    let remote_launcher = m["launcher"].as_str().unwrap_or_default();
    let remote_victory = m["victory_sha256"].as_str().unwrap_or_default();
    let local_victory = std::fs::read(s(c, "Runtime"))
        .map(|b| Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect::<String>())
        .unwrap_or_default();
    Ok(json!({
        // Solo si la publicada es más nueva (así una compilación local no se "actualiza" para atrás).
        "launcher_ok": ver_num(remote_launcher) <= ver_num(VERSION),
        "launcher_remote": remote_launcher,
        "victory_ok": remote_victory.is_empty() || remote_victory == local_victory,
        "release": m["release"],
        "url": m["url"],
    }))
}

/// La marca de precarga: el SHA-256 del victory.exe con el que se hizo (otro exe = otra traducción).
fn precache_mark(c: &Value) -> (PathBuf, String) {
    use sha2::{Digest, Sha256};
    let sha = std::fs::read(s(c, "Runtime")).map(|b| Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect()).unwrap_or_default();
    (PathBuf::from(s(c, "DataRoot")).join("state_fox").join("precarga.txt"), sha)
}

fn precache_needed(c: &Value) -> bool {
    let (mark, sha) = precache_mark(c);
    std::fs::read_to_string(mark).map_or(true, |m| m.trim() != sha)
}

/// Precarga: traduce todos los shaders del juego (`victory shaders`) y arma de antemano las
/// pipelines que ya se usaron (`victory warm --used`), avisando el % a la ventana.
fn precache(c: &Value, hw: &Value, show: &dyn Fn(&str, u32)) -> Result<String, String> {
    use std::io::BufRead;
    let runtime = s(c, "Runtime");
    let game = s(c, "GameExe");
    let game_dir = Path::new(&game).parent().ok_or("Elegí el ejecutable del juego.")?.to_path_buf();
    let env = port_env(c, hw);
    let is_larp = runtime.to_ascii_lowercase().ends_with("larp.exe");
    let root = PathBuf::from(s(c, "DataRoot"));
    if is_larp {
        let larp_root = Path::new(&runtime).parent().and_then(Path::parent).unwrap_or(root.as_path());
        for d in ["cache", "data", "logs", "mods"] {
            let _ = std::fs::create_dir_all(larp_root.join(d));
        }
        let _ = Command::new("taskkill").args(["/f", "/im", "larp.exe"]).creation_flags(NO_WINDOW).output();
        let log = std::fs::File::create(larp_root.join("logs").join("play.log")).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&runtime);
        let console = s(c, "Console");
        let args = vec!["run", game.as_str(), "--console", console.as_str(), "--execute"];
        cmd.args(&args);
        cmd.current_dir(Path::new(&game).parent().unwrap_or(Path::new(".")));
        for (k, _) in std::env::vars() {
            if k.starts_with("LARP_") {
                cmd.env_remove(k);
            }
        }
        let bin_dir = Path::new(&runtime).parent().unwrap_or(larp_root);
        cmd.env("BLACKSI_VERSION", VERSION);
        let cache_dir = if Path::new("C:\\larp-cache").exists() { PathBuf::from("C:\\larp-cache") } else { larp_root.join("cache") };
        cmd.env("LARP_CACHE_DIR", cache_dir);
        cmd.env("LARP_DATA_DIR", larp_root.join("data"));
        cmd.env("LARP_DLSS_PATH", bin_dir.join("dlss"));
        cmd.env("LARP_FSR_PATH", bin_dir.join("fsr"));
        cmd.env("LARP_FRAME_RATE", if b(c, "Uncapped") { "60" } else { "30" });
        cmd.env("LARP_DISPLAY_MODE", if b(c, "Fullscreen") { "borderless" } else { "windowed" });
        cmd.env("LARP_NO_MODS", if b(c, "ModsEnabled") { "0" } else { "1" });
        cmd.env("LARP_AUDIO_LOCK", "1");
        cmd.env("LARP_APU_ASYNC", "1");
        cmd.env("LARP_KEEP_DRAWN_PIPELINES", "1");
        cmd.env("LARP_TEXTURE_AT_CACHE", "1");
        let mp_bridge = larp_root.join("blacksi-mp-server.exe");
        if mp_bridge.exists() {
            let vps = s(c, "MpServer");
            let target = if vps.is_empty() { "172.96.172.129:27960" } else { vps.as_str() };
            let _ = Command::new(&mp_bridge)
                .args(["--connect", target])
                .creation_flags(NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        if hw["gpu"].as_str().unwrap_or("").to_ascii_lowercase().contains("nvidia") {
            cmd.env("LARP_MFG_UNLOCKER", "1");
        }
        if hw["threads"].as_u64().unwrap_or(8) >= 12 {
            cmd.env("LARP_PIPELINE_WORKERS", "10");
        }
        if b(c, "AutoEnter") {
            let script = larp_root.join("auto_enter.txt");
            if !script.exists() {
                let _ = std::fs::write(&script, "35s press A 200\n45s press A 200\n55s press A 200\n65s press A 200\n80s press A 200\n");
            }
            cmd.env("LARP_INPUT_SCRIPT", script);
        }
        cmd.env("LARP_LOG", s(c, "LogLevel"));
        let out: Vec<&str> = [("NoDecalDefrag", "02384a60fda6f2d0"), ("NoHeatHaze", "731a39171b568298"), ("NoMotionBlur", "51e19585b4753814")]
            .into_iter()
            .filter(|(k, _)| b(c, k))
            .map(|(_, h)| h)
            .collect();
        if !out.is_empty() {
            cmd.env("LARP_LEAVE_OUT", out.join(","));
        }
        for line in s(c, "ExtraEnv").lines() {
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim();
                if !k.is_empty() && k.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                    cmd.env(k, v.trim());
                }
            }
        }
        cmd.stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?)).stderr(Stdio::from(log)).creation_flags(NO_WINDOW);
        cmd.spawn().map_err(|e| format!("No arrancó larp.exe: {e}"))?;
        return Ok(if b(c, "ModsEnabled") { "Lanzado Blacksi Port - Larp (con mods\\)".into() } else { "Lanzado Blacksi Port - Larp".into() });
    }
    for d in ["cache_fox", "data_fox", "state_fox"] {
        let _ = std::fs::create_dir_all(root.join(d));
    }
    // Todo lo que digan victory shaders/warm queda en precarga.log, para poder ver por qué falló.
    let log_path = root.join("precarga.log");
    let mut log = std::fs::File::create(&log_path).map_err(|e| format!("No pude crear {}: {e}", log_path.display()))?;
    let stages: [(&str, Vec<String>); 2] = [
        ("Traduciendo shaders", vec!["shaders".into(), game_dir.to_string_lossy().into()]),
        ("Preparando pipelines", vec!["warm".into(), "--used".into()]),
    ];
    for (i, (name, args)) in stages.iter().enumerate() {
        show(name, 0);
        let mut cmd = Command::new(&runtime);
        let err = log.try_clone().map_err(|e| e.to_string())?;
        cmd.args(args).current_dir(&game_dir).stdout(Stdio::piped()).stderr(err).creation_flags(NO_WINDOW);
        for (k, v) in &env {
            cmd.env(k, v.as_str().unwrap_or_default());
        }
        let mut child = cmd.spawn().map_err(|e| format!("No arrancó la precarga: {e}"))?;
        for line in std::io::BufReader::new(child.stdout.take().ok_or("sin salida")?).lines().map_while(Result::ok) {
            use std::io::Write;
            let _ = writeln!(log, "{line}");
            // "progress 37%" (shaders) o "1000 of 8357, 50 s" (pipelines).
            let pct = if let Some(p) = line.strip_prefix("progress ").and_then(|p| p.trim_end_matches('%').parse::<u32>().ok()) {
                Some(p)
            } else {
                line.split_once(" of ").and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.split(',').next()?.trim().parse::<f64>().ok()?)))
                    .map(|(a, b)| (a * 100.0 / b.max(1.0)) as u32)
            };
            if let Some(p) = pct {
                show(name, p.min(100));
            }
        }
        let ok = child.wait().map(|st| st.success()).unwrap_or(false);
        // Sin pipelines anotadas (primera vez de todas) warm no tiene nada que hacer: no es un error.
        if !ok && i == 0 {
            return Err(format!("La traducción de shaders falló; mirá {}", log_path.display()));
        }
        show(name, 100);
    }
    let (mark, sha) = precache_mark(c);
    std::fs::write(mark, sha).map_err(|e| e.to_string())?;
    Ok("Precarga lista".into())
}

/// Saca de un texto lo que identifica a la persona: la carpeta de usuario, su nombre y las IPs.
fn anonymize(t: &str) -> String {
    let mut t = t.to_string();
    if let Ok(home) = std::env::var("USERPROFILE") {
        t = t.replace(&home, "%USERPROFILE%");
    }
    if let Ok(user) = std::env::var("USERNAME").map(|u| u.trim().to_string()) {
        if user.len() > 2 {
            t = t.replace(&user, "<usuario>");
        }
    }
    // IPv4 a mano: cualquier a.b.c.d de números va como <ip>.
    let mut out = String::with_capacity(t.len());
    for word in t.split_inclusive(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let core = word.trim_end_matches(|c: char| !(c.is_ascii_digit() || c == '.'));
        let parts: Vec<_> = core.split('.').collect();
        if parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok()) {
            out.push_str("<ip>");
            out.push_str(&word[core.len()..]);
        } else {
            out.push_str(word);
        }
    }
    out
}

/// Los crashes nuevos de crashes.log (posteriores al último reporte visto) y la hora del último.
fn new_crashes(c: &Value) -> (Vec<String>, u64) {
    let root = PathBuf::from(s(c, "DataRoot"));
    let seen: u64 = std::fs::read_to_string(root.join("state_fox").join("reporte_visto.txt")).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    let log = std::fs::read_to_string(root.join("data_fox").join("7952987A").join("crashes.log")).unwrap_or_default();
    let lines: Vec<&str> = log.lines().collect();
    let (mut found, mut last) = (Vec::new(), seen);
    for (i, l) in lines.iter().enumerate() {
        if let Some(t) = l.strip_prefix("unix time ").and_then(|r| r.split(',').next()).and_then(|n| n.trim().parse::<u64>().ok()) {
            if t > seen {
                last = last.max(t);
                found.push(lines[i..lines.len().min(i + 8)].join("\n"));
            }
        }
    }
    // Los últimos 5 alcanzan (la primera vez puede haber decenas viejos).
    let skip = found.len().saturating_sub(5);
    (found.split_off(skip), last)
}

fn mark_reported(c: &Value) {
    let (_, last) = new_crashes(c);
    let _ = std::fs::write(PathBuf::from(s(c, "DataRoot")).join("state_fox").join("reporte_visto.txt"), last.to_string());
}

/// Un reporte anónimo para un issue de GitHub: PC, configuración, fps y los crashes/errores nuevos.
fn report(c: &Value, hw: &Value) -> Value {
    let (crashes, _) = new_crashes(c);
    let root = PathBuf::from(s(c, "DataRoot"));
    let tele = std::fs::read_to_string(root.join("state_fox").join("telemetry.json")).unwrap_or_default();
    let log = std::fs::read_to_string(root.join("ultima_corrida_fox.log")).unwrap_or_default();
    let mut warns: Vec<String> = Vec::new();
    for l in log.lines().filter(|l| l.contains("ERROR") || l.contains("exception") || l.contains("WARN")) {
        // Sin colores ANSI ni hora, así las repetidas se juntan.
        let clean: String = l.split('\u{1b}').map(|p| p.split_once('m').map_or(p, |x| x.1)).collect();
        let clean: String = clean.split_once("Z ").map_or(clean.as_str(), |x| x.1).trim().chars().take(220).collect();
        if !warns.contains(&clean) {
            warns.push(clean);
        }
    }
    let warns: Vec<_> = warns.into_iter().rev().take(25).collect();
    let keys = ["Console", "Upscaler", "DlssPreset", "FrameGen", "Uncapped", "Native1440p", "Fullscreen", "WideThreads", "LandThreads", "ThinThreads", "ModsEnabled"];
    let cfg: Vec<String> = keys.iter().map(|k| format!("{k}={}", c[*k])).collect();
    let (_, sha) = precache_mark(c);
    let st = |v: &Value| v.as_str().unwrap_or("?").to_string();
    let body = format!(
        "**PC**\n- CPU: {} ({} núcleos)\n- GPU: {} (driver {})\n- RAM: {} GB\n- {}\n\n**Blacksi Port**\n- launcher {VERSION}, victory.exe `{}`\n- {}\n- última telemetría: `{}`\n\n**Crashes nuevos ({})**\n```\n{}\n```\n\n**Avisos y errores de la última corrida**\n```\n{}\n```\n",
        st(&hw["cpu"]), hw["cores"], st(&hw["gpu"]), st(&hw["drv"]), hw["ram"], st(&hw["os"]),
        sha.get(..12).unwrap_or(""), cfg.join(", "), tele.trim(), crashes.len(), crashes.join("\n\n"), warns.join("\n")
    );
    let title = format!("[reporte] {} · {}{}", st(&hw["gpu"]), st(&hw["cpu"]), if crashes.is_empty() { "" } else { " · crash" });
    let fatal = log.lines().any(|l| l.contains("panicked") || l.contains("exception") || l.contains("FATAL"));
    json!({"title": anonymize(&title), "body": anonymize(&body), "crashes": crashes.len(), "fatal": fatal})
}

/// Deja en el escritorio un zip con el reporte anónimo y los logs (sin datos personales), para
/// mandarlo por WhatsApp/Discord; no hace falta cuenta de GitHub.
fn report_send(c: &Value, title: &str, body: &str) -> Result<Value, String> {
    mark_reported(c);
    let root = PathBuf::from(s(c, "DataRoot"));
    let tmp = std::env::temp_dir().join("blacksi_reporte");
    let _ = std::fs::remove_dir_all(&tmp);
    let dir = tmp.join("reporte-blacksi");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _ = std::fs::write(dir.join("reporte.txt"), format!("{title}

{body}"));
    let game_mods = mods_dir(c).unwrap_or_default();
    for (src, name) in [
        (root.join("ultima_corrida_fox.log"), "ultima_corrida.log"),
        (root.join("data_fox").join("7952987A").join("crashes.log"), "crashes.log"),
        (root.join("precarga.log"), "precarga.log"),
        (game_mods.join("blacksi-mp.log"), "blacksi-mp.log"),
    ] {
        if let Ok(b) = std::fs::read(&src) {
            // Los logs pueden ser enormes: alcanza con el final.
            let b = &b[b.len().saturating_sub(2_000_000)..];
            let _ = std::fs::write(dir.join(name), anonymize(&String::from_utf8_lossy(b)));
        }
    }
    let desk = std::env::var("USERPROFILE").map(|h| PathBuf::from(h).join("Desktop")).unwrap_or_else(|_| here());
    let out = desk.join("reporte-blacksi.zip");
    let _ = std::fs::remove_file(&out);
    let ok = Command::new("tar").arg("-a").arg("-cf").arg(&out).arg("-C").arg(&tmp).arg("reporte-blacksi").creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success());
    let _ = std::fs::remove_dir_all(&tmp);
    if !ok {
        return Err("No se pudo armar el zip del reporte.".into());
    }
    let _ = Command::new("explorer").arg(format!("/select,{}", out.display())).spawn();
    Ok(json!("Reporte guardado en el escritorio (reporte-blacksi.zip): mandáselo a Mauricio."))
}

/// Componentes que el port necesita y no se pueden poner en el zip: (nombre, URL oficial, SHA-256,
/// carpeta dentro del paquete, carpeta destino al lado del launcher, clave de la config).
const DEPS: [(&str, &str, &str, &str, &str, &str); 2] = [
    (
        "Agility SDK 1.619.6 (Microsoft)",
        "https://www.nuget.org/api/v2/package/Microsoft.Direct3D.D3D12/1.619.6",
        "08f0489281401aa430fc37322d6c3fc98a8025175aacd714c10d562f4963f1e9",
        "build/native/bin/x64",
        "deps/agility/x64",
        "AgilityDir",
    ),
    (
        "Streamline 2.14.16 (NVIDIA, DLSS)",
        "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
        "32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b",
        "bin/x64",
        "deps/streamline/bin/x64",
        "StreamlineDir",
    ),
];

/// Qué componentes faltan (su ruta en la config vacía o sin la DLL principal).
fn deps_missing(c: &Value) -> Vec<&'static str> {
    let main = |key: &str| if key == "AgilityDir" { "D3D12Core.dll" } else { "sl.interposer.dll" };
    DEPS.iter()
        .filter(|d| {
            let dir = s(c, d.5);
            dir.is_empty() || !Path::new(&dir).join(main(d.5)).exists()
        })
        .map(|d| d.0)
        .collect()
}

/// Baja los componentes que faltan desde sus fuentes oficiales, verifica el SHA-256, extrae lo
/// necesario al lado del launcher y anota las rutas en la config.
fn deps_install(show: &dyn Fn(&str)) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut cfg = load_config();
    let mut done = Vec::new();
    for (name, url, want, inner, dest, key) in DEPS {
        if !deps_missing(&cfg).contains(&name) {
            continue;
        }
        show(&format!("Bajando {name}…"));
        let bytes = http_get(url)?;
        let got: String = Sha256::digest(&bytes).iter().map(|x| format!("{x:02x}")).collect();
        if got != want {
            return Err(format!("{name}: el archivo bajado no coincide (SHA-256)."));
        }
        show(&format!("Instalando {name}…"));
        let tmp = std::env::temp_dir().join(format!("blacksi_dep_{key}"));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let pkg = tmp.join("pkg.zip");
        std::fs::write(&pkg, &bytes).map_err(|e| e.to_string())?;
        // tar.exe de Windows 10 abre zips (y los .nupkg, que son zips); solo la carpeta que sirve.
        let ok = Command::new("tar").arg("-xf").arg(&pkg).arg("-C").arg(&tmp).arg(inner).creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success());
        if !ok {
            return Err(format!("{name}: no se pudo descomprimir."));
        }
        let target = here().join(dest);
        let _ = std::fs::remove_dir_all(&target);
        std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        for entry in std::fs::read_dir(tmp.join(inner)).map_err(|e| e.to_string())?.flatten() {
            if entry.path().is_file() {
                std::fs::copy(entry.path(), target.join(entry.file_name())).map_err(|e| e.to_string())?;
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
        cfg[key] = json!(target.to_string_lossy());
        done.push(name);
    }
    std::fs::write(config_path(), serde_json::to_string_pretty(&cfg).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(if done.is_empty() { "Los componentes ya estaban instalados".into() } else { format!("Instalado: {}", done.join(" y ")) })
}

/// Baja la versión publicada, la descomprime y deja un .cmd que espera a que se cierre el launcher,
/// copia los archivos nuevos encima (blacksi.json, deps y data quedan) y lo vuelve a abrir.
fn self_update(release: &str) -> Result<String, String> {
    // Una sola vez por versión: si el reemplazo falló (el exe seguía en uso), no se reintenta en
    // cada arranque, que es un bucle; se avisa y se baja a mano.
    let tried = here().join("actualizacion_intentada.txt");
    if std::fs::read_to_string(&tried).is_ok_and(|v| v.trim() == release) {
        return Err(format!("La actualización a {release} no se pudo instalar sola (el launcher estaba en uso). Bajala de https://github.com/mauri9911/Blacksi-Port/releases/tag/{release}"));
    }
    let url = format!("https://github.com/mauri9911/Blacksi-Port/releases/download/{release}/BlacksiPort-{release}.zip");
    let bytes = http_get(&url)?;
    let tmp = std::env::temp_dir().join("blacksi_update");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let zip = tmp.join("u.zip");
    std::fs::write(&zip, &bytes).map_err(|e| e.to_string())?;
    let ok = Command::new("tar").arg("-xf").arg(&zip).arg("-C").arg(&tmp).creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success());
    let src = tmp.join(format!("BlacksiPort-{release}"));
    if !ok || !src.join("Blacksi Port.exe").exists() {
        return Err("No se pudo descomprimir la actualización.".into());
    }
    let _ = std::fs::write(&tried, release);
    let dst = here();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // Se cierran todas las copias del launcher (también un puente `--bridge` abierto aparte): con
    // cualquiera abierta, Windows no deja reemplazar el exe. Sin `/t`: este script lo abre el
    // launcher, y cerrar su árbol lo cerraba a él mismo antes de copiar nada (2.5.8 a 2.5.14).
    let script = format!(
        "@echo off\r\ntimeout /t 2 /nobreak >nul\r\ntaskkill /f /pid {pid} >nul 2>&1\r\ntaskkill /f /im \"Blacksi Port.exe\" >nul 2>&1\r\ntimeout /t 2 /nobreak >nul\r\nrobocopy \"{src}\" \"{dst}\" /E /R:10 /W:1 /XF blacksi.json actualizacion_intentada.txt >nul\r\nstart \"\" \"{exe}\"\r\n",
        pid = std::process::id(), src = src.display(), dst = dst.display(), exe = exe.display()
    );
    let cmd = tmp.join("actualizar.cmd");
    std::fs::write(&cmd, script).map_err(|e| e.to_string())?;
    Command::new("cmd").arg("/c").arg(&cmd).creation_flags(NO_WINDOW).spawn().map_err(|e| e.to_string())?;
    Ok(format!("Actualizando a {release}; el launcher se reabre solo."))
}

fn saves_dir(c: &Value) -> PathBuf {
    PathBuf::from(s(c, "DataRoot")).join("data_fox").join("7952987A").join("saves")
}

/// Guarda la carpeta de partidas en un zip (para pasarla a otra PC).
fn save_export(c: &Value) -> Result<String, String> {
    let src = saves_dir(c);
    if !src.exists() {
        return Err("Todavía no hay partidas guardadas.".into());
    }
    let Some(out) = rfd::FileDialog::new().set_file_name("partida-gtavi.zip").add_filter("zip", &["zip"]).save_file() else {
        return Err("Cancelado".into());
    };
    let ok = Command::new("tar").arg("-a").arg("-cf").arg(&out).arg("-C").arg(src.parent().unwrap()).arg("saves").creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success());
    if ok { Ok(format!("Partida guardada en {}", out.display())) } else { Err("No se pudo armar el zip.".into()) }
}

/// Reemplaza las partidas por las de un zip exportado; las actuales quedan en saves_backup_<hora>.
fn save_import(c: &Value) -> Result<String, String> {
    if running() {
        return Err("Cerrá el juego antes de importar una partida.".into());
    }
    let Some(zip) = rfd::FileDialog::new().add_filter("zip", &["zip"]).pick_file() else {
        return Err("Cancelado".into());
    };
    save_import_zip(c, &zip)
}

/// Baja la partida publicada (prólogo terminado) y la instala igual que Importar.
fn save_download(c: &Value) -> Result<String, String> {
    if running() {
        return Err("Cerrá el juego antes de instalar una partida.".into());
    }
    let bytes = http_get(SAVE_URL)?;
    let zip = std::env::temp_dir().join("blacksi_partida.zip");
    std::fs::write(&zip, bytes).map_err(|e| e.to_string())?;
    let r = save_import_zip(c, &zip);
    let _ = std::fs::remove_file(&zip);
    r
}

fn save_import_zip(c: &Value, zip: &Path) -> Result<String, String> {
    let dst = saves_dir(c);
    let parent = dst.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
    let tmp = parent.join("saves_import");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let ok = Command::new("tar").arg("-xf").arg(zip).arg("-C").arg(&tmp).creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success());
    if !ok || !tmp.join("saves").is_dir() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err("Ese zip no es una partida exportada desde el launcher.".into());
    }
    let mut backup = String::new();
    if dst.exists() {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let b = parent.join(format!("saves_backup_{secs}"));
        std::fs::rename(&dst, &b).map_err(|e| e.to_string())?;
        backup = format!(" (la anterior quedó en {})", b.display());
    }
    std::fs::rename(tmp.join("saves"), &dst).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(format!("Partida importada{backup}"))
}

fn mods_dir(c: &Value) -> Option<PathBuf> {
    let g = s(c, "GameExe");
    Path::new(&g).parent().filter(|_| !g.is_empty()).map(|p| p.join("mods"))
}

fn http_get(url: &str) -> Result<Vec<u8>, String> {
    let mut r = ureq::get(url).call().map_err(|e| e.to_string())?;
    r.body_mut().with_config().limit(512 << 20).read_to_vec().map_err(|e| e.to_string())
}

fn mod_list(c: &Value) -> Value {
    let (index, note) = match http_get(MOD_INDEX).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string())) {
        Ok(v) => (v, Value::Null),
        Err(e) => {
            let local = here().join("mods").join("index.json");
            let v = std::fs::read(&local).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({"mods": []}));
            (v, json!(format!("Sin conexión al índice ({e}); lista local.")))
        }
    };
    let dir = mods_dir(c);
    let mods: Vec<Value> = index["mods"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|mut m| {
            let id = m["id"].as_str().unwrap_or("").to_string();
            let d = if m["kind"].as_str() == Some("viper") { Some(here().join("viper")) } else { dir.clone() };
            let installed = d
                .as_ref()
                .and_then(|d| std::fs::read(d.join(format!("{id}.blacksi.json"))).ok())
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .map(|v| v["version"].clone())
                .unwrap_or(Value::Null);
            m["installed"] = installed;
            m
        })
        .collect();
    json!({"mods": mods, "note": note})
}

fn mod_install(c: &Value, m: &Value) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    // VIper (el cargador de mods) se instala al lado del launcher; los mods, en <juego>\mods.
    let tool = m["kind"].as_str() == Some("viper");
    let dir = if tool { here().join("viper") } else { mods_dir(c).ok_or("Elegí primero el ejecutable del juego.")? };
    let url = m["url"].as_str().unwrap_or("");
    if !url.starts_with(MOD_URL_PREFIX) {
        return Err("La URL del mod no es del repo de Blacksi Port.".into());
    }
    let bytes = http_get(url)?;
    if let Some(want) = m["sha256"].as_str() {
        let got: String = Sha256::digest(&bytes).iter().map(|x| format!("{x:02x}")).collect();
        if !got.eq_ignore_ascii_case(want) {
            return Err("El SHA-256 del mod no coincide.".into());
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = std::env::temp_dir().join("blacksi_mod.zip");
    std::fs::write(&zip, &bytes).map_err(|e| e.to_string())?;
    // tar.exe de Windows 10 abre zips.
    let ok = Command::new("tar").arg("-xf").arg(&zip).arg("-C").arg(&dir).creation_flags(NO_WINDOW).status().map(|s| s.success()).unwrap_or(false);
    let _ = std::fs::remove_file(&zip);
    if !ok {
        return Err("No se pudo descomprimir el mod.".into());
    }
    let id = m["id"].as_str().unwrap_or("mod");
    std::fs::write(dir.join(format!("{id}.blacksi.json")), m.to_string()).map_err(|e| e.to_string())?;
    if tool {
        // El launcher pasa a lanzar con mods a través de este VIper (la UI guarda la ruta).
        let exe = dir.join("viper-mods.exe");
        let mut cfg = load_config();
        cfg["ViperExe"] = json!(exe.to_string_lossy());
        cfg["ModsEnabled"] = json!(true);
        let _ = std::fs::write(config_path(), serde_json::to_string_pretty(&cfg).unwrap_or_default());
    }
    Ok(format!("{} instalado", m["name"].as_str().unwrap_or(id)))
}

fn mod_remove(c: &Value, m: &Value) -> Result<String, String> {
    let dir = if m["kind"].as_str() == Some("viper") { here().join("viper") } else { mods_dir(c).ok_or("Sin carpeta del juego.")? };
    for f in m["files"].as_array().cloned().unwrap_or_default() {
        if let Some(name) = f.as_str().filter(|n| !n.contains("..") && !n.contains(['/', '\\'])) {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }
    let _ = std::fs::remove_file(dir.join(format!("{}.blacksi.json", m["id"].as_str().unwrap_or(""))));
    Ok("Mod quitado".into())
}

/// Lo que el puente del multijugador necesita: puerto por internet, la PC del otro y el rol.
struct RelayCfg {
    port: u16,
    peer: String,
    host: bool,
    name: String,
}
static RELAY: std::sync::Mutex<Option<RelayCfg>> = std::sync::Mutex::new(None);

/// Donde el mod (dentro del juego) manda y recibe: el runtime solo lo deja hablar con la propia PC.
const BRIDGE_PORT: u16 = 27961;

fn relay_set(c: &Value) {
    let cfg = b(c, "MpEnabled").then(|| RelayCfg {
        port: s(c, "MpPort").parse().unwrap_or(27960),
        peer: s(c, "MpPeer"),
        host: b(c, "MpHost"),
        name: s(c, "MpName").chars().filter(|ch| !ch.is_control()).take(24).collect(),
    });
    *RELAY.lock().unwrap() = cfg;
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(relay_loop);
    });
}

/// El puente: lo que manda el mod por 127.0.0.1 sale hacia el otro jugador, y lo que llega del otro
/// va al mod. Cada segundo le recuerda al mod su rol (`R host` / `R guest`).
fn relay_loop() {
    use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
    let mut net: Option<(u16, UdpSocket)> = None;
    let local = UdpSocket::bind(("127.0.0.1", BRIDGE_PORT)).ok();
    if let Some(l) = &local {
        let _ = l.set_nonblocking(true);
    }
    let mut mod_addr: Option<SocketAddr> = None;
    let mut last_role = std::time::Instant::now() - std::time::Duration::from_secs(5);
    let mut buf = vec![0u8; 65536];
    loop {
        std::thread::sleep(std::time::Duration::from_millis(10));
        let (port, peer, host, name) = match RELAY.lock().unwrap().as_ref() {
            Some(c) => (c.port, c.peer.clone(), c.host, c.name.clone()),
            None => {
                net = None;
                continue;
            }
        };
        let Some(l) = local.as_ref() else { continue };
        if net.as_ref().is_none_or(|(p, _)| *p != port) {
            net = UdpSocket::bind(("0.0.0.0", port)).ok().map(|u| {
                let _ = u.set_nonblocking(true);
                (port, u)
            });
        }
        let Some((_, u)) = net.as_ref() else { continue };
        let peer_addr = if peer.contains(':') { peer.clone() } else { format!("{peer}:{port}") };
        let peer_addr = (!peer.is_empty()).then(|| peer_addr.to_socket_addrs().ok().and_then(|mut a| a.next())).flatten();
        // Del mod hacia el otro jugador.
        while let Ok((n, from)) = l.recv_from(&mut buf) {
            mod_addr = Some(from);
            if let Some(to) = peer_addr {
                let mut out = Vec::with_capacity(n + 5);
                out.extend_from_slice(b"BMP2 ");
                out.extend_from_slice(&buf[..n]);
                let _ = u.send_to(&out, to);
            }
        }
        // Del otro jugador hacia el mod.
        while let Ok((n, _)) = u.recv_from(&mut buf) {
            if let (Some(body), Some(to)) = (buf[..n].strip_prefix(b"BMP2 "), mod_addr) {
                let _ = l.send_to(body, to);
            }
        }
        if let Some(to) = mod_addr.filter(|_| last_role.elapsed().as_secs() >= 1) {
            last_role = std::time::Instant::now();
            let _ = l.send_to(format!("R {} {name}", if host { "host" } else { "guest" }).as_bytes(), to);
        }
    }
}

/// Las IPv4 de esta PC (para pasarle al otro).
fn local_ips() -> Vec<String> {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", "(Get-NetIPAddress -AddressFamily IPv4 | ?{$_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*'}).IPAddress"])
        .creation_flags(NO_WINDOW)
        .output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

fn running() -> bool {
    Command::new("tasklist")
        .args(["/fi", "imagename eq victory.exe", "/nh"])
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("victory.exe"))
        .unwrap_or(false)
}

/// Un pedido de la pagina: {id, cmd, args}. La respuesta vuelve por `window.__reply(id, ok, data)`.
fn handle(msg: &str, hw: &Value, proxy: &EventLoopProxy<UserEvent>) {
    let Ok(req) = serde_json::from_str::<Value>(msg) else { return };
    let id = req["id"].as_u64().unwrap_or(0);
    let cmd = req["cmd"].as_str().unwrap_or("").to_string();
    let args = req["args"].clone();
    match cmd.as_str() {
        "drag" => return drop(proxy.send_event(UserEvent::Drag)),
        "minimize" => return drop(proxy.send_event(UserEvent::Minimize)),
        "close" => return drop(proxy.send_event(UserEvent::Close)),
        _ => {}
    }
    let hw = hw.clone();
    let proxy = proxy.clone();
    // Fuera del hilo de la ventana: dialogos, red y procesos no la traban.
    std::thread::spawn(move || {
        let c = &args["config"];
        let result: Result<Value, String> = match cmd.as_str() {
            "init" => {
                let c = load_config();
                relay_set(&c);
                Ok(json!({"config": c, "hw": hw, "version": VERSION}))
            }
            "save" => {
                relay_set(c);
                std::fs::write(config_path(), serde_json::to_string_pretty(c).unwrap_or_default()).map(|_| json!("Guardado")).map_err(|e| e.to_string())
            }
            "ips" => Ok(json!(local_ips())),
            "auto_config" => Ok(auto_config(&hw)),
            "verify" => verify(c),
            "self_update" => self_update(args["release"].as_str().unwrap_or_default()).map(Value::String),
            "save_export" => save_export(c).map(Value::String),
            "save_download" => save_download(c).map(Value::String),
            "save_import" => save_import(c).map(Value::String),
            "deps_missing" => Ok(json!(deps_missing(&load_config()))),
            "deps_install" => {
                let px = proxy.clone();
                let show = move |t: &str| {
                    let _ = px.send_event(UserEvent::Reply(format!("window.__deps&&window.__deps({})", json!(t))));
                };
                deps_install(&show).map(Value::String)
            }
            "report" => Ok(report(c, &hw)),
            "report_send" => report_send(c, args["title"].as_str().unwrap_or("reporte"), args["body"].as_str().unwrap_or("")),
            "report_skip" => {
                mark_reported(c);
                Ok(json!("ok"))
            }
            "precache_needed" => Ok(json!(precache_needed(c))),
            "precache" => {
                let px = proxy.clone();
                let show = move |stage: &str, pct: u32| {
                    let _ = px.send_event(UserEvent::Reply(format!("window.__precache&&window.__precache({},{pct})", json!(stage))));
                };
                precache(c, &hw, &show).map(Value::String)
            }
            "pick" => {
                let d = rfd::FileDialog::new();
                let picked = if args["folder"].as_bool().unwrap_or(false) {
                    d.pick_folder()
                } else {
                    d.add_filter(args["label"].as_str().unwrap_or("exe"), &["exe"]).pick_file()
                };
                Ok(picked.map(|p| json!(p.display().to_string())).unwrap_or(Value::Null))
            }
            "env" => Ok(Value::Object(port_env(c, &hw))),
            "launch" => {
                let _ = std::fs::write(config_path(), serde_json::to_string_pretty(c).unwrap_or_default());
                launch(c, &hw).map(Value::String)
            }
            "mods" => Ok(mod_list(c)),
            "install" => mod_install(c, &args["mod"]).map(Value::String),
            "remove" => mod_remove(c, &args["mod"]).map(Value::String),
            "telemetry" => {
                let p = Path::new(&s(c, "DataRoot")).join("state_fox").join("telemetry.json");
                let t = std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
                Ok(json!({"running": running(), "t": t}))
            }
            other => Err(format!("comando desconocido: {other}")),
        };
        let (ok, data) = match result {
            Ok(v) => (true, v),
            Err(e) => (false, json!(e)),
        };
        let _ = proxy.send_event(UserEvent::Reply(format!("window.__reply({id},{ok},{data})")));
    });
}

fn main() {
    // `--launch`: arranca el juego con blacksi.json sin abrir la ventana (mediciones, accesos directos).
    // `--report`: muestra el reporte anónimo que se mandaría (para revisarlo).
    if std::env::args().any(|a| a == "--report") {
        let r = report(&load_config(), &hardware());
        let _ = std::fs::write(config_path().with_file_name("reporte.txt"), format!("{}

{}", r["title"].as_str().unwrap_or(""), r["body"].as_str().unwrap_or("")));
        return;
    }
    // `--precache`: la precarga sin ventana, con el % por consola.
    if std::env::args().any(|a| a == "--precache") {
        let c = load_config();
        let r = precache(&c, &hardware(), &|st: &str, p: u32| {
            let _ = std::fs::write(config_path().with_file_name("precarga_progreso.txt"), format!("{st} {p}%"));
        });
        let _ = std::fs::write(config_path().with_file_name("precarga_progreso.txt"), format!("{r:?}"));
        return;
    }
    // `--bridge`: solo el puente del multijugador (sin ventana), con blacksi.json.
    if std::env::args().any(|a| a == "--bridge") {
        relay_set(&load_config());
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }
    // `--install-deps`: baja e instala el Agility SDK y Streamline sin ventana.
    if std::env::args().any(|a| a == "--install-deps") {
        let r = deps_install(&|t: &str| println!("{t}"));
        let _ = std::fs::write(config_path().with_file_name("deps_result.txt"), format!("{r:?}"));
        return;
    }
    if std::env::args().any(|a| a == "--launch") {
        let c = load_config();
        if let Err(e) = launch(&c, &hardware()) {
            let _ = std::fs::write(config_path().with_file_name("launch_error.txt"), e);
        }
        return;
    }
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title(format!("Secret Americas | Blacksi Port {VERSION}"))
        .with_inner_size(tao::dpi::LogicalSize::new(1120.0, 700.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(960.0, 620.0))
        .with_decorations(false)
        .with_window_icon(tao::window::Icon::from_rgba(include_bytes!("../assets/icon64.rgba").to_vec(), 64, 64).ok())
        .build(&event_loop)
        .expect("ventana");
    let hw = hardware();
    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new()
        .with_html(include_str!("../ui/index.html"))
        .with_devtools(cfg!(debug_assertions))
        .with_ipc_handler(move |req| handle(req.body(), &hw, &ipc_proxy))
        .build(&window)
        .expect("WebView2");

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Reply(js)) => {
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UserEvent::Drag) => {
                let _ = window.drag_window();
            }
            Event::UserEvent(UserEvent::Minimize) => window.set_minimized(true),
            Event::UserEvent(UserEvent::Close) | Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *flow = ControlFlow::Exit,
            _ => {}
        }
    });
}
