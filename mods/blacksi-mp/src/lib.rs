//! Blacksi MP 0.2: multijugador "fantasma" para 2, con auto compartido y el mundo del anfitrión.
//!
//! Cada 100 ms el mod manda un paquete por UDP a 127.0.0.1:27961, donde escucha el puente del
//! launcher de Blacksi Port, y recibe por el mismo socket lo del otro jugador. (El runtime solo deja
//! que el juego hable con la propia PC: el launcher lleva los paquetes por internet.) El puente
//! también avisa el rol con una línea `R host` o `R guest`.
//!
//! Paquete, una línea por cosa:
//! - `P seq x y z rumbo`: el jugador.
//! - `C modelo x y z rumbo asiento`: el auto en el que va (asiento -1 = maneja).
//! - `T hora minuto` y `W de a mezcla`: la hora y el clima (solo el anfitrión).
//! - `V id modelo x y z rumbo` / `N id modelo x y z rumbo`: autos y peatones cercanos (anfitrión).
//!
//! Del otro lado: el otro jugador es un ped con tu modelo; si va en auto, aparece su auto (o, si
//! va en el tuyo, se sienta en tu auto). El invitado, además, copia la hora, el clima y el tráfico y
//! los peatones cercanos del anfitrión: el suyo propio se apaga y en su lugar aparecen "títeres".
//!
//! | Accion       | Tecla | Que hace                          |
//! |--------------|-------|-----------------------------------|
//! | `mp_chat`    | T     | Mandarle un mensaje al otro.      |
//! | `mp_ride`    | F2    | Subirte al auto del otro / bajarte. |
//! | `mp_goto`    | Shift+F2 | Ir a donde está el otro.       |
//! | `mp_where`   | Shift+F3 | A qué distancia y dirección está. |
//! | (menú)       | F3    | Conectarse/desconectarse y lo demás. |

#![no_std]

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::fmt::Write;

mod net;
use net::Udp;
use viper::{BlipType, Chord, Flow, Game, Gait, Key, Mod, Model, RelationshipGroup, Result, ScriptHandle, Seat, Vec3};

const TICK_MS: u64 = 33;
/// Donde escucha el puente del launcher (en la propia PC).
const BRIDGE_PORT: u16 = 27960;
/// Sin datos del otro por este tiempo: el fantasma (y los títeres) se van.
const STALE_MS: u64 = 5_000;
/// Más lejos que esto: teletransporte en vez de caminar.
const SNAP_M: f32 = 15.0;
/// Más cerca que esto: se queda quieto mirando a donde mira el otro.
const NEAR_M: f32 = 0.45;
/// El mundo que se copia: radio y cuántos autos y peatones como mucho.
const WORLD_M: f32 = 180.0;
const MAX_CARS: usize = 64;
const MAX_PEDS: usize = 64;
/// Por tick, para no trabar un frame: títeres creados y cosas propias borradas.
const SPAWNS_PER_TICK: usize = 6;
const DELETES_PER_TICK: usize = 16;
/// La hora y el clima se corrigen cada tanto, no en cada tick.
const WORLD_SYNC_MS: u64 = 2_000;

#[derive(Clone, Copy)]
struct Car {
    model: u64,
    at: Vec3,
    heading: f32,
    seat: i32,
    vel: Vec3,
}

#[derive(Clone, Copy)]
struct Thing {
    id: u64,
    car: bool,
    model: u64,
    at: Vec3,
    heading: f32,
    vel: Vec3,
    /// Salud del peatón en el juego del anfitrión (-1: no se sabe).
    hp: i32,
}

#[derive(Default)]
struct Packet {
    from_id: u32,
    seq: u64,
    at: Option<(Vec3, f32)>,
    vel: Option<Vec3>,
    car: Option<Car>,
    clock: Option<(u32, u32)>,
    weather: Option<(u32, u32, f32)>,
    things: Vec<Thing>,
    name: Option<String>,
    /// Último mensaje de chat: (número, texto).
    chat: Option<(u64, String)>,
    /// Nivel de búsqueda policial.
    wanted: Option<u32>,
    /// Ropa: "hash:variante" separados por comas.
    outfit: Option<String>,
    /// Daño del invitado a los NPC del anfitrión: (número, id, cuánto).
    damage: Vec<(u64, u64, i32)>,
    /// Lo que hace con las manos: (arma en la mano, 0 = ninguna; si está atacando).
    action: Option<(u32, bool)>,
    /// Ping reportado por el otro jugador (en ms).
    peer_ping: Option<u32>,
    /// Ropa de NPCs cercanos (id -> "hash:var,...").
    npc_outfits: Vec<(u64, String)>,
}

/// Un títere: su handle, si es auto, el modelo y la última posición (para la velocidad).
struct Puppet {
    handle: ScriptHandle,
    car: bool,
    model: u64,
    last: Option<(Vec3, u64)>,
    /// La salud que tenía la última vez (para notar el daño que le hace el invitado).
    hp: i32,
}

struct ExtraPeer {
    handle: ScriptHandle,
    blip: Option<viper::Blip>,
    name: String,
    seen_at: u64,
    walking_to: Option<Vec3>,
}

#[derive(Default)]
struct State {
    on: bool,
    seq: u64,
    host: bool,
    udp: Option<Udp>,
    ghost: Option<ScriptHandle>,
    ghost_blip: Option<viper::Blip>,
    /// Cuándo apareció el fantasma; a los 4 s se lo vuelve a vestir (la primera ropa a veces
    /// llega antes de que el modelo termine de cargar y queda invisible).
    ghost_born: Option<u64>,
    /// Tu nombre (lo manda el launcher con el rol) y el del otro, ya puesto en su punto del mapa.
    my_name: String,
    shown_name: String,
    ghost_car: Option<(ScriptHandle, u64)>,
    ghost_car_last: Option<(Vec3, u64)>,
    peer_seq: u64,
    peer_seen_at: u64,
    walking_to: Option<Vec3>,
    puppets: BTreeMap<u64, Puppet>,
    mirroring: bool,
    world_synced_at: u64,
    /// Tu último mensaje (se repite en cada paquete: si uno se pierde, llega en el siguiente).
    my_chat: Option<(u64, String)>,
    /// El último mensaje del otro ya mostrado.
    chat_seen: u64,
    /// Tu ropa ya leída (se relee cada 5 s) y la del otro ya puesta en el fantasma.
    my_outfit: String,
    outfit_read_at: u64,
    peer_outfit_worn: String,
    /// La búsqueda del otro la última vez (para subir la tuya solo cuando la suya sube).
    peer_wanted: u32,
    /// Lo último que se supo del otro (para la tecla de distancia).
    peer_at: Option<Vec3>,
    peer_name: String,
    /// Daño que el invitado le hizo a títeres, a mandar al anfitrión (se repite unos segundos).
    damage_out: Vec<(u64, u64, i32, u64)>,
    damage_seq: u64,
    /// Daño ya aplicado por el anfitrión (por número).
    damage_done: Vec<u64>,
    diag_at: u64,
    diag_ticks: u32,
    /// El arma que ya tiene el fantasma en la mano y cuándo empezó a pelear por última vez.
    ghost_weapon: u32,
    fight_at: u64,
    /// Ping medido en ms al servidor (via PING/PONG) y ping del otro jugador.
    ping_ms: u32,
    peer_ping_ms: u32,
    last_ping_sent: u64,
    motd_shown: bool,
    saved_spawn: Option<(Vec3, f32)>,
    /// Historial de chat estilo SA-MP (ultimas 6 lineas arriba a la izquierda).
    chat_log: Vec<String>,
    chat_last_at: u64,
    /// Estado en vivo del servidor consultado via STATUS.
    vps_online: bool,
    vps_players: u32,
    vps_names: Vec<String>,
    /// Objetos/armas tirados en el suelo sincronizados por el servidor (id -> (weapon_hash, pos)).
    drops: BTreeMap<u64, (u32, Vec3)>,
    /// Para detectar muerte local y avisar al Killfeed.
    was_alive: bool,
    /// ID del jugador principal + mapa de jugadores adicionales (3..32 simultaneos).
    primary_id: u32,
    extra_peers: BTreeMap<u32, ExtraPeer>,
    /// Carrera compartida activa: (meta, nombre_meta).
    race_goal: Option<(Vec3, String)>,
}

viper::register!(register);

fn register(m: &mut Mod) {
    // `mp_autoconnect = true` en la sección [mod] de viper.toml: se conecta solo al entrar.
    let auto = m.setting_bool("mp_autoconnect").unwrap_or(false);
    let st = Rc::new(RefCell::new(State { on: auto, ..State::default() }));

    // El nombre del otro sobre su cabeza + chat estilo SA-MP arriba a la izquierda.
    let s = st.clone();
    let movie: Rc<RefCell<Option<viper::Movie>>> = Rc::new(RefCell::new(None));
    let chat_mv: Rc<RefCell<Option<viper::Movie>>> = Rc::new(RefCell::new(None));
    m.on_start(move |g| {
        let (s, movie, chat_mv) = (s.clone(), movie.clone(), chat_mv.clone());
        g.every(0, move |g| {
            let st_ref = s.borrow();
            if st_ref.on {
                viper::controls::disable(g, viper::controls::Control::named("INPUT_CHARACTER_WHEEL"));
            }
            name_tag(g, &st_ref, &mut movie.borrow_mut());
            chat_hud(g, &st_ref, &mut chat_mv.borrow_mut());
            Ok(Flow::Continue)
        });
        Ok(())
    });

    let s = st.clone();
    m.on_start(move |g| {
        let s = s.clone();
        g.every(TICK_MS, move |g| {
            let mut st_guard = s.borrow_mut();
            let st = &mut *st_guard;
            if st.udp.is_none() {
                st.udp = Udp::open();
            }
            if st.on {
                // Un error de un tick (modelo cargando, algo que se fue) no corta el multijugador.
                if let Err(e) = tick(g, st) {
                    viper::log!("blacksi-mp: {e:?}");
                }
            } else if let Some(udp) = st.udp.as_ref() {
                let now = g.now_ms();
                if now.saturating_sub(st.last_ping_sent) >= 2_000 {
                    st.last_ping_sent = now;
                    udp.send(BRIDGE_PORT, b"STATUS\n");
                    let mut pmsg = String::new();
                    let _ = writeln!(pmsg, "PING {now}");
                    udp.send(BRIDGE_PORT, pmsg.as_bytes());
                }
                let mut buf = [0u8; 2048];
                while let Some(n) = udp.recv(&mut buf) {
                    let data = &buf[..n];
                    if data.starts_with(b"STATUS ") {
                        if let Ok(sv) = core::str::from_utf8(&data[7..]) {
                            let mut it = sv.splitn(2, ' ');
                            if let Some(cnt) = it.next().and_then(|v| v.trim().parse::<u32>().ok()) {
                                st.vps_online = true;
                                st.vps_players = cnt;
                                st.vps_names = it.next().unwrap_or("").trim().split(',').map(|x| x.trim()).filter(|x| !x.is_empty()).map(String::from).collect();
                            }
                        }
                    } else if data.starts_with(b"PONG ") {
                        if let Ok(sv) = core::str::from_utf8(&data[5..]) {
                            if let Ok(ts) = sv.trim().parse::<u64>() {
                                st.ping_ms = now.saturating_sub(ts).min(9999) as u32;
                                st.vps_online = true;
                            }
                        }
                    }
                }
            }
            Ok(Flow::Continue)
        });
        g.notify("Blacksi MP listo: F5 abre el menu (F6 auto, T chat).")
    });

    // F6: subirse de acompañante al auto del otro jugador (o bajarse del auto en el que estés).
    let s = st.clone();
    m.action("mp_ride", Key::F6, move |g| ride(g, &s.borrow()));
    // T: mandar un mensaje al otro jugador.
    let s = st.clone();
    m.action("mp_chat", Key::T, move |g| chat(g, s.clone()));
    // Shift+F6: ir a donde está el otro jugador.
    let s = st.clone();
    m.action("mp_goto", Chord::new(Key::F6).shift(), move |g| goto(g, &s.borrow()));
    // Shift+F5: a qué distancia y para qué lado está el otro.
    let s = st.clone();
    m.action("mp_where", Chord::new(Key::F5).shift(), move |g| where_is(g, &s.borrow()));
    // F5: menú principal de Blacksi MP (Servidores, Lobby, Emotes/Drop, Jugadores, Carrera).
    m.menu(Key::F5, MpMenu { st, lobby_before: None, lobby_items: Vec::new(), lobby_cam: None, spawn_idx: 0, hour_idx: 1, wardrobe_items: Vec::new(), compat_model: 0, compat_catalog: Vec::new() });
    // X: cancelar cualquier emote/acción al instante para nunca perder el control.
    m.action("mp_cancel_emote", Key::X, |g| {
        if let Ok(me) = g.player() {
            let _ = me.clear_tasks();
        }
        Ok(())
    });
}

const TAB_PAGE: u32 = 11;
struct ScoreboardMenu {
    st: Rc<RefCell<State>>,
}

impl viper::MenuHandler for ScoreboardMenu {
    fn open(&mut self, _g: &Game<'_>) -> Result<viper::Page> {
        let st = self.st.borrow();
        if let Some(udp) = st.udp.as_ref() {
            udp.send(BRIDGE_PORT, b"STATUS\n");
        }
        let mut rows = Vec::new();
        let mut hdr = String::new();
        let _ = write!(hdr, "Blacksi MP · {}/32 Online · Ping {}ms", st.vps_players.max(if st.on { 1 } else { 0 }), st.ping_ms);
        if st.vps_names.is_empty() {
            let me = if st.my_name.is_empty() { "Vos" } else { st.my_name.as_str() };
            rows.push(viper::Row::action(me).detail(alloc::format!("{} ms · {}", st.ping_ms, if st.host { "Host" } else { "Guest" })));
            if !st.peer_name.is_empty() {
                rows.push(viper::Row::action(st.peer_name.clone()).detail(alloc::format!("{} ms", st.peer_ping_ms)));
            }
        } else {
            for name in &st.vps_names {
                let det = if *name == st.my_name {
                    alloc::format!("{} ms (Vos)", st.ping_ms)
                } else if *name == st.peer_name && st.peer_ping_ms > 0 {
                    alloc::format!("{} ms", st.peer_ping_ms)
                } else {
                    String::from("Online")
                };
                rows.push(viper::Row::action(name.clone()).detail(det));
            }
        }
        Ok(viper::Page::new(TAB_PAGE, hdr, rows))
    }

    fn event(&mut self, _g: &Game<'_>, _menu: &mut viper::Menu, _event: viper::menu::Event) -> Result<()> {
        Ok(())
    }
}

const EMOTE_PAGE: u32 = 10;
struct EmoteMenu {
    st: Rc<RefCell<State>>,
}

impl viper::MenuHandler for EmoteMenu {
    fn open(&mut self, _g: &Game<'_>) -> Result<viper::Page> {
        let drop_cnt = self.st.borrow().drops.len();
        let mut drop_detail = String::new();
        let _ = write!(drop_detail, "{drop_cnt} en el mapa");
        Ok(viper::Page::new(
            EMOTE_PAGE,
            "Acciones / Emotes (F4)",
            alloc::vec![
                viper::Row::action("Pararse firme (Pose)").description("Mantiene postura firme en el lugar."),
                viper::Row::action("Caminar relajado (Paseo)").description("Tu personaje camina tranquilo por la zona."),
                viper::Row::action("Guardar arma").description("Guarda el arma actual."),
                viper::Row::action("Usar / Recargar Armadura (+1)").description("Agrega 1 chaleco antibalas al inventario."),
                viper::Row::action("Soltar arma actual al piso").description("Tira tu arma actual al suelo sincronizada para que otro jugador la recoja."),
                viper::Row::action("Recoger objeto cercano").detail(drop_detail).description("Recoge un arma/objeto tirado a menos de 4 metros."),
                viper::Row::action("Cancelar acción / Volver a control").description("Limpia cualquier animación activa."),
            ],
        ))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut viper::Menu, event: viper::menu::Event) -> Result<()> {
        use viper::menu::Event;
        match event {
            Event::Selected { page: EMOTE_PAGE, row: 0 } => {
                menu.close();
                let _ = g.player()?.stand_still(Some(5000));
                Ok(())
            }
            Event::Selected { page: EMOTE_PAGE, row: 1 } => {
                menu.close();
                let _ = g.player()?.wander();
                g.notify("Caminando relajado · Pulsá X para cancelar y volver a controlar")
            }
            Event::Selected { page: EMOTE_PAGE, row: 2 } => {
                menu.close();
                let _ = g.player()?.holster_weapon();
                Ok(())
            }
            Event::Selected { page: EMOTE_PAGE, row: 3 } => {
                menu.close();
                let _ = g.player()?.give_armour(1);
                g.notify("+1 Armadura agregada")
            }
            Event::Selected { page: EMOTE_PAGE, row: 4 } => {
                menu.close();
                let me = g.player()?;
                let w = me.weapon_in_hand().ok().flatten().map_or(0, |w| w.hash());
                if w == 0 {
                    return g.notify("No tenés ningún arma en la mano para soltar.");
                }
                let p = me.position()?;
                let id = g.now_ms();
                let _ = me.holster_weapon();
                let mut st = self.st.borrow_mut();
                st.drops.insert(id, (w, p));
                if let Some(udp) = st.udp.as_ref() {
                    let mut msg = String::new();
                    let _ = writeln!(msg, "DROP {id} {w} {} {} {}", p.x, p.y, p.z);
                    udp.send(BRIDGE_PORT, msg.as_bytes());
                }
                g.notify("Soltaste el arma al piso (visible para los demás).")
            }
            Event::Selected { page: EMOTE_PAGE, row: 5 } => {
                menu.close();
                let me = g.player()?;
                let p = me.position()?;
                let mut st = self.st.borrow_mut();
                let nearest = st
                    .drops
                    .iter()
                    .filter_map(|(&id, &(w, pos))| {
                        let d = dist(p, pos);
                        (d <= 4.0).then_some((id, w, d))
                    })
                    .min_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(core::cmp::Ordering::Equal));
                if let Some((id, w, _)) = nearest {
                    st.drops.remove(&id);
                    if let Some(udp) = st.udp.as_ref() {
                        let mut msg = String::new();
                        let _ = writeln!(msg, "PICKUP {id}");
                        udp.send(BRIDGE_PORT, msg.as_bytes());
                    }
                    let _ = g.give_weapon(&me, viper::Weapon::from_hash(w), 9999);
                    g.notify("Recogiste el arma del piso!")
                } else {
                    g.notify("No hay ningún objeto tirado cerca (a menos de 4 m).")
                }
            }
            Event::Selected { page: EMOTE_PAGE, row: 6 } => {
                menu.close();
                let _ = g.player()?.clear_tasks();
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

const MP_MAIN: u32 = 1;
const MP_LOBBY: u32 = 2;
const MP_SERVERS: u32 = 3;
const MP_WARDROBE: u32 = 4;
const MP_WARDROBE_CAT: u32 = 5;
const ROW_SERVERS: usize = 0;
const ROW_CONNECT: usize = 1;
const ROW_LOBBY: usize = 2;
const ROW_SPAWN: usize = 3;
const ROW_WHERE: usize = 4;
const ROW_GOTO: usize = 5;
const ROW_RIDE: usize = 6;
const ROW_CHAT: usize = 7;
const ROW_RACE: usize = 8;

const SERVERS: &[(&str, &str)] = &[
    ("Blacksi MP Beta · VPS Ducks", "172.96.172.129:27960 · Oficial"),
    ("Servidor LAN Local (Casa)", "Red local · 30 Hz"),
];

const SPAWN_ZONES: &[(&str, Option<Vec3>)] = &[
    ("Spawn Principal MP", Some(Vec3 { x: 461.1, y: -1432.8, z: 4.5 })),
    ("Al lado del otro jugador", None),
    ("Motel / Zona Inicial", Some(Vec3 { x: 181.0, y: -1290.0, z: 29.5 })),
    ("Playa / Vice Beach", Some(Vec3 { x: 1650.0, y: -1850.0, z: 12.0 })),
    ("Centro / Downtown", Some(Vec3 { x: 420.0, y: -980.0, z: 30.0 })),
];

const HOURS: &[(&str, u32)] = &[
    ("Mañana (09:00)", 9),
    ("Tarde (15:00)", 15),
    ("Atardecer (19:00)", 19),
    ("Noche (23:00)", 23),
];

struct MpMenu {
    st: Rc<RefCell<State>>,
    lobby_before: Option<viper::appearance::Outfit>,
    lobby_items: Vec<viper::appearance::Item>,
    lobby_cam: Option<viper::Camera>,
    spawn_idx: usize,
    hour_idx: usize,
    wardrobe_items: Vec<(u32, String)>,
    compat_model: u64,
    compat_catalog: Vec<(u32, String)>,
}

impl MpMenu {
    fn start_lobby_cam(&mut self, g: &Game<'_>, me: &viper::Ped<'_>) {
        self.stop_lobby_cam(g);
        if let (Ok(p), Ok(h)) = (me.position(), me.heading()) {
            // `me.heading()` ya viene en radianes; forward en RAGE es (-sin(h), cos(h)).
            let cam_pos = Vec3 {
                x: p.x - libm::sinf(h) * 2.2,
                y: p.y + libm::cosf(h) * 2.2,
                z: p.z + 0.35,
            };
            let look_target = Vec3 { x: p.x, y: p.y, z: p.z + 0.25 };
            if let Ok(cam) = g.create_camera(cam_pos, viper::Rotation { pitch: 0.0, roll: 0.0, yaw: 0.0 }, 42.0) {
                let _ = cam.look_at(cam_pos, look_target);
                let _ = g.render_cameras(&cam, 450);
                self.lobby_cam = Some(cam);
            }
        }
    }

    fn stop_lobby_cam(&mut self, g: &Game<'_>) {
        if let Some(cam) = self.lobby_cam.take() {
            let _ = g.stop_rendering_cameras(450);
            cam.destroy();
        }
    }

    fn servers_page(&self) -> viper::Page {
        let st = self.st.borrow();
        if let Some(udp) = st.udp.as_ref() {
            udp.send(BRIDGE_PORT, b"STATUS\n");
        }
        let vps_detail = if st.vps_online || st.ping_ms > 0 {
            let mut s = String::new();
            let _ = write!(s, "● ONLINE · {}/32 · {}ms", st.vps_players, st.ping_ms);
            s
        } else {
            String::from("● OFFLINE / Conectando...")
        };
        let rows = alloc::vec![
            viper::Row::action("Blacksi MP Beta · VPS Ducks")
                .detail(vps_detail)
                .description("172.96.172.129:27960 · Oficial 30 Hz (SQLite WAL). Pulsá para entrar al Lobby."),
            viper::Row::action("Servidor LAN Local (Casa)")
                .detail("● LAN · 30 Hz")
                .description("Red local directa (127.0.0.1:27960). Pulsá para entrar al Lobby."),
        ];
        viper::Page::new(MP_SERVERS, "GTA Online · Servidores Blacksi MP", rows)
    }

    fn lobby_page(&mut self, g: &Game<'_>) -> Result<viper::Page> {
        let me = g.player()?;
        let _ = me.stand_still(None);
        self.start_lobby_cam(g, &me);
        if let Some(o) = self.lobby_before.take() {
            o.release(g);
        }
        let now = viper::appearance::Outfit::of(g, &me)?;
        self.lobby_items = now.items(g);
        self.lobby_before = Some(now);
        let cur_name = {
            let st = self.st.borrow();
            if st.my_name.is_empty() { String::from("Jugador") } else { st.my_name.clone() }
        };
        let mut rows = Vec::with_capacity(8);
        rows.push(viper::Row::action(">>> ENTRAR AL MUNDO (SPAWN MP) <<<").detail(SPAWN_ZONES[self.spawn_idx].0).description("Confirma tu personaje y entrá al mundo compartido."));
        rows.push(viper::Row::action("Nombre del Personaje").detail(cur_name).description("Escribí tu nombre visible sobre la cabeza y en el chat."));
        rows.push(viper::Row::action("PIN de Cuenta (Registro/Login)").detail("Proteger cuenta").description("Ingresá un PIN (4-8 dígitos) para registrar o verificar tu cuenta en el VPS."));
        rows.push(viper::Row::action("Zona de Spawn").detail(SPAWN_ZONES[self.spawn_idx].0).description("Pulsá para rotar entre spawn guardado/jugador o zonas del mapa."));
        rows.push(viper::Row::action("Hora del Mundo (Host)").detail(HOURS[self.hour_idx].0).description("Cambia la hora del servidor (se sincroniza con la otra PC)."));
        rows.push(viper::Row::action("Personalizar Apariencia (Ropa / Accesorios)").detail("Catálogo completo").description("Remeras, buzos, pantalones, calzado, gorras, anteojos, pelo y copiar NPC."));
        rows.push(viper::Row::action("Restaurar personaje y ropa original").description("Vuelve a tu personaje y ropa original."));
        Ok(viper::Page::new(MP_LOBBY, "Lobby - Creador de Personaje", rows))
    }

    fn wardrobe_page(&self) -> viper::Page {
        viper::Page::new(
            MP_WARDROBE,
            "Personalización de Personaje",
            alloc::vec![
                viper::Row::action("Remeras / Buzos / Camperas").description("Tops, remeras, hoodies, camperas y camisas del juego."),
                viper::Row::action("Pantalones / Shorts").description("Jeans, pantalones, shorts y joggers."),
                viper::Row::action("Calzado / Zapatillas").description("Zapatillas, botas y calzado."),
                viper::Row::action("Accesorios (Gorras / Anteojos / Cadenas)").description("Gorras, anteojos, relojes, cadenas, máscaras y mochilas."),
                viper::Row::action("Pelo / Barba / Cara").description("Peinados, barbas y rasgos faciales."),
                viper::Row::action("Todo el Catálogo de Ropa (completo)").description("Lista completa de ítems de apariencia registrados en el juego."),
                viper::Row::action("Cambiar Color / Variante de tu ropa").description("Rota la variante/color de las prendas que tenés puestas."),
                viper::Row::action("Copiar ropa del NPC más cercano").description("Te ponés el outfit completo del peatón más cercano."),
                viper::Row::action("Copiar personaje (modelo) del NPC cercano").description("Cambiás tu cuerpo/cara al modelo del peatón más cercano (a pie)."),
                viper::Row::action("Restaurar personaje y ropa original").description("Vuelve a tu modelo y ropa original."),
            ],
        )
    }

    fn ensure_compat_catalog(&mut self, g: &Game<'_>) {
        let Ok(me) = g.player() else { return };
        let model_hash = me.model().map(|m| m.hash()).unwrap_or(0);
        if model_hash != 0 && self.compat_model == model_hash && !self.compat_catalog.is_empty() {
            return;
        }
        self.compat_catalog.clear();
        self.compat_model = model_hash;
        let Ok(probe) = viper::appearance::Outfit::of(g, &me) else { return };
        for (hash, _ty, name) in g.catalog_items() {
            if probe.add(g, viper::appearance::Item { hash, variant: 0 }).is_ok() {
                let _ = probe.remove(g, hash);
                self.compat_catalog.push((hash, name));
            }
        }
        probe.release(g);
    }

    fn wardrobe_cat_page(&mut self, g: &Game<'_>, cat: usize) -> viper::Page {
        self.ensure_compat_catalog(g);
        let (title, keys): (&str, &[&str]) = match cat {
            0 => ("Remeras / Buzos / Camperas", &["shirt", "tee", "hoodie", "jacket", "sweater", "top", "tank", "vest", "polo", "coat", "jersey", "remera", "camiseta", "buzo", "sudadera", "campera", "chaqueta", "camisa", "chaleco", "chomba", "musculosa"]),
            1 => ("Pantalones / Shorts", &["pant", "jean", "short", "trouser", "cargo", "jogger", "skirt", "legging", "pantal", "vaquero", "bermuda", "falda", "calza"]),
            2 => ("Calzado / Zapatillas", &["shoe", "boot", "sneaker", "sandal", "flip", "loafer", "heel", "zapat", "bota", "sandal", "ojota", "chancla", "mocas"]),
            3 => ("Accesorios (Gorras / Anteojos)", &["hat", "cap", "beanie", "glass", "shades", "watch", "chain", "necklace", "earring", "mask", "bag", "backpack", "bracelet", "ring", "gorra", "sombrero", "gafas", "anteojo", "lente", "reloj", "cadena", "collar", "pulsera", "anillo", "mochila", "bolso", "máscara", "mascara"]),
            4 => ("Pelo / Barba / Cara", &["hair", "beard", "mustache", "brow", "facial", "cut", "fade", "braid", "pelo", "cabello", "barba", "bigote", "perilla", "ceja", "corte"]),
            _ => ("Todo el Catálogo Compatible", &[]),
        };
        self.wardrobe_items.clear();
        for (hash, name) in &self.compat_catalog {
            if keys.is_empty() {
                self.wardrobe_items.push((*hash, name.clone()));
            } else {
                let low = name.to_lowercase();
                if keys.iter().any(|k| low.contains(k)) {
                    self.wardrobe_items.push((*hash, name.clone()));
                }
            }
            if self.wardrobe_items.len() >= 150 {
                break;
            }
        }
        let rows: Vec<viper::Row> = if self.wardrobe_items.is_empty() {
            alloc::vec![viper::Row::action("Sin prendas compatibles en esta categoría").description("Probá 'Todo el Catálogo de Ropa' o 'Copiar ropa del NPC cercano'.")]
        } else {
            self.wardrobe_items
                .iter()
                .map(|(_h, n)| {
                    viper::Row::action(n.clone()).description("Compatible con tu personaje actual. Pulsá para ponértela.")
                })
                .collect()
        };
        viper::Page::new(MP_WARDROBE_CAT, title, rows)
    }

    fn do_spawn(&mut self, g: &Game<'_>) -> Result<()> {
        self.stop_lobby_cam(g);
        let me = g.player()?;
        let _ = me.clear_tasks();
        let st = self.st.borrow();
        // Teletransportar PRIMERO fuera de la casa para que el safehouse no quite las armas
        if let Some(pos) = SPAWN_ZONES[self.spawn_idx].1 {
            me.teleport(pos)?;
        } else if let Some((pos, heading)) = st.saved_spawn {
            me.teleport(pos)?;
            let _ = me.set_heading(heading);
        } else if st.peer_at.is_some() {
            let _ = goto(g, &st);
        }
        let _ = me.set_health(200);
        let _ = me.give_armour(10);
        for w in g.weapons() {
            let _ = g.give_weapon(&me, w.weapon, 9999);
        }
        g.notify("Listo en el mundo MP con todas las armas y 10 armaduras.")
    }
}

impl viper::MenuHandler for MpMenu {
    fn open(&mut self, _g: &Game<'_>) -> Result<viper::Page> {
        let st = self.st.borrow();
        let mut who = if st.peer_name.is_empty() { String::from("nadie todavía") } else { st.peer_name.clone() };
        if st.peer_ping_ms > 0 {
            let _ = write!(who, " ({} ms)", st.peer_ping_ms);
        } else if st.ping_ms > 0 {
            let _ = write!(who, " (tu ping: {} ms)", st.ping_ms);
        }
        Ok(viper::Page::new(
            MP_MAIN,
            "Blacksi MP Beta (v0.9.2)",
            alloc::vec![
                viper::Row::action("Seleccionar Servidor").detail("VPS Ducks · 30 Hz").description("Elegí un servidor para conectar y abrir el creador de personaje."),
                viper::Row::toggle("Conectado al servidor", st.on).description("Prendido: conecta tus PCs y sincroniza mundo, clima, autos y NPCs."),
                viper::Row::action("Lobby: Creador de Personaje").description("Establecé tu nombre, ropa y zona de spawn antes de entrar."),
                viper::Row::action("Entrar al Mundo (Spawn MP)").description("Te lleva a tu última posición guardada o al lado del otro jugador."),
                viper::Row::action("Dónde está").detail(who),
                viper::Row::action("Ir hasta el otro jugador").description("A pie: aparecés al lado suyo (Shift+F6)."),
                viper::Row::action("Subirme a su auto / bajarme").description("Atajo opcional (F6) además de la F nativa."),
                viper::Row::action("Mandar mensaje").description("Atajo rápido: T."),
                viper::Row::action("Actividad: Iniciar Carrera (Vice Beach)").description("Lanza una carrera sincronizada para todos los jugadores del servidor."),
                viper::Row::action("Acciones / Emotes y Soltar Arma").description("Poses, guardar arma, +1 armadura, soltar/recoger armas del piso."),
                viper::Row::action("Jugadores Online (Scoreboard)").description("Lista de jugadores conectados al VPS y ping en vivo."),
                viper::Row::action("Guardar esta posición como Spawn MP").description("Fija tus coordenadas actuales (X, Y, Z) como spawn y las muestra en el chat."),
                viper::Row::action("Personalizar Apariencia (Ropa / Accesorios)").description("Abrí el catálogo de ropa, accesorios, pelo y modelos en cualquier momento."),
            ],
        ))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut viper::Menu, event: viper::menu::Event) -> Result<()> {
        use viper::menu::Event;
        match event {
            Event::Selected { page: MP_MAIN, row: ROW_SERVERS } => {
                menu.push(self.servers_page());
                Ok(())
            }
            Event::Selected { page: MP_SERVERS, row } if row < SERVERS.len() => {
                {
                    let mut st = self.st.borrow_mut();
                    st.on = true;
                    st.motd_shown = false;
                }
                let _ = g.big_message("Conectando al servidor...", SERVERS[row].0, 2.5);
                let page = self.lobby_page(g)?;
                menu.push(page);
                Ok(())
            }
            Event::Toggled { page: MP_MAIN, row: ROW_CONNECT, on } => {
                if !on {
                    self.stop_lobby_cam(g);
                }
                let mut st = self.st.borrow_mut();
                st.on = on;
                if !on {
                    st.motd_shown = false;
                    st.saved_spawn = None;
                    st.chat_log.clear();
                    remove_all(g, &mut st);
                    g.freeze_clock(false);
                    if let Ok(me) = g.player() {
                        let _ = me.clear_tasks();
                    }
                    let _ = g.big_message("Blacksi MP", "Volviendo al modo Historia...", 2.5);
                    g.notify("Multijugador desconectado: mundo restaurado")
                } else {
                    drop(st);
                    self.do_spawn(g)
                }
            }
            Event::Selected { page: MP_MAIN, row: ROW_LOBBY } => {
                let page = self.lobby_page(g)?;
                menu.push(page);
                Ok(())
            }
            Event::Selected { page: MP_LOBBY, row: 0 } => {
                menu.close();
                self.do_spawn(g)
            }
            Event::Selected { page: MP_LOBBY, row: 1 } => {
                menu.close();
                let s = self.st.clone();
                g.ask_text("Tu nombre en el servidor", "", move |g2, text| {
                    if let Some(n) = text.map(|t| t.trim().chars().filter(|c| !c.is_control()).take(24).collect::<String>()).filter(|t| !t.is_empty()) {
                        s.borrow_mut().my_name = n.clone();
                        let _ = g2.notify(&alloc::format!("Nombre establecido: {n}"));
                    }
                    Ok(())
                })
            }
            Event::Selected { page: MP_LOBBY, row: 2 } => {
                menu.close();
                let s = self.st.clone();
                g.ask_text("PIN de tu cuenta (4-8 digitos)", "", move |g2, text| {
                    if let Some(pin) = text.map(|t| t.trim().chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect::<String>()).filter(|t| t.len() >= 4) {
                        let mut h: u64 = 0xcbf29ce484222325;
                        for b in pin.as_bytes() {
                            h ^= *b as u64;
                            h = h.wrapping_mul(0x100000001b3);
                        }
                        let st = s.borrow();
                        let name = if st.my_name.is_empty() { "Jugador" } else { st.my_name.as_str() };
                        if let Some(udp) = st.udp.as_ref() {
                            let mut msg = String::new();
                            let _ = writeln!(msg, "AUTH {name} {h:016x}");
                            udp.send(BRIDGE_PORT, msg.as_bytes());
                        }
                        let _ = g2.notify("PIN enviado al servidor para verificar cuenta...");
                    }
                    Ok(())
                })
            }
            Event::Selected { page: MP_LOBBY, row: 3 } => {
                self.spawn_idx = (self.spawn_idx + 1) % SPAWN_ZONES.len();
                let mut msg = String::from("Zona de spawn: ");
                msg.push_str(SPAWN_ZONES[self.spawn_idx].0);
                g.notify(&msg)
            }
            Event::Selected { page: MP_LOBBY, row: 4 } => {
                self.hour_idx = (self.hour_idx + 1) % HOURS.len();
                let (label, h) = HOURS[self.hour_idx];
                let _ = g.set_clock(h, 0);
                let mut msg = String::from("Hora del servidor: ");
                msg.push_str(label);
                g.notify(&msg)
            }
            Event::Selected { page: MP_LOBBY, row: 5 } => {
                menu.push(self.wardrobe_page());
                Ok(())
            }
            Event::Selected { page: MP_LOBBY, row: 6 } => {
                let _ = g.restore_player_model();
                if let Some(orig) = self.lobby_before {
                    let me = g.player()?;
                    let _ = orig.apply(g, &me, |_, _| Ok(()));
                }
                g.notify("Personaje y ropa original restaurados.")
            }
            Event::Selected { page: MP_WARDROBE, row } if row <= 5 => {
                let page = self.wardrobe_cat_page(g, row);
                menu.push(page);
                Ok(())
            }
            Event::Selected { page: MP_WARDROBE, row: 6 } => {
                let me = g.player()?;
                let now = viper::appearance::Outfit::of(g, &me)?;
                let items = now.items(g);
                let mut changed = 0usize;
                for it in items {
                    let next = viper::appearance::Item { hash: it.hash, variant: (it.variant + 1) % 8 };
                    if now.set_variant(g, next).is_ok() {
                        changed += 1;
                    }
                }
                if changed > 0 {
                    let _ = now.apply(g, &me, |_, _| Ok(()));
                    g.notify("Color / variante de ropa actualizado.")
                } else {
                    now.release(g);
                    g.notify("Estas prendas no tienen otra variante.")
                }
            }
            Event::Selected { page: MP_WARDROBE, row: 7 } => {
                let me = g.player()?;
                let my_pos = me.position()?;
                let nearest = g.peds_near(my_pos, 25.0).into_iter().find(|p| p.handle().ok() != me.handle().ok());
                if let Some(npc) = nearest {
                    match viper::appearance::Outfit::of(g, &npc) {
                        Ok(o) => {
                            let _ = o.apply(g, &me, |_, _| Ok(()));
                            g.notify("Ropa copiada del NPC más cercano!")
                        }
                        Err(_) => g.notify("No se pudo leer la ropa de ese NPC."),
                    }
                } else {
                    g.notify("No hay ningún NPC cerca (acercate a uno a menos de 25 m).")
                }
            }
            Event::Selected { page: MP_WARDROBE, row: 8 } => {
                let me = g.player()?;
                let my_pos = me.position()?;
                let nearest = g.peds_near(my_pos, 25.0).into_iter().find(|p| p.handle().ok() != me.handle().ok());
                if let Some(npc) = nearest {
                    let model = npc.model()?;
                    g.set_player_model(model)?;
                    g.notify("Personaje cambiado al modelo del NPC cercano!")
                } else {
                    g.notify("No hay ningún NPC cerca (acercate a uno a menos de 25 m).")
                }
            }
            Event::Selected { page: MP_WARDROBE, row: 9 } => {
                let _ = g.restore_player_model();
                if let Some(orig) = self.lobby_before {
                    let me = g.player()?;
                    let _ = orig.apply(g, &me, |_, _| Ok(()));
                }
                g.notify("Personaje y ropa original restaurados.")
            }
            Event::Selected { page: MP_WARDROBE_CAT, row } => {
                if let Some((hash, name)) = self.wardrobe_items.get(row).cloned() {
                    let me = g.player()?;
                    let now = viper::appearance::Outfit::of(g, &me)?;
                    let ok = now.add(g, viper::appearance::Item { hash, variant: 0 }).is_ok();
                    if ok {
                        let _ = now.apply(g, &me, |_, _| Ok(()));
                        now.release(g);
                        let mut msg = String::from("Prenda aplicada: ");
                        msg.push_str(&name);
                        g.notify(&msg)
                    } else {
                        now.release(g);
                        g.notify("Esta prenda no es compatible con tu personaje actual.")
                    }
                } else {
                    Ok(())
                }
            }
            Event::Selected { page: MP_MAIN, row: ROW_SPAWN } => {
                menu.close();
                self.do_spawn(g)
            }
            Event::Selected { page: MP_MAIN, row: ROW_WHERE } => where_is(g, &self.st.borrow()),
            Event::Selected { page: MP_MAIN, row: ROW_GOTO } => {
                menu.close();
                goto(g, &self.st.borrow())
            }
            Event::Selected { page: MP_MAIN, row: ROW_RIDE } => {
                menu.close();
                ride(g, &self.st.borrow())
            }
            Event::Selected { page: MP_MAIN, row: ROW_CHAT } => {
                menu.close();
                chat(g, self.st.clone())
            }
            Event::Selected { page: MP_MAIN, row: ROW_RACE } => {
                menu.close();
                let goal = Vec3 { x: 1650.0, y: -1850.0, z: 12.0 };
                let mut st = self.st.borrow_mut();
                st.race_goal = Some((goal, String::from("Vice Beach")));
                if let Some(udp) = st.udp.as_ref() {
                    let mut msg = String::new();
                    let _ = writeln!(msg, "RACE {} {} {} Vice_Beach", goal.x, goal.y, goal.z);
                    udp.send(BRIDGE_PORT, msg.as_bytes());
                }
                let _ = g.big_message("CARRERA INICIADA", "Meta: Vice Beach (3-2-1-GO!)", 3.5);
                push_chat(&mut st, g.now_ms(), "Carrera", "Carrera iniciada hacia Vice Beach!");
                Ok(())
            }
            Event::Selected { page: MP_MAIN, row: 9 } => {
                let mut em = EmoteMenu { st: self.st.clone() };
                if let Ok(page) = em.open(g) {
                    menu.push(page);
                }
                Ok(())
            }
            Event::Selected { page: MP_MAIN, row: 10 } => {
                let mut sb = ScoreboardMenu { st: self.st.clone() };
                if let Ok(page) = sb.open(g) {
                    menu.push(page);
                }
                Ok(())
            }
            Event::Selected { page: MP_MAIN, row: 11 } => {
                let me = g.player()?;
                let pos = me.position()?;
                let heading = me.heading().unwrap_or(0.0);
                let mut st = self.st.borrow_mut();
                st.saved_spawn = Some((pos, heading));
                let mut msg = String::new();
                let _ = write!(msg, "Spawn MP fijado: X={:.1}, Y={:.1}, Z={:.1} (H={:.0})", pos.x, pos.y, pos.z, heading);
                push_chat(&mut st, g.now_ms(), "Spawn", &msg);
                g.notify(&msg)
            }
            Event::Selected { page: MP_MAIN, row: 12 } => {
                menu.push(self.wardrobe_page());
                Ok(())
            }
            Event::Selected { page: EMOTE_PAGE, .. } => {
                let mut em = EmoteMenu { st: self.st.clone() };
                em.event(g, menu, event)
            }
            Event::Closed => {
                self.stop_lobby_cam(g);
                if let Ok(me) = g.player() {
                    let _ = me.clear_tasks();
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

static TAG_MOVIE: &[u8] = include_bytes!("../movie/tag.gfx");

/// Dónde cae `at` en la pantalla (0..1, arriba a la izquierda), visto desde la cámara del último
/// cuadro; `None` si queda atrás, muy lejos o afuera.
fn on_screen(g: &Game, at: Vec3) -> Option<(f32, f32)> {
    let cam = g.rendered_camera();
    let f = viper::camera::direction(cam.rotation);
    let r = Vec3 { x: f.y, y: -f.x, z: 0.0 };
    let rl = libm::sqrtf(r.x * r.x + r.y * r.y).max(1e-4);
    let r = Vec3 { x: r.x / rl, y: r.y / rl, z: 0.0 };
    let u = Vec3 { x: r.y * f.z - r.z * f.y, y: r.z * f.x - r.x * f.z, z: r.x * f.y - r.y * f.x };
    let d = sub(at, cam.position);
    let dot = |a: Vec3, b: Vec3| a.x * b.x + a.y * b.y + a.z * b.z;
    let z = dot(d, f);
    if !(0.5..150.0).contains(&z) || !cam.fov.is_finite() {
        return None;
    }
    let t = libm::tanf(cam.fov.to_radians() / 2.0);
    let x = 0.5 + dot(d, r) / (z * t * 16.0 / 9.0) / 2.0;
    let y = 0.5 - dot(d, u) / (z * t) / 2.0;
    ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some((x, y))
}

/// Pone (o esconde) el cartel con el nombre del otro jugador sobre la cabeza de su fantasma.
fn name_tag(g: &Game, st: &State, movie: &mut Option<viper::Movie>) {
    let at = st
        .ghost
        .filter(|_| st.on && !st.peer_name.is_empty())
        .and_then(|h| g.ped_from_handle(h))
        .and_then(|p| p.position().ok())
        .and_then(|p| on_screen(g, Vec3 { x: p.x, y: p.y, z: p.z + 1.05 }));
    if movie.is_none() {
        if at.is_none() {
            return;
        }
        match g.load_movie(TAG_MOVIE) {
            Ok(m) => *movie = Some(m),
            Err(e) => {
                viper::log!("blacksi-mp: el cartel del nombre no cargo: {e:?}");
                return;
            }
        }
    }
    let Some(mv) = movie.as_mut() else { return };
    if !mv.is_shown() && mv.show(g).is_err() {
        return; // NotReady hasta que la película corre su primer cuadro.
    }
    use viper::MovieArg;
    let mut tag_label = st.peer_name.clone();
    let shown_ping = if st.peer_ping_ms > 0 { st.peer_ping_ms } else { st.ping_ms };
    if shown_ping > 0 {
        let _ = write!(tag_label, " [{}ms]", shown_ping);
    }
    let _ = match at {
        Some((x, y)) => mv.call(g, "root.tag", &[MovieArg::Num(x as f64), MovieArg::Num(y as f64), MovieArg::Str(&tag_label)]),
        None => mv.call(g, "root.tag", &[MovieArg::Num(-1.0), MovieArg::Num(-1.0), MovieArg::Str("")]),
    };
}

/// Dibuja tu ping en vivo + historial de chat estilo SA-MP arriba a la izquierda.
fn chat_hud(g: &Game, st: &State, movie: &mut Option<viper::Movie>) {
    let has_chat = !st.chat_log.is_empty() && g.now_ms().saturating_sub(st.chat_last_at) < 25_000;
    let show = st.on && (st.ping_ms > 0 || has_chat);
    if movie.is_none() {
        if !show {
            return;
        }
        if let Ok(m) = g.load_movie(TAG_MOVIE) {
            *movie = Some(m);
        } else {
            return;
        }
    }
    let Some(mv) = movie.as_mut() else { return };
    if !mv.is_shown() && mv.show(g).is_err() {
        return;
    }
    use viper::MovieArg;
    if show {
        let mut text = String::new();
        if st.ping_ms > 0 {
            let _ = write!(text, "Blacksi MP · {}ms | F5:Menu/Emotes/Jugadores  T:Chat  Shift+F6:TP", st.ping_ms);
        } else {
            text.push_str("Blacksi MP | F5:Menu/Emotes/Jugadores  T:Chat  Shift+F6:TP");
        }
        if has_chat {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&st.chat_log.join("\n"));
        }
        let _ = mv.call(g, "root.tag", &[MovieArg::Num(0.14), MovieArg::Num(0.08), MovieArg::Str(&text)]);
    } else {
        let _ = mv.call(g, "root.tag", &[MovieArg::Num(-1.0), MovieArg::Num(-1.0), MovieArg::Str("")]);
    }
}

fn push_chat(st: &mut State, now: u64, who: &str, text: &str) {
    let mut line = String::new();
    let _ = write!(line, "[{who}]: {text}");
    st.chat_log.push(line);
    if st.chat_log.len() > 6 {
        st.chat_log.remove(0);
    }
    st.chat_last_at = now;
}

fn ride(g: &Game, st: &State) -> Result<()> {
    let me = g.player()?;
    if let Some(v) = me.vehicle()? {
        me.leave_vehicle(&v)?;
        return Ok(());
    }
    let Some(car) = st.ghost_car.and_then(|(h, _)| g.vehicle_from_handle(h)).filter(|v| v.is_alive()) else {
        return g.notify("El otro jugador no esta en un auto.");
    };
    if dist(car.position()?, me.position()?) > 12.0 {
        return g.notify("Acercate al auto del otro jugador.");
    }
    let seats = car.passenger_seats()?;
    let free = (0..seats.min(8) as u8).map(Seat::Passenger).find(|&s| car.is_seat_free(s).unwrap_or(false));
    match free {
        Some(seat) => me.put_in_vehicle(&car, seat),
        None => g.notify("No hay asiento libre."),
    }
}

fn chat(g: &Game, s: Rc<RefCell<State>>) -> Result<()> {
    g.ask_text("Mensaje para el otro jugador", "", move |g2, text| {
        if let Some(t) = text.map(|t| t.trim().chars().filter(|c| !c.is_control()).take(100).collect::<String>()).filter(|t| !t.is_empty()) {
            let mut st_guard = s.borrow_mut();
            let st = &mut *st_guard;
            let n = st.my_chat.as_ref().map_or(1, |(n, _)| n + 1);
            let me_name = if st.my_name.is_empty() { String::from("Yo") } else { st.my_name.clone() };
            push_chat(st, g2.now_ms(), &me_name, &t);
            st.my_chat = Some((n, t));
        }
        Ok(())
    })
}

fn goto(g: &Game, st: &State) -> Result<()> {
    let Some(at) = st.peer_at.filter(|_| st.on) else { return g.notify("No hay otro jugador conectado.") };
    let me = g.player()?;
    if me.vehicle()?.is_some() {
        return g.notify("Bajate del auto primero.");
    }
    me.teleport(Vec3 { x: at.x + 2.0, y: at.y, z: at.z })
}

fn where_is(g: &Game, st: &State) -> Result<()> {
    let Some(at) = st.peer_at.filter(|_| st.on) else { return g.notify("No hay otro jugador conectado.") };
    let p = g.player()?.position()?;
    let name = if st.peer_name.is_empty() { "El otro jugador" } else { st.peer_name.as_str() };
    g.notify(&alloc::format!("{name} esta a {:.0} m al {}.", dist(p, at), compass(at.x - p.x, at.y - p.y)))
}

fn tick(g: &Game, st: &mut State) -> Result<()> {
    let now = g.now_ms();
    if st.udp.is_none() {
        st.udp = Udp::open();
        if st.udp.is_none() {
            viper::log!("blacksi-mp: no se pudo abrir el socket UDP");
            return Ok(());
        }
    }
    // Todo lo que llegó desde el último tick: el rol y el paquete más nuevo del otro.
    let mut newest: Option<Packet> = None;
    {
        let udp = st.udp.as_ref().expect("abierto arriba");
        let mut buf = [0u8; 16384];
        while let Some(n) = udp.recv(&mut buf) {
            let data = &buf[..n];
            if data.starts_with(b"DROP ") {
                if let Ok(s) = core::str::from_utf8(&data[5..]) {
                    let parts: Vec<&str> = s.split_ascii_whitespace().collect();
                    if parts.len() >= 5 {
                        if let (Ok(id), Ok(w), Ok(x), Ok(y), Ok(z)) = (
                            parts[0].parse::<u64>(),
                            parts[1].parse::<u32>(),
                            parts[2].parse::<f32>(),
                            parts[3].parse::<f32>(),
                            parts[4].parse::<f32>(),
                        ) {
                            st.drops.insert(id, (w, Vec3 { x, y, z }));
                            let _ = g.notify("Otro jugador soltó un arma cerca (F4 para recoger).");
                        }
                    }
                }
            } else if data.starts_with(b"PICKUP ") {
                if let Ok(s) = core::str::from_utf8(&data[7..]) {
                    if let Ok(id) = s.trim().parse::<u64>() {
                        st.drops.remove(&id);
                    }
                }
            } else if data.starts_with(b"RACE ") {
                if let Ok(s) = core::str::from_utf8(&data[5..]) {
                    let parts: Vec<&str> = s.split_ascii_whitespace().collect();
                    if parts.len() >= 4 {
                        if let (Ok(x), Ok(y), Ok(z)) = (parts[0].parse::<f32>(), parts[1].parse::<f32>(), parts[2].parse::<f32>()) {
                            let label = parts[3].replace('_', " ");
                            st.race_goal = Some((Vec3 { x, y, z }, label.clone()));
                            let _ = g.big_message("CARRERA INICIADA", &alloc::format!("Meta: {label} (GO!)"), 3.5);
                            st.chat_log.push(alloc::format!("[Carrera]: Meta -> {label}!"));
                            if st.chat_log.len() > 6 {
                                st.chat_log.remove(0);
                            }
                            st.chat_last_at = now;
                        }
                    }
                }
            } else if data.starts_with(b"WIN ") {
                if let Ok(s) = core::str::from_utf8(&data[4..]) {
                    let winner = s.trim();
                    if !winner.is_empty() {
                        st.race_goal = None;
                        let _ = g.big_message("CARRERA TERMINADA", &alloc::format!("Ganador: {winner}!"), 4.0);
                        st.chat_log.push(alloc::format!("[Carrera]: {winner} gano la carrera!"));
                        if st.chat_log.len() > 6 {
                            st.chat_log.remove(0);
                        }
                        st.chat_last_at = now;
                    }
                }
            } else if data.starts_with(b"BYE ") {
                if let Ok(s) = core::str::from_utf8(&data[4..]) {
                    if let Ok(id) = s.trim().parse::<u32>() {
                        if let Some(ep) = st.extra_peers.remove(&id) {
                            delete_handle(g, ep.handle, false);
                            if let Some(b) = ep.blip {
                                let _ = g.remove_blip(b);
                            }
                            let who = if ep.name.is_empty() { String::from("Un jugador") } else { ep.name };
                            st.chat_log.push(alloc::format!("[Server]: {who} se desconecto"));
                            if st.chat_log.len() > 6 {
                                st.chat_log.remove(0);
                            }
                            st.chat_last_at = now;
                        }
                    }
                }
            } else if data.starts_with(b"KILL ") {
                if let Ok(s) = core::str::from_utf8(&data[5..]) {
                    let victim = s.trim();
                    if !victim.is_empty() {
                        st.chat_log.push(alloc::format!("[Killfeed]: {victim} ha caido"));
                        if st.chat_log.len() > 6 {
                            st.chat_log.remove(0);
                        }
                        st.chat_last_at = now;
                    }
                }
            } else if data.starts_with(b"STATUS ") {
                if let Ok(s) = core::str::from_utf8(&data[7..]) {
                    let mut it = s.splitn(2, ' ');
                    if let Some(cnt) = it.next().and_then(|v| v.trim().parse::<u32>().ok()) {
                        st.vps_online = true;
                        st.vps_players = cnt;
                        st.vps_names = it
                            .next()
                            .unwrap_or("")
                            .trim()
                            .split(',')
                            .map(|x| x.trim())
                            .filter(|x| !x.is_empty())
                            .map(String::from)
                            .collect();
                    }
                }
            } else if data.starts_with(b"AUTH_OK") {
                let _ = g.notify("Cuenta verificada en el VPS!");
            } else if data.starts_with(b"AUTH_FAIL") {
                let _ = g.notify("PIN incorrecto para ese nombre!");
            } else if data.starts_with(b"RESTORE ") {
                if let Ok(s) = core::str::from_utf8(&data[8..]) {
                    let parts: Vec<&str> = s.split_ascii_whitespace().collect();
                    if parts.len() >= 4 {
                        if let (Ok(x), Ok(y), Ok(z), Ok(h)) = (
                            parts[0].parse::<f32>(),
                            parts[1].parse::<f32>(),
                            parts[2].parse::<f32>(),
                            parts[3].parse::<f32>(),
                        ) {
                            st.saved_spawn = Some((Vec3 { x, y, z }, h));
                        }
                    }
                }
            } else if data.starts_with(b"PONG ") {
                if let Ok(s) = core::str::from_utf8(&data[5..]) {
                    if let Ok(ts) = s.trim().parse::<u64>() {
                        st.ping_ms = now.saturating_sub(ts).min(9999) as u32;
                    }
                }
            } else if data.starts_with(b"R ") {
                // "R host Nombre" / "R guest Nombre".
                let line = core::str::from_utf8(data).unwrap_or("");
                let mut w = line.splitn(3, ' ').skip(1);
                st.host = w.next() == Some("host");
                st.my_name = w.next().unwrap_or("").trim().chars().filter(|c| !c.is_control()).take(24).collect();
            } else if let Some(p) = parse(data) {
                let fid = p.from_id;
                if st.primary_id == 0 && fid != 0 {
                    st.primary_id = fid;
                }
                if fid == 0 || fid == st.primary_id {
                    newest = Some(p);
                } else {
                    update_extra_peer(g, &mut st.extra_peers, fid, &p, now);
                }
            }
        }
    }
    let me = g.player()?;
    let alive = me.is_alive();
    if st.was_alive && !alive {
        let who = if st.my_name.is_empty() { String::from("Jugador") } else { st.my_name.clone() };
        push_chat(st, now, "Killfeed", &alloc::format!("{who} ha caido"));
        if let Some(udp) = st.udp.as_ref() {
            let mut msg = String::new();
            let _ = writeln!(msg, "KILL {who}");
            udp.send(BRIDGE_PORT, msg.as_bytes());
        }
    }
    st.was_alive = alive;
    let p = me.position()?;
    if let Some((goal, _)) = &st.race_goal {
        if dist(p, *goal) < 15.0 {
            let winner = if st.my_name.is_empty() { String::from("Jugador") } else { st.my_name.clone() };
            st.race_goal = None;
            if let Some(udp) = st.udp.as_ref() {
                let mut msg = String::new();
                let _ = writeln!(msg, "WIN {winner}");
                udp.send(BRIDGE_PORT, msg.as_bytes());
            }
            let _ = g.big_message("GANASTE LA CARRERA!", &winner, 4.0);
            push_chat(st, now, "Carrera", &alloc::format!("{winner} gano la carrera!"));
        }
    }
    // En el menú y la carga el jugador está en el origen: no hay mundo donde poner al otro.
    if p.x.abs() < 50.0 && p.y.abs() < 50.0 {
        return Ok(());
    }
    st.seq += 1;
    // Diagnóstico cada 3 s: ritmo del mod y dónde está el fantasma respecto de vos.
    st.diag_ticks += 1;
    if now.saturating_sub(st.diag_at) >= 3_000 {
        let secs = now.saturating_sub(st.diag_at).max(1) as f32 / 1000.0;
        let ghost = st.ghost.and_then(|h| g.ped_from_handle(h));
        match ghost {
            Some(gp) => {
                let at = gp.position().unwrap_or(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
                viper::log!(
                    "diag: {:.1} ticks/s, fantasma vivo={} en ({:.1}, {:.1}, {:.1}), a {:.1} m tuyo, modelo {:#x}",
                    st.diag_ticks as f32 / secs, gp.is_alive(), at.x, at.y, at.z, dist(at, p),
                    gp.model().map_or(0, |m| m.hash())
                );
            }
            None => viper::log!("diag: {:.1} ticks/s, sin fantasma (handle {})", st.diag_ticks as f32 / secs, if st.ghost.is_some() { "inválido" } else { "ninguno" }),
        }
        st.diag_at = now;
        st.diag_ticks = 0;
    }
    let packet = make_packet(g, st, p, me.heading()?)?;
    if let Some(udp) = st.udp.as_ref() {
        udp.send(BRIDGE_PORT, packet.as_bytes());
        if now.saturating_sub(st.last_ping_sent) >= 1_000 {
            st.last_ping_sent = now;
            let mut ping_msg = String::new();
            let _ = writeln!(ping_msg, "PING {now}");
            udp.send(BRIDGE_PORT, ping_msg.as_bytes());
        }
    }

    if let Some(peer) = newest {
        if peer.seq != st.peer_seq {
            st.peer_seq = peer.seq;
            st.peer_seen_at = now;
            st.peer_at = peer.at.map(|a| a.0);
            if let Some(n) = &peer.name {
                st.peer_name = n.clone();
            }
            extras(g, st, &peer);
            if st.host {
                apply_damage(g, st, &peer);
            }
            follow(g, st, &peer)?;
            if !st.host {
                mirror_world(g, st, &peer, now)?;
            }
        }
    }
    if (st.ghost.is_some() || st.mirroring) && now.saturating_sub(st.peer_seen_at) > STALE_MS {
        remove_all(g, st);
        g.notify("El otro jugador se desconecto.")?;
    }
    Ok(())
}

/// Lo que se manda: el jugador, su auto y, el anfitrión, su hora, clima y lo que hay cerca.
/// Chat, búsqueda y ropa del otro; y tu ropa, releída cada 5 s.
fn extras(g: &Game, st: &mut State, peer: &Packet) {
    if let Some(ms) = peer.peer_ping {
        st.peer_ping_ms = ms;
    }
    if !st.motd_shown {
        st.motd_shown = true;
        let _ = g.big_message("Blacksi MP Beta", "v0.9.2 · Servidor VPS Ducks", 3.5);
        push_chat(st, g.now_ms(), "Server", "Blacksi MP Beta (v0.9.2) - Bienvenido!");
    }
    let now = g.now_ms();
    if now.saturating_sub(st.outfit_read_at) > 5_000 {
        st.outfit_read_at = now;
        if let Ok(me) = g.player() {
            if let Ok(o) = viper::appearance::Outfit::of(g, &*me) {
                st.my_outfit = o.items(g).iter().map(|i| alloc::format!("{:x}:{:x}", i.hash, i.variant)).collect::<Vec<_>>().join(",");
                o.release(g);
            }
        }
    }
    if let Some((n, text)) = &peer.chat {
        if *n != st.chat_seen {
            st.chat_seen = *n;
            let who = if st.peer_name.is_empty() { String::from("Jugador") } else { st.peer_name.clone() };
            push_chat(st, now, &who, text);
            let _ = g.notify(&alloc::format!("{who}: {text}"));
        }
    }
    // Búsqueda compartida: si al otro le sube, a vos también (bajarla es de cada uno).
    if let Some(w) = peer.wanted {
        if w > st.peer_wanted {
            if let Ok(me) = g.player() {
                if me.wanted_level().is_ok_and(|mine| mine < w) {
                    let _ = me.set_wanted_level(w);
                }
            }
        }
        st.peer_wanted = w;
    }
    // La ropa del otro en el fantasma, cuando cambia.
    if let (Some(o), Some(ghost)) = (peer.outfit.as_ref(), st.ghost.and_then(|h| g.ped_from_handle(h))) {
        if *o != st.peer_outfit_worn && st.ghost_born.is_none() && apply_outfit_str(g, &ghost, o) {
            st.peer_outfit_worn = o.clone();
        }
    }
    // Ropa de NPCs sincronizados desde el Host.
    for (id, o) in &peer.npc_outfits {
        if let Some(p) = st.puppets.get(id) {
            if !p.car {
                if let Some(ped) = g.ped_from_handle(p.handle) {
                    let _ = apply_outfit_str(g, &ped, o);
                }
            }
        }
    }
}

fn apply_outfit_str(g: &Game, ped: &viper::Ped, o: &str) -> bool {
    if let Ok(outfit) = viper::appearance::Outfit::new(g) {
        let items = o.split(',').filter_map(|it| {
            let (h, v) = it.split_once(':')?;
            Some(viper::appearance::Item { hash: u32::from_str_radix(h, 16).ok()?, variant: u32::from_str_radix(v, 16).ok()? })
        });
        let mut ok = true;
        for it in items {
            ok &= outfit.add(g, it).is_ok();
        }
        let applied = ok && outfit.apply(g, ped, |_, _| Ok(())).is_ok();
        outfit.release(g);
        applied
    } else {
        false
    }
}
fn compass(dx: f32, dy: f32) -> &'static str {
    let (ax, ay) = (dx.abs(), dy.abs());
    match (ay > ax * 2.0, ax > ay * 2.0) {
        (true, _) => if dy > 0.0 { "norte" } else { "sur" },
        (_, true) => if dx > 0.0 { "este" } else { "oeste" },
        _ => match (dy > 0.0, dx > 0.0) {
            (true, true) => "noreste",
            (true, false) => "noroeste",
            (false, true) => "sureste",
            (false, false) => "suroeste",
        },
    }
}

fn make_packet(g: &Game, st: &State, p: Vec3, heading: f32) -> Result<String> {
    let me = g.player()?;
    let mut out = String::new();
    let pvel = me.entity().velocity().unwrap_or(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
    let _ = writeln!(out, "P {} {} {} {} {} {} {} {}", st.seq, p.x, p.y, p.z, heading, pvel.x, pvel.y, pvel.z);
    if let Some((n, t)) = &st.my_chat {
        let _ = writeln!(out, "M {n} {t}");
    }
    if let Ok(w) = me.wanted_level() {
        let _ = writeln!(out, "Q {w}");
    }
    if !st.my_outfit.is_empty() {
        let _ = writeln!(out, "O {}", st.my_outfit);
    }
    if !st.my_name.is_empty() {
        let _ = writeln!(out, "U {}", st.my_name);
    }
    if st.ping_ms > 0 {
        let _ = writeln!(out, "Z {}", st.ping_ms);
    }
    let weapon = me.weapon_in_hand().ok().flatten().map_or(0, |w| w.hash());
    let attacking = viper::controls::pressed(g, viper::controls::ATTACK);
    let _ = writeln!(out, "A {weapon} {}", attacking as u8);
    if let Some(v) = me.vehicle()? {
        let mine = me.entity().address();
        let seat = v.occupants()?.into_iter().find(|(_, o)| o.entity().address() == mine).map_or(-1, |(s, _)| s.script_index());
        let at = v.position()?;
        let vel = v.entity().velocity().unwrap_or(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
        let _ = writeln!(out, "C {} {} {} {} {} {} {} {} {}", v.model()?.hash(), at.x, at.y, at.z, v.heading()?, seat, vel.x, vel.y, vel.z);
    }
    if st.host {
        let (h, m) = g.clock();
        let w = g.weather_state();
        let _ = writeln!(out, "T {h} {m}");
        let _ = writeln!(out, "W {} {} {}", w.from, w.to, w.blend);
        // Lo del juego (ambiente) cerca tuyo y cerca del invitado: el fantasma y su auto no.
        let mut cars: Vec<viper::Vehicle> = g.nearby_vehicles(WORLD_M)?;
        let mut peds: Vec<viper::Ped> = g.nearby_peds(WORLD_M)?;
        if let Some(other) = st.peer_at {
            cars.extend(g.entities_near(viper::EntityKind::Vehicle, other, WORLD_M).unwrap_or_default().into_iter().filter_map(|e| e.as_vehicle()));
            peds.extend(g.peds_near(other, WORLD_M));
        }
        let mut seen: Vec<usize> = Vec::new();
        let zero = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
        for v in cars.into_iter().filter(|v| v.entity().is_ambient().unwrap_or(false)) {
            let id = v.entity().address();
            if seen.contains(&id) || seen.len() >= MAX_CARS {
                continue;
            }
            seen.push(id);
            let (at, vel) = (v.position()?, v.entity().velocity().unwrap_or(zero));
            let _ = writeln!(out, "V {id} {} {} {} {} {} {} {} {}", v.model()?.hash(), at.x, at.y, at.z, v.heading()?, vel.x, vel.y, vel.z);
        }
        let cars_seen = seen.len();
        for n in peds.into_iter().filter(|n| n.entity().is_ambient().unwrap_or(false)) {
            let id = n.entity().address();
            if seen.contains(&id) || seen.len() - cars_seen >= MAX_PEDS {
                continue;
            }
            seen.push(id);
            let at = n.position()?;
            let hp = if n.is_alive() { n.health().unwrap_or(-1) } else { 0 };
            let _ = writeln!(out, "N {id} {} {} {} {} {} 0 0 0 {hp}", n.model()?.hash(), at.x, at.y, at.z, n.heading()?);
        }
    } else {
        for (seq, id, amount, _) in &st.damage_out {
            let _ = writeln!(out, "D {seq} {id} {amount}");
        }
    }
    Ok(out)
}

/// Lleva al fantasma hacia el otro: a pie, en su auto (una copia) o sentado en el tuyo.
fn follow(g: &Game, st: &mut State, peer: &Packet) -> Result<()> {
    let Some((at, heading)) = peer.at else { return Ok(()) };
    let ghost = match st.ghost.and_then(|h| g.ped_from_handle(h)).filter(|p| p.is_alive()) {
        Some(p) => p,
        None => {
            // Devuelve ModelStreaming mientras carga el modelo: el próximo tick reintenta.
            let p = g.spawn_ped(g.player()?.model()?, at, heading)?;
            p.set_relationship_group(RelationshipGroup::PLAYER)?;
            st.ghost_blip = g.add_blip_on_ped(BlipType::FRIENDLY, &p).ok();
            st.shown_name.clear();
            dress_like_me(g, &p);
            st.ghost = Some(p.handle()?);
            st.ghost_born = Some(g.now_ms());
            st.walking_to = None;
            g.notify("Se conecto el otro jugador.")?;
            return Ok(());
        }
    };

    if st.ghost_born.is_some_and(|t| g.now_ms().saturating_sub(t) > 4_000) {
        st.ghost_born = None;
        dress_like_me(g, &ghost);
    }
    if let (Some(blip), Some(name)) = (st.ghost_blip, peer.name.as_ref()) {
        if *name != st.shown_name && g.set_blip_name(blip, name).is_ok() {
            st.shown_name = name.clone();
        }
    }
    if let Some(car) = peer.car {
        let seat = Seat::from_script_index(car.seat).unwrap_or(Seat::Driver);
        // ¿Va en tu auto? (mismo modelo, en el mismo lugar): se sienta ahí.
        let copy_addr = st.ghost_car.and_then(|(h, _)| g.vehicle_from_handle(h)).map(|v| v.entity().address());
        if let Some(mine) = g.player()?.vehicle()?.filter(|v| Some(v.entity().address()) != copy_addr) {
            if mine.model()?.hash() == car.model && dist(mine.position()?, car.at) < 8.0 {
                remove_ghost_car(g, st);
                if !in_vehicle(&ghost, &mine)? {
                    let _ = ghost.put_in_vehicle(&mine, seat);
                }
                return Ok(());
            }
        }
        // Su propio auto: una copia que sigue su posición.
        let existing = st.ghost_car.filter(|(_, m)| *m == car.model).and_then(|(h, _)| g.vehicle_from_handle(h)).filter(|v| v.is_alive());
        let copy = match existing {
            Some(v) => v,
            None => {
                remove_ghost_car(g, st);
                let v = g.spawn_vehicle(Model::from_hash(car.model), car.at, car.heading)?;
                st.ghost_car = Some((v.entity().handle()?, car.model));
                st.ghost_car_last = None;
                v
            }
        };
        steer(&copy.entity(), car.at, car.vel, car.heading);
        if !in_vehicle(&ghost, &copy)? {
            let _ = ghost.put_in_vehicle(&copy, seat);
        }
        st.walking_to = None;
        return Ok(());
    }

    // A pie.
    if st.ghost_car.is_some() {
        remove_ghost_car(g, st);
        ghost.teleport(at)?;
    }
    if act(g, st, &ghost, peer)? {
        return Ok(());
    }
    let here = ghost.position()?;
    let vel = peer.vel.unwrap_or(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
    let spd = sqrt(vel.x * vel.x + vel.y * vel.y);
    let target = if spd > 0.4 {
        Vec3 { x: at.x + vel.x * 0.08, y: at.y + vel.y * 0.08, z: at.z }
    } else {
        at
    };
    let d = dist(here, target);
    if d > SNAP_M {
        ghost.teleport(at)?;
        ghost.set_heading(heading)?;
        st.walking_to = None;
    } else if d > NEAR_M || spd > 0.4 {
        let blend = if d > 7.0 || spd > 5.2 {
            Gait::Sprint
        } else {
            Gait::Blend((spd / 2.2).clamp(0.8, 3.0))
        };
        if st.walking_to.is_none_or(|w| dist(w, target) > 0.45) {
            ghost.go_to(target, blend)?;
            st.walking_to = Some(target);
        }
    } else if st.walking_to.take().is_some() {
        ghost.clear_tasks()?;
        let _ = ghost.turn_to(heading, Some(400));
    }
    Ok(())
}

/// Copia lo que hace el otro con las manos: el arma que tiene y, si ataca, el fantasma pelea con
/// quien tenga más cerca (vos incluido). `true` mientras pelea: entonces no se lo hace caminar.
fn act(g: &Game, st: &mut State, ghost: &viper::Ped, peer: &Packet) -> Result<bool> {
    let Some((weapon, attacking)) = peer.action else { return Ok(false) };
    if weapon != st.ghost_weapon {
        st.ghost_weapon = weapon;
        let _ = if weapon == 0 { ghost.holster_weapon() } else { g.give_weapon(ghost, viper::Weapon::from_hash(weapon), 9999) };
    }
    let now = g.now_ms();
    if attacking && now.saturating_sub(st.fight_at) > 1_500 {
        let mine = ghost.entity().address();
        let here = ghost.position()?;
        let target = g
            .nearby_peds(40.0)?
            .into_iter()
            .filter(|n| n.entity().address() != mine && n.is_alive())
            .filter_map(|n| Some((dist(n.position().ok()?, here), n)))
            .filter(|(d, _)| *d < if weapon == 0 { 4.0 } else { 30.0 })
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal))
            .map(|(_, n)| n);
        if let Some(t) = target {
            ghost.fight(&t)?;
            st.fight_at = now;
            st.walking_to = None;
        }
    }
    Ok(now.saturating_sub(st.fight_at) < 1_500)
}

/// Viste a `ped` con la ropa que llevás vos (los protagonistas creados por un mod vienen sin ropa).
fn dress_like_me(g: &Game, ped: &viper::Ped) {
    let me = match g.player() {
        Ok(me) => me,
        Err(_) => return,
    };
    match viper::appearance::Outfit::of(g, &*me) {
        Ok(o) => {
            if let Err(e) = o.apply(g, ped, |_, r| {
                viper::log!("blacksi-mp: ropa del fantasma: {r:?}");
                Ok(())
            }) {
                viper::log!("blacksi-mp: no pude vestir al fantasma: {e:?}");
            }
            o.release(g);
        }
        Err(e) => viper::log!("blacksi-mp: no pude leer tu ropa: {e:?}"),
    }
}

fn in_vehicle(p: &viper::Ped, v: &viper::Vehicle) -> Result<bool> {
    let me = p.entity().address();
    Ok(v.occupants()?.iter().any(|(_, o)| o.entity().address() == me))
}

/// El invitado copia el mundo del anfitrión: hora, clima, tráfico y peatones cercanos.
fn mirror_world(g: &Game, st: &mut State, peer: &Packet, now: u64) -> Result<()> {
    if peer.clock.is_none() && peer.things.is_empty() {
        return Ok(());
    }
    if now.saturating_sub(st.world_synced_at) > WORLD_SYNC_MS {
        st.world_synced_at = now;
        if let Some((h, m)) = peer.clock {
            let _ = g.set_clock(h, m);
        }
        if let Some((from, to, blend)) = peer.weather {
            let _ = g.set_weather_state(from, to, blend.clamp(0.0, 1.0));
        }
    }
    if !st.mirroring {
        st.mirroring = true;
        let _ = g.set_traffic_density(Some(0.0));
        g.notify("Mundo del anfitrion: trafico y peatones copiados.")?;
    }

    // Lo propio del invitado (ambiente) se va de a poco: lo reemplazan los títeres. Con estrellas
    // no: así quedan sus patrulleros y la policía lo persigue de verdad.
    let wanted = g.player().ok().and_then(|me| me.wanted_level().ok()).unwrap_or(0);
    let mut gone = if wanted > 0 { DELETES_PER_TICK } else { 0 };
    for v in g.nearby_vehicles(WORLD_M)? {
        if gone >= DELETES_PER_TICK {
            break;
        }
        let empty_or_ambient = v.occupants().map_or(true, |o| o.iter().all(|(_, p)| p.entity().is_ambient().unwrap_or(true)));
        if v.entity().is_ambient().unwrap_or(false) && empty_or_ambient {
            let _ = v.entity().delete();
            gone += 1;
        }
    }
    for n in g.nearby_peds(WORLD_M)? {
        if gone >= DELETES_PER_TICK {
            break;
        }
        if n.entity().is_ambient().unwrap_or(false) {
            let _ = n.entity().delete();
            gone += 1;
        }
    }

    // Títeres: los que ya no están en el paquete se van; los nuevos aparecen; el resto se mueve.
    let keep: Vec<u64> = peer.things.iter().map(|t| t.id).collect();
    let old: Vec<u64> = st.puppets.keys().copied().filter(|id| !keep.contains(id)).collect();
    for id in old {
        if let Some(p) = st.puppets.remove(&id) {
            delete_handle(g, p.handle, p.car);
        }
    }
    st.damage_out.retain(|d| now.saturating_sub(d.3) < 3_000);
    let mut made = 0;
    for t in &peer.things {
        let alive = st.puppets.get(&t.id).filter(|p| p.model == t.model).is_some_and(|p| exists(g, p.handle, p.car));
        if !alive {
            if made >= SPAWNS_PER_TICK {
                continue;
            }
            if let Some(p) = st.puppets.remove(&t.id) {
                delete_handle(g, p.handle, p.car);
            }
            let handle = if t.car {
                g.spawn_vehicle(Model::from_hash(t.model), t.at, t.heading).and_then(|v| v.entity().handle())
            } else {
                g.spawn_ped(Model::from_hash(t.model), t.at, t.heading).and_then(|p| p.handle())
            };
            // ModelStreaming: el modelo se está cargando, el próximo tick lo intenta de nuevo.
            if let Ok(handle) = handle {
                st.puppets.insert(t.id, Puppet { handle, car: t.car, model: t.model, last: Some((t.at, now)), hp: -1 });
                made += 1;
            }
            continue;
        }
        let Some(p) = st.puppets.get_mut(&t.id) else { continue };
        if t.car {
            if let Some(v) = g.vehicle_from_handle(p.handle) {
                steer(&v.entity(), t.at, t.vel, t.heading);
            }
        } else if let Some(n) = g.ped_from_handle(p.handle) {
            // Salud: muerto allá, muerto acá; y el daño que le hiciste vos va al anfitrión.
            if t.hp == 0 {
                if n.is_alive() {
                    let _ = n.kill();
                }
                p.last = Some((t.at, now));
                continue;
            }
            let mine = n.health().unwrap_or(-1);
            if p.hp > 0 && mine >= 0 && mine + 5 < p.hp {
                st.damage_seq += 1;
                st.damage_out.push((st.damage_seq, t.id, p.hp - mine, now));
            }
            // La referencia para el próximo tick: lo que tiene ahora (o lo del anfitrión si no se sabe).
            p.hp = if mine > 0 { mine } else { t.hp };
            let d = n.position().map_or(99.0, |h| dist(h, t.at));
            if d > 6.0 {
                let _ = n.teleport(t.at);
                let _ = n.set_heading(t.heading);
            } else if d > 1.0 {
                let _ = n.go_to(t.at, if d > 3.0 { Gait::Run } else { Gait::Walk });
            }
        }
        p.last = Some((t.at, now));
    }
    Ok(())
}

/// Lleva una entidad copiada hacia donde está la original sin saltos: le da su velocidad más una
/// corrección hacia la posición; solo la teletransporta si quedó a más de 5 m.
fn steer(e: &viper::Entity, at: Vec3, vel: Vec3, heading: f32) {
    // Lo que tarda en llegar el paquete: la original ya avanzó un poco.
    let target = Vec3 { x: at.x + vel.x * 0.15, y: at.y + vel.y * 0.15, z: at.z + vel.z * 0.15 };
    let here = e.position().unwrap_or(target);
    let off = sub(target, here);
    let moving = vel.x * vel.x + vel.y * vel.y > 0.25;
    if dist(here, target) > 5.0 {
        let _ = e.set_position(target);
        let _ = e.set_velocity(vel);
        let _ = e.set_heading(heading);
    } else if moving || off.x * off.x + off.y * off.y > 1.0 {
        // Solo en el plano: la altura la pone la física (corregirla hace rebotar la suspensión).
        let _ = e.set_velocity(Vec3 { x: vel.x + off.x * 1.5, y: vel.y + off.y * 1.5, z: vel.z });
        let _ = e.set_heading(heading);
    }
    // Quieto y en su lugar: no se toca, así los estacionados no rebotan.
}

/// El anfitrión aplica a sus NPC el daño que les hizo el invitado (a sus títeres).
fn apply_damage(g: &Game, st: &mut State, peer: &Packet) {
    if peer.damage.is_empty() {
        return;
    }
    let me = g.player().ok().and_then(|p| p.position().ok());
    let mut peds: Vec<viper::Ped> = Vec::new();
    for center in [me, st.peer_at].into_iter().flatten() {
        peds.extend(g.peds_near(center, WORLD_M + 40.0));
    }
    for &(seq, id, amount) in &peer.damage {
        if st.damage_done.contains(&seq) {
            continue;
        }
        st.damage_done.push(seq);
        if let Some(n) = peds.iter().find(|n| n.entity().address() as u64 == id) {
            let left = n.health().unwrap_or(0) - amount;
            let _ = if left <= 0 { n.kill() } else { n.damage(amount) };
        }
    }
    let keep = st.damage_done.len().saturating_sub(200);
    st.damage_done.drain(..keep);
}

fn exists(g: &Game, h: ScriptHandle, car: bool) -> bool {
    if car {
        g.vehicle_from_handle(h).is_some_and(|v| v.is_alive())
    } else {
        g.ped_from_handle(h).is_some_and(|p| p.is_alive())
    }
}

fn delete_handle(g: &Game, h: ScriptHandle, car: bool) {
    if car {
        if let Some(v) = g.vehicle_from_handle(h) {
            let _ = v.entity().delete();
        }
    } else if let Some(p) = g.ped_from_handle(h) {
        let _ = p.entity().delete();
    }
}

fn remove_ghost_car(g: &Game, st: &mut State) {
    if let Some((h, _)) = st.ghost_car.take() {
        delete_handle(g, h, true);
    }
    st.ghost_car_last = None;
}

fn update_extra_peer(g: &Game, extras: &mut BTreeMap<u32, ExtraPeer>, id: u32, peer: &Packet, now: u64) {
    let Some((at, heading)) = peer.at else { return };
    if let Some(ep) = extras.get_mut(&id) {
        ep.seen_at = now;
        if let Some(name) = peer.name.as_ref() {
            if ep.name != *name {
                ep.name = name.clone();
                if let Some(b) = ep.blip {
                    let _ = g.set_blip_name(b, name);
                }
            }
        }
        if let Some(ped) = g.ped_from_handle(ep.handle).filter(|p| p.is_alive()) {
            let vel = peer.vel.unwrap_or(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
            let spd = sqrt(vel.x * vel.x + vel.y * vel.y);
            let target = if spd > 0.4 {
                Vec3 { x: at.x + vel.x * 0.08, y: at.y + vel.y * 0.08, z: at.z }
            } else {
                at
            };
            if let Ok(here) = ped.position() {
                let d = dist(here, target);
                if d > SNAP_M {
                    let _ = ped.teleport(at);
                    let _ = ped.set_heading(heading);
                    ep.walking_to = None;
                } else if d > NEAR_M || spd > 0.4 {
                    let blend = if d > 7.0 || spd > 5.2 {
                        Gait::Sprint
                    } else {
                        Gait::Blend((spd / 2.2).clamp(0.8, 3.0))
                    };
                    if ep.walking_to.is_none_or(|w| dist(w, target) > 0.45) {
                        let _ = ped.go_to(target, blend);
                        ep.walking_to = Some(target);
                    }
                } else if ep.walking_to.take().is_some() {
                    let _ = ped.clear_tasks();
                    let _ = ped.turn_to(heading, Some(400));
                }
            }
        }
    } else if extras.len() < 31 {
        if let Ok(me) = g.player() {
            if let Ok(model) = me.model() {
                if let Ok(p) = g.spawn_ped(model, at, heading) {
                    let _ = p.set_relationship_group(RelationshipGroup::PLAYER);
                    let blip = g.add_blip_on_ped(BlipType::FRIENDLY, &p).ok();
                    let name = peer.name.clone().unwrap_or_default();
                    if let (Some(b), false) = (blip, name.is_empty()) {
                        let _ = g.set_blip_name(b, &name);
                    }
                    dress_like_me(g, &p);
                    if let Ok(handle) = p.handle() {
                        extras.insert(id, ExtraPeer { handle, blip, name, seen_at: now, walking_to: None });
                    }
                }
            }
        }
    }
}

fn remove_all(g: &Game, st: &mut State) {
    st.primary_id = 0;
    for (_, ep) in core::mem::take(&mut st.extra_peers) {
        delete_handle(g, ep.handle, false);
        if let Some(b) = ep.blip {
            let _ = g.remove_blip(b);
        }
    }
    if let Some(h) = st.ghost {
        match g.ped_from_handle(h) {
            // Si el juego no lo deja borrar, el handle se guarda para no crear otro encima.
            Some(p) => match p.entity().delete() {
                Ok(()) => st.ghost = None,
                Err(e) => viper::log!("blacksi-mp: no pude borrar al fantasma: {e:?}"),
            },
            None => st.ghost = None,
        }
    }
    remove_ghost_car(g, st);
    for (_, p) in core::mem::take(&mut st.puppets) {
        delete_handle(g, p.handle, p.car);
    }
    if st.mirroring {
        st.mirroring = false;
        let _ = g.set_traffic_density(None);
    }
    st.walking_to = None;
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 { x: a.x - b.x, y: a.y - b.y, z: a.z - b.z }
}

fn dist(a: Vec3, b: Vec3) -> f32 {
    let d = sub(a, b);
    sqrt(d.x * d.x + d.y * d.y + d.z * d.z)
}

/// Raíz cuadrada sin std (Newton, alcanza para distancias en metros).
fn sqrt(v: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    let mut r = if v > 1.0 { v / 2.0 } else { 1.0 };
    for _ in 0..12 {
        r = 0.5 * (r + v / r);
    }
    r
}

/// El paquete del otro (ver el comienzo del archivo). Una línea rota se ignora.
fn parse(b: &[u8]) -> Option<Packet> {
    let s = core::str::from_utf8(b).ok()?;
    let mut p = Packet::default();
    for line in s.lines() {
        let mut it = line.split_ascii_whitespace();
        let Some(kind) = it.next() else { continue };
        let w: Vec<&str> = it.collect();
        let f = |i: usize| w.get(i).and_then(|v| v.parse::<f32>().ok());
        let u = |i: usize| w.get(i).and_then(|v| v.parse::<u64>().ok());
        let v3 = |i: usize| Some(Vec3 { x: f(i)?, y: f(i + 1)?, z: f(i + 2)? });
        match kind {
            "M" => {
                let rest = line[1..].trim_start();
                if let Some((n, t)) = rest.split_once(' ') {
                    if let Ok(n) = n.parse::<u64>() {
                        p.chat = Some((n, t.chars().filter(|c| !c.is_control()).take(100).collect()));
                    }
                }
            }
            "ID" => {
                if let Some(id) = u(0) {
                    p.from_id = id as u32;
                }
            }
            "A" => p.action = u(0).map(|w| (w as u32, u(1) == Some(1))),
            "Z" => p.peer_ping = u(0).map(|ms| ms.min(9999) as u32),
            "NO" => {
                if let (Some(id), Some(o)) = (u(0), w.get(1)) {
                    p.npc_outfits.push((id, o.chars().take(1500).collect()));
                }
            }
            "Q" => p.wanted = u(0).map(|w| w.min(6) as u32),
            "O" => p.outfit = w.first().map(|o| o.chars().take(4000).collect()),
            "U" => {
                let n: String = line[1..].trim().chars().filter(|c| !c.is_control()).take(24).collect();
                if !n.is_empty() {
                    p.name = Some(n);
                }
            }
            "P" => {
                if let (Some(seq), Some(at), Some(h)) = (u(0), v3(1), f(4)) {
                    p.seq = seq;
                    p.at = Some((at, h));
                    p.vel = v3(5);
                }
            }
            "C" => {
                if let (Some(model), Some(at), Some(heading), Some(seat)) = (u(0), v3(1), f(4), w.get(5).and_then(|v| v.parse::<i32>().ok())) {
                    let vel = v3(6).unwrap_or(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
                    p.car = Some(Car { model, at, heading, seat, vel });
                }
            }
            "D" => {
                if let (Some(seq), Some(id), Some(amount)) = (u(0), u(1), w.get(2).and_then(|v| v.parse::<i32>().ok())) {
                    p.damage.push((seq, id, amount.clamp(0, 10_000)));
                }
            }
            "T" => {
                if let (Some(h), Some(m)) = (u(0), u(1)) {
                    p.clock = Some((h as u32 % 24, m as u32 % 60));
                }
            }
            "W" => {
                if let (Some(a), Some(b), Some(c)) = (u(0), u(1), f(2)) {
                    p.weather = Some((a as u32, b as u32, c));
                }
            }
            "V" | "N" => {
                if let (Some(id), Some(model), Some(at), Some(heading)) = (u(0), u(1), v3(2), f(5)) {
                    let vel = v3(6).unwrap_or(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
                    let hp = w.get(9).and_then(|v| v.parse::<i32>().ok()).unwrap_or(-1);
                    p.things.push(Thing { id, car: kind == "V", model, at, heading, vel, hp });
                }
            }
            _ => {}
        }
    }
    (p.seq > 0).then_some(p)
}
