//! Blacksi MP Dedicated Server v1.0.0 (OneSync-style + SQLite WAL)
//!
//! - En VPS (`--vps --port 27960`):
//!   * Escucha UDP 0.0.0.0:27960 a 30+ Hz sin bloqueos.
//!   * Hilo asincrono de SQLite WAL (`blacksi_mp.db`) para persistencia real de jugadores y mundo.
//!   * Mantiene estado autoritativo en memoria de jugadores conectados (posicion, rumbo, outfit, ping).
//!   * Responde PING/PONG instantaneo y asigna roles host/guest automaticamente.
//!
//! - En PC cliente (`--connect IP:PUERTO`):
//!   * Puente UDP silencioso 127.0.0.1:27961 <-> VPS:27960 (lanzado por blacksi-launcher.exe).

use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const BRIDGE_PORT: u16 = 27961;
const DEFAULT_LAN_PORT: u16 = 27960;

#[derive(Clone, Default)]
struct PlayerState {
    name: String,
    x: f32,
    y: f32,
    z: f32,
    heading: f32,
    outfit: String,
    money: i64,
}

enum DbCmd {
    SavePlayer(PlayerState),
    LoadPlayer { name: String, addr: SocketAddr },
    Auth { name: String, pin_hash: String, addr: SocketAddr },
    SaveWorld { hour: u32, minute: u32, weather: String },
}

enum DbReply {
    Loaded(SocketAddr, PlayerState),
    AuthOk(SocketAddr, &'static str),
    AuthFail(SocketAddr),
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn spawn_db_worker(db_path: &str) -> (mpsc::Sender<DbCmd>, mpsc::Receiver<DbReply>) {
    let path = db_path.to_string();
    let (tx, rx) = mpsc::channel::<DbCmd>();
    let (res_tx, res_rx) = mpsc::channel::<DbReply>();
    std::thread::spawn(move || {
        let conn = match Connection::open(&path) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[DB] Error abriendo {path}: {e}");
                return;
            }
        };
        let _ = conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS players (
                 name TEXT PRIMARY KEY,
                 x REAL NOT NULL,
                 y REAL NOT NULL,
                 z REAL NOT NULL,
                 heading REAL NOT NULL,
                 outfit TEXT NOT NULL DEFAULT '',
                 money INTEGER NOT NULL DEFAULT 9999999,
                 last_seen INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS accounts (
                 name TEXT PRIMARY KEY,
                 pin_hash TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS world_state (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 hour INTEGER NOT NULL DEFAULT 15,
                 minute INTEGER NOT NULL DEFAULT 0,
                 weather TEXT NOT NULL DEFAULT '0 0 0',
                 updated_at INTEGER NOT NULL
             );",
        );
        println!("[DB] SQLite WAL listo en {path}");
        while let Ok(cmd) = rx.recv() {
            let ts = unix_now();
            match cmd {
                DbCmd::SavePlayer(p) => {
                    if p.name.is_empty() {
                        continue;
                    }
                    let _ = conn.execute(
                        "INSERT INTO players (name, x, y, z, heading, outfit, money, last_seen)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                         ON CONFLICT(name) DO UPDATE SET
                           x=excluded.x, y=excluded.y, z=excluded.z,
                           heading=excluded.heading, outfit=excluded.outfit,
                           money=excluded.money, last_seen=excluded.last_seen",
                        params![p.name, p.x, p.y, p.z, p.heading, p.outfit, p.money, ts],
                    );
                }
                DbCmd::LoadPlayer { name, addr } => {
                    let row = conn.query_row(
                        "SELECT x, y, z, heading, outfit, money FROM players WHERE name = ?1",
                        params![name],
                        |r| {
                            Ok(PlayerState {
                                name: name.clone(),
                                x: r.get(0)?,
                                y: r.get(1)?,
                                z: r.get(2)?,
                                heading: r.get(3)?,
                                outfit: r.get(4)?,
                                money: r.get(5)?,
                            })
                        },
                    );
                    if let Ok(p) = row {
                        let _ = res_tx.send(DbReply::Loaded(addr, p));
                    }
                }
                DbCmd::Auth { name, pin_hash, addr } => {
                    let existing: Result<String, _> = conn.query_row(
                        "SELECT pin_hash FROM accounts WHERE name = ?1",
                        params![name],
                        |r| r.get(0),
                    );
                    match existing {
                        Ok(stored) if stored == pin_hash => {
                            let _ = res_tx.send(DbReply::AuthOk(addr, "login"));
                        }
                        Ok(_) => {
                            let _ = res_tx.send(DbReply::AuthFail(addr));
                        }
                        Err(_) => {
                            let _ = conn.execute(
                                "INSERT INTO accounts (name, pin_hash, created_at) VALUES (?1, ?2, ?3)",
                                params![name, pin_hash, ts],
                            );
                            let _ = res_tx.send(DbReply::AuthOk(addr, "registered"));
                        }
                    }
                }
                DbCmd::SaveWorld { hour, minute, weather } => {
                    let _ = conn.execute(
                        "INSERT INTO world_state (id, hour, minute, weather, updated_at)
                         VALUES (1, ?1, ?2, ?3, ?4)
                         ON CONFLICT(id) DO UPDATE SET
                           hour=excluded.hour, minute=excluded.minute,
                           weather=excluded.weather, updated_at=excluded.updated_at",
                        params![hour, minute, weather, ts],
                    );
                }
            }
        }
    });
    (tx, res_rx)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut connect_to: Option<String> = None;
    let mut lan_port: u16 = DEFAULT_LAN_PORT;
    let mut vps_mode = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--connect" | "-c" => {
                if let Some(v) = args.get(i + 1) {
                    connect_to = Some(v.clone());
                    i += 1;
                }
            }
            "--port" | "-p" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                    lan_port = v;
                    i += 1;
                }
            }
            "--vps" => vps_mode = true,
            _ => {}
        }
        i += 1;
    }

    if vps_mode {
        run_vps(lan_port);
    } else if let Some(remote) = connect_to {
        run_guest(&remote);
    } else {
        run_host(lan_port);
    }
}

fn run_vps(port: u16) {
    let (db_tx, db_rx) = spawn_db_worker("blacksi_mp.db");
    let sock = UdpSocket::bind(("0.0.0.0", port)).expect("No se pudo abrir puerto UDP del VPS");
    sock.set_nonblocking(true).unwrap();
    println!("====================================================");
    println!("  Blacksi MP Dedicated Server v1.0.0 (OneSync + SQLite WAL)");
    println!("  Escuchando en 0.0.0.0:{port}");
    println!("====================================================");

    let mut peers: Vec<(u32, SocketAddr, Instant)> = Vec::new();
    let mut next_id: u32 = 1;
    let mut states: HashMap<SocketAddr, PlayerState> = HashMap::new();
    let mut vehicles: HashMap<u64, (String, Instant)> = HashMap::new();
    let mut peds: HashMap<u64, (String, Instant)> = HashMap::new();
    let mut drops: HashMap<u64, (String, Instant)> = HashMap::new();
    let mut last_role = Instant::now() - Duration::from_secs(10);
    let mut last_save = Instant::now();
    let mut world_hour: u32 = 15;
    let mut world_min: u32 = 0;
    let mut world_weather = String::from("0 0 0");
    let mut world_wanted: u32 = 0;
    let mut buf = [0u8; 65535];

    loop {
        let mut did_work = false;
        while let Ok((n, from)) = sock.recv_from(&mut buf) {
            did_work = true;
            // Consulta liviana de estado para el launcher (no registra al remitente como jugador)
            if buf[..n].starts_with(b"STATUS") {
                let names: Vec<String> = peers
                    .iter()
                    .filter_map(|(_, a, _)| states.get(a).map(|s| s.name.clone()))
                    .collect();
                let resp = format!("STATUS {} {}\n", peers.len(), names.join(","));
                let _ = sock.send_to(resp.as_bytes(), from);
                continue;
            }
            let now = Instant::now();
            let sender_id = if let Some((id, _, t)) = peers.iter_mut().find(|(_, a, _)| *a == from) {
                *t = now;
                *id
            } else {
                if peers.len() >= 32 {
                    continue;
                }
                let id = next_id;
                next_id = next_id.wrapping_add(1).max(1);
                let role = if peers.is_empty() { "host" } else { "guest" };
                peers.push((id, from, now));
                states.entry(from).or_insert_with(|| PlayerState {
                    name: format!("Player_{id}"),
                    money: 9_999_999,
                    ..Default::default()
                });
                println!("[VPS] Jugador #{id} conectado: {from} (rol={role}, total={}/32)", peers.len());
                let _ = sock.send_to(format!("R {role}\n").as_bytes(), from);
                // Enviar snapshot autoritativo del mundo (hora, clima, policia, autos, NPCs) al entrar
                let mut snap = format!("T {world_hour} {world_min}\nW {world_weather}\nQ {world_wanted}\n");
                for (line, _) in vehicles.values().take(64) {
                    snap.push_str(line);
                    snap.push('\n');
                }
                for (line, _) in peds.values().take(64) {
                    snap.push_str(line);
                    snap.push('\n');
                }
                for (line, _) in drops.values().take(32) {
                    snap.push_str(line);
                    snap.push('\n');
                }
                let _ = sock.send_to(snap.as_bytes(), from);
                id
            };
            // Parseo rapido sin bloquear: PING/PONG + estado autoritativo (jugadores, autos, NPCs, policia)
            if let Ok(s) = std::str::from_utf8(&buf[..n]) {
                let st = states.entry(from).or_default();
                for line in s.lines() {
                    if let Some(ts) = line.strip_prefix("PING ") {
                        let _ = sock.send_to(format!("PONG {}\n", ts.trim()).as_bytes(), from);
                    } else if let Some(rest) = line.strip_prefix("AUTH ") {
                        let parts: Vec<&str> = rest.split_ascii_whitespace().collect();
                        if parts.len() >= 2 {
                            let _ = db_tx.send(DbCmd::Auth {
                                name: parts[0].chars().take(24).collect(),
                                pin_hash: parts[1].chars().take(32).collect(),
                                addr: from,
                            });
                        }
                    } else if let Some(rest) = line.strip_prefix("U ") {
                        let name = rest.trim();
                        if !name.is_empty() && st.name != name {
                            st.name = name.chars().take(24).collect();
                            let _ = db_tx.send(DbCmd::LoadPlayer {
                                name: st.name.clone(),
                                addr: from,
                            });
                        }
                    } else if let Some(rest) = line.strip_prefix("O ") {
                        st.outfit = rest.trim().to_string();
                    } else if let Some(rest) = line.strip_prefix("Q ") {
                        if let Ok(w) = rest.trim().parse::<u32>() {
                            world_wanted = w.min(6);
                        }
                    } else if let Some(rest) = line.strip_prefix("V ") {
                        if let Some(id) = rest.split_ascii_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                            vehicles.insert(id, (line.to_string(), now));
                        }
                    } else if let Some(rest) = line.strip_prefix("N ") {
                        if let Some(id) = rest.split_ascii_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                            peds.insert(id, (line.to_string(), now));
                        }
                    } else if let Some(rest) = line.strip_prefix("DROP ") {
                        if let Some(id) = rest.split_ascii_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                            drops.insert(id, (line.to_string(), now));
                        }
                    } else if let Some(rest) = line.strip_prefix("PICKUP ") {
                        if let Some(id) = rest.split_ascii_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                            drops.remove(&id);
                        }
                    } else if let Some(rest) = line.strip_prefix("P ") {
                        let parts: Vec<&str> = rest.split_ascii_whitespace().collect();
                        if parts.len() >= 5 {
                            if let (Ok(x), Ok(y), Ok(z), Ok(h)) = (
                                parts[1].parse::<f32>(),
                                parts[2].parse::<f32>(),
                                parts[3].parse::<f32>(),
                                parts[4].parse::<f32>(),
                            ) {
                                st.x = x;
                                st.y = y;
                                st.z = z;
                                st.heading = h;
                            }
                        }
                    } else if let Some(rest) = line.strip_prefix("T ") {
                        let parts: Vec<&str> = rest.split_ascii_whitespace().collect();
                        if parts.len() >= 2 {
                            if let (Ok(h), Ok(m)) = (parts[0].parse::<u32>(), parts[1].parse::<u32>()) {
                                world_hour = h;
                                world_min = m;
                            }
                        }
                    } else if let Some(rest) = line.strip_prefix("W ") {
                        world_weather = rest.trim().to_string();
                    }
                }
            }
            // Reenviar al resto de jugadores conectados etiquetado con ID <sender_id>
            let header = format!("ID {sender_id}\n");
            let mut framed = Vec::with_capacity(header.len() + n);
            framed.extend_from_slice(header.as_bytes());
            framed.extend_from_slice(&buf[..n]);
            for (_, addr, _) in &peers {
                if *addr != from {
                    let _ = sock.send_to(&framed, addr);
                }
            }
        }

        // Respuestas asincronas de SQLite WAL (RESTORE / AUTH_OK / AUTH_FAIL)
        while let Ok(reply) = db_rx.try_recv() {
            match reply {
                DbReply::Loaded(addr, saved) => {
                    let msg = format!("RESTORE {} {} {} {}\n", saved.x, saved.y, saved.z, saved.heading);
                    let _ = sock.send_to(msg.as_bytes(), addr);
                }
                DbReply::AuthOk(addr, kind) => {
                    let msg = format!("AUTH_OK {kind}\n");
                    let _ = sock.send_to(msg.as_bytes(), addr);
                }
                DbReply::AuthFail(addr) => {
                    let _ = sock.send_to(b"AUTH_FAIL\n", addr);
                }
            }
        }

        // Persistir estado en SQLite WAL y purgar autos/NPCs viejos (> 10s) cada 5s
        if last_save.elapsed() >= Duration::from_secs(5) {
            last_save = Instant::now();
            vehicles.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(10));
            peds.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(10));
            drops.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(300));
            for (_, addr, _) in &peers {
                if let Some(st) = states.get(addr) {
                    let _ = db_tx.send(DbCmd::SavePlayer(st.clone()));
                }
            }
            if !peers.is_empty() {
                let _ = db_tx.send(DbCmd::SaveWorld {
                    hour: world_hour,
                    minute: world_min,
                    weather: world_weather.clone(),
                });
            }
        }

        // Limpiar jugadores inactivos (> 15s), avisar BYE <id> y refrescar roles cada 2s
        if last_role.elapsed() >= Duration::from_secs(2) {
            last_role = Instant::now();
            let mut dropped = Vec::new();
            peers.retain(|(id, addr, t)| {
                if t.elapsed() < Duration::from_secs(15) {
                    true
                } else {
                    dropped.push((*id, *addr));
                    false
                }
            });
            for (id, addr) in dropped {
                if let Some(st) = states.remove(&addr) {
                    let _ = db_tx.send(DbCmd::SavePlayer(st));
                }
                let bye = format!("BYE {id}\n");
                for (_, a, _) in &peers {
                    let _ = sock.send_to(bye.as_bytes(), a);
                }
                println!("[VPS] Jugador #{id} desconectado: {addr} (activos={}/32)", peers.len());
            }
            for (idx, (_, addr, _)) in peers.iter().enumerate() {
                let role = if idx == 0 { "host" } else { "guest" };
                let _ = sock.send_to(format!("R {role}\n").as_bytes(), addr);
            }
        }
        if !did_work {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn detect_lan_ip() -> String {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("8.8.8.8:80")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string())
}

fn run_host(lan_port: u16) {
    let local_sock = UdpSocket::bind(("127.0.0.1", BRIDGE_PORT))
        .expect("No se pudo abrir 127.0.0.1:27961");
    let lan_sock = UdpSocket::bind(("0.0.0.0", lan_port))
        .expect("No se pudo abrir puerto LAN UDP");
    local_sock.set_nonblocking(true).unwrap();
    lan_sock.set_nonblocking(true).unwrap();

    let lan_ip = detect_lan_ip();
    println!("Blacksi MP LAN Host v1.0.0 -> {lan_ip}:{lan_port}");

    let mut host_game: Option<SocketAddr> = None;
    let mut guest_peer: Option<SocketAddr> = None;
    let mut last_role = Instant::now() - Duration::from_secs(10);
    let mut buf = [0u8; 65535];

    loop {
        let mut did_work = false;
        while let Ok((n, from)) = local_sock.recv_from(&mut buf) {
            did_work = true;
            if host_game != Some(from) {
                host_game = Some(from);
                let _ = local_sock.send_to(b"R host\n", from);
            }
            if let Some(g) = guest_peer {
                let _ = lan_sock.send_to(&buf[..n], g);
            }
        }
        while let Ok((n, from)) = lan_sock.recv_from(&mut buf) {
            did_work = true;
            if guest_peer != Some(from) {
                guest_peer = Some(from);
                let _ = lan_sock.send_to(b"R guest\n", from);
            }
            if let Some(h) = host_game {
                let _ = local_sock.send_to(&buf[..n], h);
            }
        }
        if last_role.elapsed() >= Duration::from_secs(2) {
            last_role = Instant::now();
            if let Some(h) = host_game {
                let _ = local_sock.send_to(b"R host\n", h);
            }
            if let Some(g) = guest_peer {
                let _ = lan_sock.send_to(b"R guest\n", g);
            }
        }
        if !did_work {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn run_guest(remote: &str) {
    let remote_addr: SocketAddr = if remote.contains(':') {
        remote.parse().expect("Direccion invalida, usa IP:PUERTO")
    } else {
        format!("{remote}:{DEFAULT_LAN_PORT}").parse().expect("IP invalida")
    };

    let local_sock = UdpSocket::bind(("127.0.0.1", BRIDGE_PORT))
        .expect("No se pudo abrir 127.0.0.1:27961");
    let net_sock = UdpSocket::bind("0.0.0.0:0").expect("No se pudo abrir socket UDP");
    net_sock.connect(remote_addr).expect("No se pudo conectar al servidor");
    local_sock.set_nonblocking(true).unwrap();
    net_sock.set_nonblocking(true).unwrap();

    let mut game_addr: Option<SocketAddr> = None;
    let mut buf = [0u8; 65535];

    loop {
        let mut did_work = false;
        while let Ok((n, from)) = local_sock.recv_from(&mut buf) {
            did_work = true;
            if game_addr != Some(from) {
                game_addr = Some(from);
            }
            let _ = net_sock.send(&buf[..n]);
        }
        while let Ok(n) = net_sock.recv(&mut buf) {
            did_work = true;
            if let Some(g) = game_addr {
                let _ = local_sock.send_to(&buf[..n], g);
            }
        }
        if !did_work {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
