//! Lucky TNT (Horizon) v0.3.0 — 200 unique TNTs + 20 throwable dynamites + remote detonator.
//!
//! Includes physics-driven mechanics inspired by MIT-licensed:
//! - WeirdTNT (https://github.com/mackeyScott/WeirdTNT): Attractor, Repulsor, Blink, Randomise, Chunk, Restore
//! - MoreTNT (https://github.com/Mingli29M/more-tnt): Throwable Dynamites
//!
//! Clean-room Rust implementation for Horizon 26.4.1 (`api = "0.2"`).

mod defs;

use defs::{Behavior, Category, TntDef, DYNAMITES, TNTS};
use mod_api::item::item_stack::ItemStack;
use mod_api::{
    BlockClick, BlockPart, BlockState, BlockUpdateFlags, ClipBlock, ClipFluid, Command,
    ExplosionInteraction, ExplosionSettings, Flow, Hooks, HostSide, InteractionResult, ItemKey,
    ItemPart, LevelDimension, LevelRef, LevelTickPostEvent, LevelTicksHost, NeighborChangedEvent,
    OnBlockExplodedEvent, ParticleKey, ParticleOptions, PlayerCommandEvent, RegisterCommandsEvent,
    Registrar, RegistrationContext, ServerHost, SoundSource, SpawnReason, Text, UseItemEvent,
    UseItemOnEvent,
};
use std::sync::{Arc, Mutex, OnceLock};

const MOD_ID: &str = "luckytnt";

struct RegisteredKeys {
    tnt_items: Vec<ItemKey>,
    dyn_items: Vec<ItemKey>,
    detonator_item: ItemKey,
    smoke: ParticleKey,
    flame: ParticleKey,
    explosion: ParticleKey,
    snowflake: ParticleKey,
    lava: ParticleKey,
    splash: ParticleKey,
    portal: ParticleKey,
    spark: ParticleKey,
}

static KEYS: OnceLock<RegisteredKeys> = OnceLock::new();

#[derive(Clone, Debug)]
struct PrimedTnt {
    dim: String,
    pos: [i32; 3],
    index: usize,
    fuse: i32,
    dir: [i32; 2],
    stage: u8,
    virtual_burst: bool,
}

#[derive(Clone, Debug)]
struct ThrownDynamite {
    dim: String,
    pos: [f64; 3],
    vel: [f64; 3],
    tnt_index: usize,
    age: i32,
}

struct Snapshot {
    dim: String,
    blocks: Vec<([i32; 3], BlockState)>,
}

#[derive(Default)]
struct ModState {
    pending_prime: Vec<PrimedTnt>,
    active: Vec<PrimedTnt>,
    thrown: Vec<ThrownDynamite>,
    last_snapshot: Option<Snapshot>,
    rng: u64,
}

impl ModState {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.rng;
        if x == 0 {
            x = 0x9E37_79B9_7F4A_7C15;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 32) as u32
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u32() as f64) / (u32::MAX as f64)
    }

    fn queue_prime(&mut self, dim: String, pos: [i32; 3], index: usize, dir: [i32; 2], fuse: i32) {
        if self.active.iter().any(|p| p.dim == dim && p.pos == pos)
            || self.pending_prime.iter().any(|p| p.dim == dim && p.pos == pos)
        {
            return;
        }
        self.pending_prime.push(PrimedTnt {
            dim,
            pos,
            index,
            fuse,
            dir,
            stage: 0,
            virtual_burst: false,
        });
    }
}

static STATE: OnceLock<Mutex<ModState>> = OnceLock::new();

fn state() -> &'static Mutex<ModState> {
    STATE.get_or_init(|| {
        Mutex::new(ModState {
            pending_prime: Vec::new(),
            active: Vec::new(),
            thrown: Vec::new(),
            last_snapshot: None,
            rng: 0x517C_C1B7_2722_0A95,
        })
    })
}

fn next_rand_u32() -> u32 {
    state().lock().map(|mut s| s.next_u32()).unwrap_or(1)
}

fn dim_to_id(dim: LevelDimension) -> String {
    match dim {
        LevelDimension::Overworld => "minecraft:overworld".to_owned(),
        LevelDimension::Nether => "minecraft:the_nether".to_owned(),
        LevelDimension::End => "minecraft:the_end".to_owned(),
        LevelDimension::Custom(_) => "minecraft:overworld".to_owned(),
    }
}

fn player_cardinal_dir(host: &dyn mod_api::Host, click: &BlockClick<'_>) -> [i32; 2] {
    if let Some(player) = host.player(click.player) {
        if let Some(rot) = player.entity().rotation(host) {
            let yaw = rot[0].to_radians();
            let fx = -yaw.sin() as f64;
            let fz = yaw.cos() as f64;
            return if fx.abs() >= fz.abs() {
                [if fx >= 0.0 { 1 } else { -1 }, 0]
            } else {
                [0, if fz >= 0.0 { 1 } else { -1 }]
            };
        }
    }
    let dx = (click.pos[0] as f64 + 0.5) - click.hit.point[0];
    let dz = (click.pos[2] as f64 + 0.5) - click.hit.point[2];
    if dx.abs() >= dz.abs() {
        [if dx >= 0.0 { 1 } else { -1 }, 0]
    } else {
        [0, if dz >= 0.0 { 1 } else { -1 }]
    }
}

fn is_igniter(host: &dyn mod_api::Host, stack: Option<&ItemStack>) -> bool {
    let Some(stack) = stack else {
        return false;
    };
    matches!(
        stack.item().id(host).as_str(),
        "minecraft:flint_and_steel" | "minecraft:fire_charge"
    )
}

fn block_state(host: &dyn mod_api::Host, id: &str) -> Option<BlockState> {
    let key = host.block_key(id)?;
    host.block_state_default(key)
}

fn set_block_raw(level: LevelRef, host: &mut dyn ServerHost, pos: [i32; 3], state: BlockState) {
    let _ = level.set_block(
        host,
        pos,
        state,
        BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS,
    );
}

fn set_block_saved(
    level: LevelRef,
    host: &mut dyn ServerHost,
    pos: [i32; 3],
    state: BlockState,
    buf: &mut Vec<([i32; 3], BlockState)>,
) {
    if buf.len() < 4096 {
        if let Some(old) = level.block_state(host, pos) {
            if old != state {
                buf.push((pos, old));
            }
        }
    }
    set_block_raw(level, host, pos, state);
}

fn save_snapshot(dim: &str, blocks: Vec<([i32; 3], BlockState)>) {
    if blocks.is_empty() {
        return;
    }
    if let Ok(mut st) = state().lock() {
        st.last_snapshot = Some(Snapshot {
            dim: dim.to_owned(),
            blocks,
        });
    }
}

fn is_bedrock(level: LevelRef, host: &dyn mod_api::Host, pos: [i32; 3]) -> bool {
    level
        .block_state(host, pos)
        .is_some_and(|s| s.block().id(host) == "minecraft:bedrock")
}

fn is_air(level: LevelRef, host: &dyn mod_api::Host, pos: [i32; 3]) -> bool {
    level
        .block_state(host, pos)
        .is_some_and(|s| s.block().id(host) == "minecraft:air")
}

fn safe_explode(
    level: LevelRef,
    host: &mut dyn ServerHost,
    center: [f64; 3],
    radius: f32,
    fire: bool,
) {
    let _ = level.explode(
        host,
        None,
        center,
        radius.clamp(1.0, 26.0),
        fire,
        ExplosionInteraction::Tnt,
        ExplosionSettings::default(),
    );
}

fn send_particle(
    level: LevelRef,
    host: &mut dyn ServerHost,
    key: ParticleKey,
    center: [f64; 3],
    spread: [f64; 3],
    speed: f64,
    count: i32,
) {
    let opts = ParticleOptions::simple(key);
    let _ = level.send_particles(host, &opts, None, center, spread, speed, count);
}

fn particle_by_tag(tag: u8) -> Option<ParticleKey> {
    let k = KEYS.get()?;
    Some(match tag {
        1 => k.flame,
        2 => k.explosion,
        3 => k.snowflake,
        4 => k.lava,
        5 => k.splash,
        6 => k.portal,
        7 => k.spark,
        _ => k.smoke,
    })
}

/// Pull (strength < 0) or push (strength > 0) all nearby entities toward/away from `center`.
fn push_entities(
    level: LevelRef,
    host: &mut dyn ServerHost,
    center: [f64; 3],
    radius: f64,
    strength: f64,
) {
    let min = [center[0] - radius, center[1] - radius, center[2] - radius];
    let max = [center[0] + radius, center[1] + radius, center[2] + radius];
    let Some(entities) = level.entities_in(host, min, max) else {
        return;
    };
    for ent in entities {
        let Some(pos) = ent.position(host) else {
            continue;
        };
        let dx = pos[0] - center[0];
        let dy = pos[1] - center[1];
        let dz = pos[2] - center[2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt().max(0.4);
        if dist > radius {
            continue;
        }
        let scale = strength * (1.0 - dist / radius).max(0.15) / dist;
        let lift = if strength > 0.0 { 0.45 } else { 0.05 };
        let _ = ent.push(host, [dx * scale, dy * scale + lift, dz * scale]);
    }
}

/// Teleport nearby entities randomly within `radius` (WeirdTNT BlinkTNT concept).
fn blink_entities(level: LevelRef, host: &mut dyn ServerHost, center: [f64; 3], radius: f64) {
    let min = [center[0] - radius, center[1] - radius, center[2] - radius];
    let max = [center[0] + radius, center[1] + radius, center[2] + radius];
    let Some(entities) = level.entities_in(host, min, max) else {
        return;
    };
    for ent in entities {
        let ox = ((next_rand_u32() % 24) as f64) - 12.0;
        let oz = ((next_rand_u32() % 24) as f64) - 12.0;
        let tx = center[0] + ox;
        let ty = center[1] + 2.5;
        let tz = center[2] + oz;
        let _ = ent.teleport_to(host, [tx, ty, tz], None);
    }
}

fn detonate_def(level: LevelRef, host: &mut dyn ServerHost, def: &TntDef, tnt: &PrimedTnt) {
    let cx = tnt.pos[0] as f64 + 0.5;
    let cy = tnt.pos[1] as f64 + 0.5;
    let cz = tnt.pos[2] as f64 + 0.5;
    let center = [cx, cy, cz];
    let p1 = def.p1;
    let p2 = def.p2;
    let fire = def.fire;
    let mut snap = Vec::new();

    match def.behavior {
        Behavior::Blast => {
            safe_explode(level, host, center, p1 as f32, fire);
            push_entities(level, host, center, (p1 as f64) * 1.4, 1.4);
            if p2 > 0 {
                let n = p2.clamp(2, 8) as usize;
                let off = (p1 as f64 * 0.45).max(2.5);
                for i in 0..n {
                    let a = (i as f64) * std::f64::consts::TAU / (n as f64);
                    safe_explode(
                        level,
                        host,
                        [cx + a.cos() * off, cy - 0.5, cz + a.sin() * off],
                        (p1 as f32 * 0.65).max(3.5),
                        fire,
                    );
                }
            }
        }
        Behavior::MultiRing => {
            safe_explode(level, host, center, p1 as f32, fire);
            push_entities(level, host, center, 22.0, 2.2);
            let rings = p2.clamp(1, 3) as i32;
            for ring in 1..=rings {
                let dist = ring as f64 * 7.5;
                let count = 6 + ring * 4;
                for i in 0..count {
                    let a = (i as f64) * std::f64::consts::TAU / (count as f64);
                    safe_explode(
                        level,
                        host,
                        [cx + a.cos() * dist, cy - 1.5, cz + a.sin() * dist],
                        (p1 as f32 * 0.6).max(5.0),
                        fire,
                    );
                }
            }
            if let Some(pk) = particle_by_tag(def.particle) {
                for y in 0..16 {
                    let w = if y > 10 { 5.0 } else { 1.8 };
                    send_particle(
                        level,
                        host,
                        pk,
                        [cx, cy + y as f64 * 1.4, cz],
                        [w, 0.8, w],
                        0.05,
                        22,
                    );
                }
            }
            let _ = level.play_sound(
                host,
                "minecraft:entity.generic.explode",
                center,
                SoundSource::Blocks,
                5.0,
                0.5,
            );
        }
        Behavior::Cluster => {
            if tnt.stage == 0 {
                safe_explode(level, host, center, 4.5, fire);
                let count = p1.clamp(4, 20) as usize;
                let spread = p2.clamp(4, 16) as f64;
                if let Ok(mut st) = state().lock() {
                    for i in 0..count {
                        let a = (i as f64) * std::f64::consts::TAU / (count as f64);
                        let dist = 2.5 + st.next_f64() * spread;
                        let dx = (a.cos() * dist).round() as i32;
                        let dz = (a.sin() * dist).round() as i32;
                        let dy = (st.next_f64() * 3.0).round() as i32;
                        let delay = 8 + (st.next_u32() % 28) as i32;
                        st.active.push(PrimedTnt {
                            dim: tnt.dim.clone(),
                            pos: [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz],
                            index: tnt.index,
                            fuse: delay,
                            dir: [0, 0],
                            stage: 1,
                            virtual_burst: true,
                        });
                    }
                }
            } else {
                safe_explode(level, host, center, 4.5, fire);
            }
        }
        Behavior::Bounce => {
            safe_explode(level, host, center, p1.clamp(3, 10) as f32, fire);
            let max_bounces = p2.clamp(2, 8) as u8;
            if tnt.stage < max_bounces {
                let [dx, dz] = if tnt.dir == [0, 0] { [1, 0] } else { tnt.dir };
                let step = 4 + (tnt.stage as i32 % 3);
                if let Ok(mut st) = state().lock() {
                    st.active.push(PrimedTnt {
                        dim: tnt.dim.clone(),
                        pos: [tnt.pos[0] + dx * step, tnt.pos[1], tnt.pos[2] + dz * step],
                        index: tnt.index,
                        fuse: 14,
                        dir: [dx, dz],
                        stage: tnt.stage + 1,
                        virtual_burst: true,
                    });
                }
            }
        }
        Behavior::FluidSphere => {
            safe_explode(level, host, center, (p1 as f32 * 0.9).max(5.0), fire);
            let primary = block_state(host, def.block_a);
            let rim = block_state(host, def.block_b);
            let r = p1.clamp(4, 12) as i32;
            let depth = p2.clamp(1, 5) as i32;
            for dx in -r..=r {
                for dz in -r..=r {
                    let d2 = dx * dx + dz * dz;
                    if d2 > r * r {
                        continue;
                    }
                    let px = tnt.pos[0] + dx;
                    let pz = tnt.pos[2] + dz;
                    if d2 <= (r - 2).max(1) * (r - 2).max(1) {
                        if let Some(st) = primary {
                            for dy in -depth..=0 {
                                let p = [px, tnt.pos[1] + dy, pz];
                                if !is_bedrock(level, host, p) {
                                    set_block_saved(level, host, p, st, &mut snap);
                                }
                            }
                        }
                    } else if let Some(st) = rim {
                        let p = [px, tnt.pos[1] - 1, pz];
                        if !is_bedrock(level, host, p) {
                            set_block_saved(level, host, p, st, &mut snap);
                        }
                    }
                }
            }
        }
        Behavior::ReplaceSphere => {
            let a = block_state(host, def.block_a);
            let b = block_state(host, def.block_b);
            let r = p1.clamp(3, 12) as i32;
            let mode = p2;
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        let d2 = dx * dx + dy * dy + dz * dz;
                        if d2 > r * r {
                            continue;
                        }
                        let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                        if mode != 4 && is_bedrock(level, host, p) {
                            continue;
                        }
                        match mode {
                            0 => {
                                if !is_air(level, host, p) {
                                    let st = if (dx + dy + dz).abs() % 3 == 0 { b.or(a) } else { a };
                                    if let Some(st) = st {
                                        set_block_saved(level, host, p, st, &mut snap);
                                    }
                                }
                            }
                            1 => {
                                let above = [p[0], p[1] + 1, p[2]];
                                if !is_air(level, host, p) && is_air(level, host, above) {
                                    let pick = if (next_rand_u32() % 4) == 0 { b.or(a) } else { a };
                                    if let Some(st) = pick {
                                        set_block_saved(level, host, p, st, &mut snap);
                                    }
                                }
                            }
                            2 | 4 => {
                                if let Some(st) = a {
                                    set_block_saved(level, host, p, st, &mut snap);
                                }
                            }
                            _ => {
                                let st = if (dx + dy + dz) % 2 == 0 { a } else { b.or(a) };
                                if let Some(st) = st {
                                    set_block_saved(level, host, p, st, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            if def.fire {
                safe_explode(level, host, center, 4.0, true);
            }
            let _ = level.play_sound(
                host,
                "minecraft:entity.generic.explode",
                center,
                SoundSource::Blocks,
                3.0,
                0.85,
            );
        }
        Behavior::Tunnel => {
            let [fx, fz] = if tnt.dir == [0, 0] { [1, 0] } else { tnt.dir };
            let [rx, rz] = [-fz, fx];
            let len = p1.clamp(8, 48) as i32;
            let hw = p2.clamp(1, 4) as i32;
            if let Some(air) = block_state(host, "minecraft:air") {
                for step in 0..len {
                    for side in -hw..=hw {
                        for dy in -1..=(hw + 1) {
                            let p = [
                                tnt.pos[0] + fx * step + rx * side,
                                tnt.pos[1] + dy,
                                tnt.pos[2] + fz * step + rz * side,
                            ];
                            if !is_bedrock(level, host, p) {
                                set_block_saved(level, host, p, air, &mut snap);
                            }
                        }
                    }
                }
                if fire {
                    for step in -(len / 2)..=(len / 2) {
                        for side in -1..=1_i32 {
                            for dy in -1..=2_i32 {
                                let p = [
                                    tnt.pos[0] + rx * step + fx * side,
                                    tnt.pos[1] + dy,
                                    tnt.pos[2] + rz * step + fz * side,
                                ];
                                if !is_bedrock(level, host, p) {
                                    set_block_saved(level, host, p, air, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            safe_explode(level, host, center, 3.5, false);
        }
        Behavior::Shaft => {
            let depth = p1.clamp(6, 64) as i32;
            let r = p2.clamp(1, 5) as i32;
            if let Some(air) = block_state(host, "minecraft:air") {
                for dy in 0..=depth {
                    let y = tnt.pos[1] - dy;
                    if y <= -63 {
                        break;
                    }
                    for dx in -r..=r {
                        for dz in -r..=r {
                            if dx * dx + dz * dz <= r * r {
                                let p = [tnt.pos[0] + dx, y, tnt.pos[2] + dz];
                                if !is_bedrock(level, host, p) {
                                    set_block_saved(level, host, p, air, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            safe_explode(level, host, center, 3.5, fire);
        }
        Behavior::Quarry => {
            let r = p1.clamp(4, 14) as i32;
            let h = p2.clamp(4, 16) as i32;
            if let Some(air) = block_state(host, "minecraft:air") {
                for dx in -r..=r {
                    for dz in -r..=r {
                        for dy in -h..=h {
                            let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                            if !is_bedrock(level, host, p) {
                                set_block_saved(level, host, p, air, &mut snap);
                            }
                        }
                    }
                }
            }
            safe_explode(level, host, center, 4.0, fire);
        }
        Behavior::Structure => {
            let a = block_state(host, def.block_a);
            let b = block_state(host, def.block_b).or(a);
            let air = block_state(host, "minecraft:air");
            let r = p1.clamp(3, 10) as i32;
            match p2 {
                0 => {
                    if let Some(st) = a {
                        for dx in -r..=r {
                            for dy in 0..=(r * 2) {
                                for dz in -r..=r {
                                    set_block_saved(
                                        level,
                                        host,
                                        [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz],
                                        st,
                                        &mut snap,
                                    );
                                }
                            }
                        }
                    }
                }
                1 => {
                    for dx in -r..=r {
                        for dy in 0..=(r * 2) {
                            for dz in -r..=r {
                                let shell = dx.abs() == r || dz.abs() == r || dy == 0 || dy == r * 2;
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if shell {
                                    if let Some(st) = if dy == 0 || dy == r * 2 { b } else { a } {
                                        set_block_saved(level, host, p, st, &mut snap);
                                    }
                                } else if let Some(st) = air {
                                    set_block_saved(level, host, p, st, &mut snap);
                                }
                            }
                        }
                    }
                }
                2 => {
                    for dy in 0..=r {
                        let hw = r - dy;
                        if let Some(st) = if dy == r { b } else { a } {
                            for dx in -hw..=hw {
                                for dz in -hw..=hw {
                                    set_block_saved(
                                        level,
                                        host,
                                        [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz],
                                        st,
                                        &mut snap,
                                    );
                                }
                            }
                        }
                    }
                }
                3 => {
                    for dx in -r..=r {
                        for dy in 0..=r {
                            for dz in -r..=r {
                                let d2 = dx * dx + dy * dy + dz * dz;
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if d2 <= r * r && d2 >= (r - 1) * (r - 1) {
                                    if let Some(st) = a {
                                        set_block_saved(level, host, p, st, &mut snap);
                                    }
                                } else if d2 < (r - 1) * (r - 1) {
                                    if let Some(st) = air {
                                        set_block_saved(level, host, p, st, &mut snap);
                                    }
                                }
                            }
                        }
                    }
                }
                4 => {
                    let h = (r * 3).min(24);
                    for dy in 0..h {
                        for dx in -2..=2_i32 {
                            for dz in -2..=2_i32 {
                                if dx.abs() == 2 || dz.abs() == 2 || dy == 0 || dy == h - 1 {
                                    if let Some(st) = if dy % 4 == 0 { b } else { a } {
                                        set_block_saved(
                                            level,
                                            host,
                                            [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz],
                                            st,
                                            &mut snap,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                5 => {
                    let [fx, fz] = if tnt.dir == [0, 0] { [1, 0] } else { tnt.dir };
                    let [rx, rz] = [-fz, fx];
                    let len = (r * 3).min(28);
                    for s in 0..len {
                        for w in -2..=2_i32 {
                            let p = [
                                tnt.pos[0] + fx * s + rx * w,
                                tnt.pos[1] - 1,
                                tnt.pos[2] + fz * s + rz * w,
                            ];
                            if let Some(st) = if w.abs() == 2 { b } else { a } {
                                set_block_saved(level, host, p, st, &mut snap);
                            }
                        }
                    }
                }
                _ => {
                    let [fx, fz] = if tnt.dir == [0, 0] { [1, 0] } else { tnt.dir };
                    let [rx, rz] = [-fz, fx];
                    for w in -r..=r {
                        for dy in 0..6_i32 {
                            let p = [tnt.pos[0] + rx * w, tnt.pos[1] + dy, tnt.pos[2] + rz * w];
                            if let Some(st) = if dy == 5 && w % 2 == 0 { b } else { a } {
                                set_block_saved(level, host, p, st, &mut snap);
                            }
                        }
                    }
                }
            }
            let _ = level.play_sound(
                host,
                "minecraft:block.anvil.use",
                center,
                SoundSource::Blocks,
                2.0,
                1.0,
            );
        }
        Behavior::Meteor => {
            let count = p1.clamp(1, 7) as usize;
            let core = block_state(host, def.block_a);
            let crust = block_state(host, def.block_b);
            for i in 0..count {
                let ox = if i == 0 { 0.0 } else { (next_rand_u32() % 18) as f64 - 9.0 };
                let oz = if i == 0 { 0.0 } else { (next_rand_u32() % 18) as f64 - 9.0 };
                let mx = cx + ox;
                let mz = cz + oz;
                safe_explode(level, host, [mx, cy, mz], if i == 0 { 11.0 } else { 6.5 }, fire);
                if let Some(pk) = particle_by_tag(def.particle) {
                    for s in 0..16 {
                        let f = s as f64;
                        send_particle(
                            level,
                            host,
                            pk,
                            [mx - f * 0.6, cy + f * 1.3, mz - f * 0.4],
                            [1.2, 1.2, 1.2],
                            0.05,
                            14,
                        );
                    }
                }
                let bx = mx.floor() as i32;
                let bz = mz.floor() as i32;
                for dx in -2..=2_i32 {
                    for dy in -2..=1_i32 {
                        for dz in -2..=2_i32 {
                            let d2 = dx * dx + dy * dy + dz * dz;
                            if d2 <= 5 {
                                if let Some(st) = if d2 <= 2 { core } else { crust } {
                                    set_block_saved(
                                        level,
                                        host,
                                        [bx + dx, tnt.pos[1] - 1 + dy, bz + dz],
                                        st,
                                        &mut snap,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        Behavior::LightningStorm => {
            safe_explode(level, host, center, 3.5, fire);
            let count = p1.clamp(4, 24) as usize;
            let rad = p2.clamp(4, 16) as f64;
            for i in 0..count {
                let a = (i as f64) * std::f64::consts::TAU / (count as f64);
                let dist = if i % 2 == 0 { rad * 0.45 } else { rad };
                let _ = level.spawn_mob(
                    host,
                    "minecraft:lightning_bolt",
                    [cx + a.cos() * dist, cy, cz + a.sin() * dist],
                    SpawnReason::Triggered,
                );
            }
            let _ = level.spawn_mob(host, "minecraft:lightning_bolt", center, SpawnReason::Triggered);
        }
        Behavior::MobSwarm => {
            safe_explode(level, host, center, 2.5, fire);
            let count = p1.clamp(3, 18) as usize;
            for i in 0..count {
                let a = (i as f64) * std::f64::consts::TAU / (count as f64);
                let dist = 1.5 + (i % 4) as f64 * 1.2;
                let mob = if i % 2 == 1 && !def.block_b.is_empty() {
                    def.block_b
                } else {
                    def.block_a
                };
                let _ = level.spawn_mob(
                    host,
                    mob,
                    [cx + a.cos() * dist, cy + 0.5, cz + a.sin() * dist],
                    SpawnReason::Triggered,
                );
            }
        }
        Behavior::Vortex => {
            // Pull entities inward strongly, then clear sphere + burst!
            push_entities(level, host, center, 20.0, -2.5);
            safe_explode(level, host, center, p1.clamp(6, 18) as f32, fire);
            if let Some(air) = block_state(host, "minecraft:air") {
                let r = p2.clamp(4, 10) as i32;
                for dx in -r..=r {
                    for dy in -r..=r {
                        for dz in -r..=r {
                            if dx * dx + dy * dy + dz * dz <= r * r {
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if !is_bedrock(level, host, p) {
                                    set_block_saved(level, host, p, air, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            if let Some(pk) = particle_by_tag(def.particle) {
                for ring in 1..=5 {
                    let rad = ring as f64 * 2.0;
                    for i in 0..12 {
                        let a = (i as f64) * std::f64::consts::TAU / 12.0;
                        send_particle(
                            level,
                            host,
                            pk,
                            [cx + a.cos() * rad, cy + 1.0, cz + a.sin() * rad],
                            [0.4, 0.8, 0.4],
                            0.12,
                            10,
                        );
                    }
                }
            }
        }
        Behavior::Repulsor => {
            push_entities(level, host, center, 22.0, 3.2);
            safe_explode(level, host, center, p1.clamp(4, 14) as f32, fire);
            if let Some(pk) = particle_by_tag(def.particle) {
                send_particle(level, host, pk, center, [6.0, 3.0, 6.0], 0.25, 80);
            }
        }
        Behavior::BlinkTeleport => {
            blink_entities(level, host, center, p1.clamp(8, 20) as f64);
            if let Some(pk) = particle_by_tag(6) {
                send_particle(level, host, pk, center, [5.0, 3.0, 5.0], 0.2, 100);
            }
            let _ = level.play_sound(
                host,
                "minecraft:entity.enderman.teleport",
                center,
                SoundSource::Blocks,
                3.0,
                1.0,
            );
        }
        Behavior::Randomise => {
            let r = p1.clamp(4, 8) as i32;
            let mut positions = Vec::new();
            let mut states = Vec::new();
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        if dx * dx + dy * dy + dz * dz <= r * r {
                            let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                            if let Some(st) = level.block_state(host, p) {
                                let bid = st.block().id(host);
                                if bid != "minecraft:bedrock" && bid != "minecraft:air" {
                                    positions.push(p);
                                    states.push(st);
                                }
                            }
                        }
                    }
                }
            }
            if !states.is_empty() {
                // Fisher-Yates shuffle
                for i in (1..states.len()).rev() {
                    let j = (next_rand_u32() as usize) % (i + 1);
                    states.swap(i, j);
                }
                for (p, st) in positions.into_iter().zip(states.into_iter()) {
                    set_block_saved(level, host, p, st, &mut snap);
                }
            }
            let _ = level.play_sound(
                host,
                "minecraft:entity.enderman.teleport",
                center,
                SoundSource::Blocks,
                2.5,
                0.7,
            );
        }
        Behavior::FireworkShow => {
            let count = p1.clamp(4, 18) as usize;
            if let Some(pk) = particle_by_tag(def.particle) {
                for i in 0..count {
                    let a = (i as f64) * std::f64::consts::TAU / (count as f64);
                    let r = 2.0 + (i % 5) as f64 * 2.0;
                    let y = cy + 3.0 + (i % 4) as f64 * 3.5;
                    send_particle(
                        level,
                        host,
                        pk,
                        [cx + a.cos() * r, y, cz + a.sin() * r],
                        [2.0, 2.0, 2.0],
                        0.2,
                        35,
                    );
                }
            }
            let _ = level.play_sound(
                host,
                "minecraft:entity.firework_rocket.large_blast",
                center,
                SoundSource::Blocks,
                4.0,
                1.0,
            );
            safe_explode(level, host, center, p2.clamp(2, 8) as f32, fire);
        }
        Behavior::LuckyRandom => {
            let pick = (next_rand_u32() as usize) % (TNTS.len() - 1);
            detonate_def(level, host, &TNTS[pick], tnt);
        }
    }

    save_snapshot(&tnt.dim, snap);
}

struct LuckyTntPart {
    index: usize,
}

#[mod_api::horizon_part]
impl BlockPart for LuckyTntPart {
    fn use_item_on(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseItemOnEvent<'_>,
    ) -> Option<InteractionResult> {
        if !is_igniter(host, event.click.stack) {
            return None;
        }
        let dim = dim_to_id(event.click.dimension);
        let dir = player_cardinal_dir(host, event.click);
        let fuse = TNTS[self.index].fuse;
        if let Ok(mut st) = state().lock() {
            st.queue_prime(dim, event.click.pos, self.index, dir, fuse);
        }
        Some(InteractionResult::SuccessServer)
    }

    fn neighbor_changed(&self, host: &mut dyn LevelTicksHost, event: &mut NeighborChangedEvent) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if !host.has_neighbor_signal(pos) {
            return;
        }
        let dim = dim_to_id(event.dimension);
        let fuse = TNTS[self.index].fuse;
        if let Ok(mut st) = state().lock() {
            st.queue_prime(dim, pos, self.index, [1, 0], fuse);
        }
    }

    fn on_block_exploded(&self, _host: &mut dyn ServerHost, event: &mut OnBlockExplodedEvent<'_>) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let dim = event.explosion.dimension.to_owned();
        if let Ok(mut st) = state().lock() {
            let short_fuse = 8 + (st.next_u32() % 20) as i32;
            st.pending_prime.push(PrimedTnt {
                dim,
                pos,
                index: self.index,
                fuse: short_fuse,
                dir: [1, 0],
                stage: 0,
                virtual_burst: true,
            });
        }
    }
}

struct DynamitePart {
    tnt_index: usize,
}

#[mod_api::horizon_part]
impl ItemPart for DynamitePart {
    fn use_item(&self, side: HostSide, event: &mut UseItemEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = side else {
            return Some(InteractionResult::Success);
        };
        let Some(player) = host.player(event.player) else {
            return None;
        };
        let ent = player.entity();
        let Some(eye) = ent.eye_position(host) else {
            return None;
        };
        let Some(rot) = ent.rotation(host) else {
            return None;
        };
        let dim = player
            .dimension(host)
            .map(|id| id.to_string())
            .unwrap_or_else(|| "minecraft:overworld".to_owned());

        let yaw = rot[0].to_radians() as f64;
        let pitch = rot[1].to_radians() as f64;
        let cp = pitch.cos();
        let dir = [-yaw.sin() * cp, -pitch.sin(), yaw.cos() * cp];
        let speed = 1.35;
        let start = [eye[0] + dir[0] * 0.9, eye[1] + dir[1] * 0.9, eye[2] + dir[2] * 0.9];
        let vel = [dir[0] * speed, dir[1] * speed + 0.12, dir[2] * speed];

        if let Some(level) = host.level(&dim) {
            let _ = level.play_sound(
                host,
                "minecraft:entity.snowball.throw",
                start,
                SoundSource::Players,
                1.0,
                0.7,
            );
        }
        if let Ok(mut st) = state().lock() {
            st.thrown.push(ThrownDynamite {
                dim,
                pos: start,
                vel,
                tnt_index: self.tnt_index,
                age: 0,
            });
        }
        Some(InteractionResult::SuccessServer)
    }
}

struct DetonatorPart;

#[mod_api::horizon_part]
impl ItemPart for DetonatorPart {
    fn use_item(&self, side: HostSide, event: &mut UseItemEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = side else {
            return Some(InteractionResult::Success);
        };
        let dim = host
            .player(event.player)
            .and_then(|p| p.dimension(host))
            .map(|id| id.to_string())
            .unwrap_or_else(|| "minecraft:overworld".to_owned());
        let mut count = 0;
        if let Ok(mut st) = state().lock() {
            for p in &mut st.active {
                if p.dim == dim && p.fuse > 1 {
                    p.fuse = 1;
                    count += 1;
                }
            }
        }
        if count > 0 {
            if let Some(level) = host.level(&dim) {
                if let Some(pos) = host
                    .player(event.player)
                    .and_then(|p| p.entity().position(host))
                {
                    let _ = level.play_sound(
                        host,
                        "minecraft:block.lever.click",
                        pos,
                        SoundSource::Players,
                        1.5,
                        1.6,
                    );
                }
            }
        }
        Some(InteractionResult::SuccessServer)
    }
}

#[derive(Default)]
struct LuckyTntMod;

#[mod_api::horizon_mod]
impl Hooks for LuckyTntMod {
    fn register(&self, reg: &mut dyn Registrar, _cx: &RegistrationContext) {
        let mut tnt_items = Vec::with_capacity(TNTS.len());
        for (index, def) in TNTS.iter().enumerate() {
            let id = format!("{MOD_ID}:{}", def.id);
            let block_key = reg.block_key(&id);
            let item_key = reg.item_key(&id);
            reg.attach_block_part(block_key, MOD_ID, Arc::new(LuckyTntPart { index }));
            tnt_items.push(item_key);
        }

        let mut dyn_items = Vec::with_capacity(DYNAMITES.len());
        for ddef in DYNAMITES.iter() {
            let id = format!("{MOD_ID}:{}", ddef.id);
            let item_key = reg.item_key(&id);
            reg.item_part(item_key, DynamitePart { tnt_index: ddef.tnt_index });
            dyn_items.push(item_key);
        }

        let detonator_item = reg.item_key("luckytnt:detonator");
        reg.item_part(detonator_item, DetonatorPart);

        let _ = KEYS.set(RegisteredKeys {
            tnt_items,
            dyn_items,
            detonator_item,
            smoke: reg.particle_key("minecraft:smoke"),
            flame: reg.particle_key("minecraft:flame"),
            explosion: reg.particle_key("minecraft:explosion"),
            snowflake: reg.particle_key("minecraft:snowflake"),
            lava: reg.particle_key("minecraft:lava"),
            splash: reg.particle_key("minecraft:splash"),
            portal: reg.particle_key("minecraft:portal"),
            spark: reg.particle_key("minecraft:end_rod"),
        });
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(Command::new("ltnt"));
        event.commands.push(Command::new("ltnt list"));
        event.commands.push(Command::new("ltnt give <id:word>"));
        event.commands.push(Command::new("ltnt pack <category:word>"));
        event.commands.push(Command::new("ltnt random"));
        event.commands.push(Command::new("ltnt undo"));
    }

    fn player_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut PlayerCommandEvent<'_>,
    ) -> Flow {
        let raw = event.command.trim();
        let raw = raw.strip_prefix('/').unwrap_or(raw);
        let mut parts = raw.split_whitespace();
        if parts.next() != Some("ltnt") {
            return Flow::Continue;
        }
        let sub = parts.next().unwrap_or("list");
        match sub {
            "list" => {
                let cats = Category::ALL
                    .iter()
                    .map(|c| c.slug())
                    .collect::<Vec<_>>()
                    .join(", ");
                event.replies.push(Text::literal(format!(
                    "Lucky TNT: {} TNTs + {} dynamites + detonator! Packs: {cats}, dynamite. Use /ltnt pack <cat> | /ltnt give <id> | /ltnt random | /ltnt undo",
                    TNTS.len(),
                    DYNAMITES.len()
                )));
            }
            "give" => {
                let Some(player) = host.player(event.player) else {
                    event.replies.push(Text::literal("Player not found."));
                    return Flow::Cancel;
                };
                let Some(keys) = KEYS.get() else {
                    event.replies.push(Text::literal("Lucky TNT keys not ready."));
                    return Flow::Cancel;
                };
                let Some(name) = parts.next() else {
                    event.replies.push(Text::literal("Usage: /ltnt give <id>"));
                    return Flow::Cancel;
                };
                let clean = name.strip_prefix("luckytnt:").unwrap_or(name);
                if clean == "detonator" {
                    let _ = player.give_stack(host, ItemStack::of(keys.detonator_item));
                    event.replies.push(Text::literal("Gave luckytnt:detonator"));
                } else if let Some((idx, def)) = TNTS.iter().enumerate().find(|(_, d)| d.id == clean) {
                    let _ = player.give_stack(host, ItemStack::of(keys.tnt_items[idx]));
                    event.replies.push(Text::literal(format!("Gave {MOD_ID}:{}", def.id)));
                } else if let Some((idx, ddef)) = DYNAMITES.iter().enumerate().find(|(_, d)| d.id == clean) {
                    let _ = player.give_stack(host, ItemStack::of(keys.dyn_items[idx]));
                    event.replies.push(Text::literal(format!("Gave {MOD_ID}:{}", ddef.id)));
                } else {
                    event.replies.push(Text::literal(format!("Unknown TNT/dynamite: {name}")));
                }
            }
            "pack" => {
                let Some(player) = host.player(event.player) else {
                    event.replies.push(Text::literal("Player not found."));
                    return Flow::Cancel;
                };
                let Some(keys) = KEYS.get() else {
                    event.replies.push(Text::literal("Lucky TNT keys not ready."));
                    return Flow::Cancel;
                };
                let cat_name = parts.next().unwrap_or("");
                if cat_name.eq_ignore_ascii_case("dynamite") {
                    for &item_key in &keys.dyn_items {
                        let _ = player.give_stack(host, ItemStack::of(item_key));
                    }
                    let _ = player.give_stack(host, ItemStack::of(keys.detonator_item));
                    event.replies.push(Text::literal(format!("Gave {} dynamites + detonator!", keys.dyn_items.len())));
                    return Flow::Cancel;
                }
                let Some(cat) = Category::from_slug(cat_name) else {
                    event.replies.push(Text::literal("Packs: power, nuke, cluster, element, biome, build, mine, mob, weather, chaos, dynamite"));
                    return Flow::Cancel;
                };
                let mut given = 0;
                for (idx, def) in TNTS.iter().enumerate() {
                    if def.category == cat {
                        let _ = player.give_stack(host, ItemStack::of(keys.tnt_items[idx]));
                        given += 1;
                    }
                }
                event.replies.push(Text::literal(format!("Gave {given} TNTs from '{}'!", cat.slug())));
            }
            "random" => {
                let Some(player) = host.player(event.player) else {
                    event.replies.push(Text::literal("Player not found."));
                    return Flow::Cancel;
                };
                let Some(keys) = KEYS.get() else {
                    event.replies.push(Text::literal("Lucky TNT keys not ready."));
                    return Flow::Cancel;
                };
                let idx = (next_rand_u32() as usize) % TNTS.len();
                let _ = player.give_stack(host, ItemStack::of(keys.tnt_items[idx]));
                event.replies.push(Text::literal(format!("Random TNT: {MOD_ID}:{}", TNTS[idx].id)));
            }
            "undo" => {
                let snap = state().lock().ok().and_then(|mut s| s.last_snapshot.take());
                let Some(snap) = snap else {
                    event.replies.push(Text::literal("No saved explosion snapshot to restore."));
                    return Flow::Cancel;
                };
                let Some(level) = host.level(&snap.dim) else {
                    event.replies.push(Text::literal("Dimension not loaded."));
                    return Flow::Cancel;
                };
                let count = snap.blocks.len();
                for (pos, old_state) in snap.blocks {
                    set_block_raw(level, host, pos, old_state);
                }
                event.replies.push(Text::literal(format!("Restored {count} blocks!")));
            }
            _ => {
                event.replies.push(Text::literal("Usage: /ltnt list | /ltnt give <id> | /ltnt pack <category|dynamite> | /ltnt random | /ltnt undo"));
            }
        }
        Flow::Cancel
    }

    fn level_tick_post(&self, side: HostSide, event: &mut LevelTickPostEvent) {
        let HostSide::Server(host) = side else {
            return;
        };
        let level = event.level;
        let Some(dim) = level.dimension().id(host) else {
            return;
        };

        let (to_prime, due, ticking, thrown_batch) = {
            let Ok(mut st) = state().lock() else {
                return;
            };
            let mut to_prime = Vec::new();
            let mut keep_pending = Vec::new();
            for p in st.pending_prime.drain(..) {
                if p.dim == dim {
                    to_prime.push(p);
                } else {
                    keep_pending.push(p);
                }
            }
            st.pending_prime = keep_pending;

            let mut due = Vec::new();
            let mut ticking = Vec::new();
            let mut keep_active = Vec::new();
            for mut p in st.active.drain(..) {
                if p.dim == dim {
                    p.fuse -= 1;
                    if p.fuse <= 0 {
                        due.push(p);
                    } else {
                        ticking.push(p.clone());
                        keep_active.push(p);
                    }
                } else {
                    keep_active.push(p);
                }
            }
            st.active = keep_active;

            let mut thrown_batch = Vec::new();
            let mut keep_thrown = Vec::new();
            for d in st.thrown.drain(..) {
                if d.dim == dim {
                    thrown_batch.push(d);
                } else {
                    keep_thrown.push(d);
                }
            }
            st.thrown = keep_thrown;

            (to_prime, due, ticking, thrown_batch)
        };

        // Simulate ballistic thrown dynamites with gravity & block collision raycast!
        let mut keep_flying = Vec::new();
        let mut dyn_hits = Vec::new();
        for mut d in thrown_batch {
            d.age += 1;
            let next_pos = [
                d.pos[0] + d.vel[0],
                d.pos[1] + d.vel[1],
                d.pos[2] + d.vel[2],
            ];
            let hit = level.clip(host, d.pos, next_pos, ClipBlock::Collider, ClipFluid::None);
            if let Some(h) = hit.filter(|h| !h.miss) {
                dyn_hits.push((
                    d.tnt_index,
                    [
                        h.location[0].floor() as i32,
                        h.location[1].floor() as i32,
                        h.location[2].floor() as i32,
                    ],
                ));
            } else if d.age >= 100 {
                dyn_hits.push((
                    d.tnt_index,
                    [
                        next_pos[0].floor() as i32,
                        next_pos[1].floor() as i32,
                        next_pos[2].floor() as i32,
                    ],
                ));
            } else {
                if let Some(keys) = KEYS.get() {
                    send_particle(level, host, keys.smoke, next_pos, [0.05, 0.05, 0.05], 0.01, 2);
                    if d.age % 2 == 0 {
                        send_particle(level, host, keys.flame, next_pos, [0.04, 0.04, 0.04], 0.01, 1);
                    }
                }
                d.pos = next_pos;
                d.vel[1] -= 0.055; // gravity
                d.vel[0] *= 0.99;
                d.vel[2] *= 0.99;
                keep_flying.push(d);
            }
        }
        if !keep_flying.is_empty() {
            if let Ok(mut st) = state().lock() {
                st.thrown.extend(keep_flying);
            }
        }

        // Prime sound
        let mut newly_active = Vec::new();
        for p in to_prime {
            let _ = level.play_sound(
                host,
                "minecraft:entity.tnt.primed",
                [p.pos[0] as f64 + 0.5, p.pos[1] as f64 + 0.5, p.pos[2] as f64 + 0.5],
                SoundSource::Blocks,
                2.0,
                1.0,
            );
            newly_active.push(p);
        }
        if !newly_active.is_empty() {
            if let Ok(mut st) = state().lock() {
                st.active.extend(newly_active);
            }
        }

        // Fuse warning particles + gentle gravity pull for Vortex TNTs!
        if let Some(keys) = KEYS.get() {
            for p in &ticking {
                let c = [p.pos[0] as f64 + 0.5, p.pos[1] as f64 + 1.05, p.pos[2] as f64 + 0.5];
                if TNTS[p.index].behavior == Behavior::Vortex {
                    push_entities(level, host, c, 14.0, -0.22);
                    if p.fuse % 2 == 0 {
                        send_particle(level, host, keys.portal, c, [1.2, 1.2, 1.2], 0.08, 6);
                    }
                }
                if p.fuse % 4 == 0 {
                    send_particle(level, host, keys.smoke, c, [0.16, 0.1, 0.16], 0.02, 4);
                    if p.fuse < 20 {
                        send_particle(level, host, keys.flame, c, [0.22, 0.12, 0.22], 0.03, 4);
                    }
                }
            }
        }

        // Detonate finished fuses
        let air = block_state(host, "minecraft:air");
        for p in &due {
            if !p.virtual_burst {
                if let Some(air_state) = air {
                    set_block_raw(level, host, p.pos, air_state);
                }
            }
            detonate_def(level, host, &TNTS[p.index], p);
        }

        // Detonate thrown dynamites on impact
        for (tnt_index, pos) in dyn_hits {
            let synth = PrimedTnt {
                dim: dim.clone(),
                pos,
                index: tnt_index,
                fuse: 0,
                dir: [1, 0],
                stage: 0,
                virtual_burst: true,
            };
            detonate_def(level, host, &TNTS[tnt_index], &synth);
        }
    }
}
