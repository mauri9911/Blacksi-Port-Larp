//! Blacksi Bench: una escena fija para medir fps entre corridas. Al cargar la partida (y unos
//! segundos más, por si el juego pisa algo) pone al jugador siempre en el mismo lugar y rumbo, la
//! hora en las 12:00 congelada, el clima despejado, y sin tráfico ni autos estacionados nuevos.
//! Sin teclas: se instala solo para medir y se saca después.
//!
//! El lugar sale de `[mod] bench_at = "x,y,z,rumbo"` en viper.toml; por defecto, la calle del
//! comienzo de la partida de Blacksi Port.
//!
//! `bench_mode`: `still` (por defecto, la cámara quieta), `turn` (la cámara gira sobre sí misma a
//! 60 grados por segundo: los tirones al mover la cámara) o `drive` (cámara y jugador van y vienen
//! en línea recta a 30 m/s por 1.500 m: lo que el juego carga al andar rápido en auto).

#![no_std]

extern crate alloc;

use alloc::rc::Rc;
use core::cell::Cell;

use viper::{Camera, Flow, Game, Mod, Result, Rotation, Vec3};

viper::register!(register);

/// Cada cuánto se vuelve a fijar la escena (ms): toda la corrida, por si el juego pisa algo.
const EVERY_MS: u64 = 1_000;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Still,
    Turn,
    Drive,
}

/// Grados por segundo del modo `turn`; metros por segundo y largo del tramo del modo `drive`.
const TURN_DEG_S: f32 = 60.0;
const DRIVE_M_S: f32 = 30.0;
const DRIVE_M: f32 = 1500.0;

fn register(m: &mut Mod) {
    let mode = match m.setting("bench_mode") {
        Some("turn") => Mode::Turn,
        Some("drive") => Mode::Drive,
        _ => Mode::Still,
    };
    let at = m
        .setting("bench_at")
        .and_then(|s| {
            let v: alloc::vec::Vec<f32> = s.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            (v.len() == 4).then(|| (Vec3 { x: v[0], y: v[1], z: v[2] }, v[3]))
        })
        .unwrap_or((Vec3 { x: -2270.0, y: -5711.0, z: 4.2 }, 0.0));
    m.on_start(move |g| {
        // Dónde cargó la partida, antes de mover nada: para usarlo como `bench_at`.
        if let Ok(me) = g.player() {
            if let (Ok(p), Ok(h)) = (me.position(), me.heading()) {
                viper::log!("bench: la partida cargó en bench_at = \"{:.1},{:.1},{:.1},{:.3}\"", p.x, p.y, p.z, h);
            }
        }
        // Una cámara propia: la del juego se acomoda sola y, sin tocar nada, pasea.
        let cam: Rc<Cell<Option<Camera>>> = Rc::new(Cell::new(None));
        let c = cam.clone();
        g.every(EVERY_MS, move |g| {
            if let Err(e) = hold(g, at, &c) {
                viper::log!("bench: {e:?}");
            }
            Ok(Flow::Continue)
        });
        if mode != Mode::Still {
            // El movimiento, cada vez que el juego llama al mod.
            let began = g.now_ms();
            let mut last_tp = 0u64;
            g.every(0, move |g| {
                let Some(c) = cam.get() else { return Ok(Flow::Continue) };
                let secs = (g.now_ms() - began) as f32 / 1000.0;
                let (pos, yaw) = view(mode, at, secs);
                let _ = c.set_rotation(Rotation { pitch: -0.15, roll: 0.0, yaw });
                if mode == Mode::Drive {
                    let _ = c.set_position(Vec3 { z: at.0.z + 1.6, ..pos });
                    // El jugador acompaña: el juego carga lo que hay alrededor suyo.
                    if g.now_ms() - last_tp > 250 {
                        last_tp = g.now_ms();
                        if let Ok(me) = g.player() {
                            let _ = me.teleport(Vec3 { z: at.0.z, ..pos });
                        }
                    }
                }
                Ok(Flow::Continue)
            });
        }
        Ok(())
    });
}

/// Dónde está y hacia dónde mira la cámara a los `secs` segundos de empezar.
fn view(mode: Mode, (at, heading): (Vec3, f32), secs: f32) -> (Vec3, f32) {
    match mode {
        Mode::Still => (at, heading),
        Mode::Turn => (at, heading + (TURN_DEG_S * secs).to_radians()),
        Mode::Drive => {
            // Ida y vuelta por el mismo tramo, mirando siempre hacia adelante del movimiento.
            let span = 2.0 * DRIVE_M / DRIVE_M_S;
            let t = libm::fmodf(secs, span);
            let (d, yaw) = if t < span / 2.0 { (t * DRIVE_M_S, heading) } else { ((span - t) * DRIVE_M_S, heading + core::f32::consts::PI) };
            let pos = Vec3 { x: at.x - libm::sinf(heading) * d, y: at.y + libm::cosf(heading) * d, z: at.z };
            (pos, yaw)
        }
    }
}

fn hold(g: &Game, (at, heading): (Vec3, f32), cam: &Cell<Option<Camera>>) -> Result<()> {
    g.set_clock(12, 0)?;
    g.freeze_clock(true);
    if let Some(&(h, _)) = g.weather_types().iter().find(|(_, n)| n.eq_ignore_ascii_case("CLEAR")) {
        g.set_weather(h)?;
    }
    g.set_traffic_density(Some(0.0))?;
    g.set_parked_vehicle_density(Some(0.0))?;
    let me = g.player()?;
    if cam.get().is_none() {
        me.teleport(at)?;
        me.set_heading(heading)?;
    }
    if cam.get().is_none_or(|c| !c.exists()) {
        // Atrás y arriba del jugador, mirando hacia donde mira él, un poco hacia abajo.
        let back = Vec3 { x: at.x + libm::sinf(heading) * 4.0, y: at.y - libm::cosf(heading) * 4.0, z: at.z + 1.6 };
        let c = g.create_camera(back, Rotation { pitch: -0.15, roll: 0.0, yaw: heading }, 50.0)?;
        g.render_cameras(&c, 0)?;
        cam.set(Some(c));
        viper::log!("bench: cámara fija en {back:?}");
    }
    Ok(())
}

