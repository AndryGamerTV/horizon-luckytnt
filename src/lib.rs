//! Open TNT Collection (Horizon 26.4.1, `api = "0.2"`) — v2.0.0
//!
//! 100% ported from 5 verified open-source TNT-block mods (Unlicense / MIT):
//! 1. SnurfTech/the-tnt-update (Unlicense) — 28 blocks
//! 2. mackeyScott/WeirdTNT (MIT)           — 17 blocks
//! 3. Mingli29M/more-tnt (MIT)             — 10 blocks
//! 4. Adrian-MC20/tunneler-tnt (MIT)       — 2 blocks
//! 5. Derec-Mods/MoniTNT (MIT)             — 1 block
//! Total: 58 real TNT blocks with original textures, no throwable dynamite sticks.

mod defs;

use defs::{Behavior, TntDef, TNTS};
use mod_api::item::item_stack::ItemStack;
use mod_api::{
    BlockClick, BlockPart, BlockState, BlockUpdateFlags, Command, ExplosionInteraction,
    ExplosionSettings, Flow, Hooks, HostSide, InteractionResult, ItemKey, LevelDimension,
    LevelRef, LevelTickPostEvent, LevelTicksHost, NeighborChangedEvent, OnBlockExplodedEvent,
    ParticleKey, ParticleOptions, PlayerCommandEvent, RegisterCommandsEvent, Registrar,
    RegistrationContext, ServerHost, SetPlacedByEvent, SoundSource, SpawnReason, StepOnEvent,
    Text, UseItemOnEvent,
};
use std::sync::{Arc, Mutex, OnceLock};

const MOD_ID: &str = "luckytnt";

struct RegisteredKeys {
    items: Vec<ItemKey>,
    book_item: ItemKey,
    smoke: ParticleKey,
    flame: ParticleKey,
    portal: ParticleKey,
}

static KEYS: OnceLock<RegisteredKeys> = OnceLock::new();

#[derive(Clone, Debug)]
struct PrimedTnt {
    dim: String,
    pos: [i32; 3],
    index: usize,
    fuse: i32,
    tick_count: i32,
    dir: [i32; 2],
    virtual_entity: bool,
}

struct Snapshot {
    dim: String,
    blocks: Vec<([i32; 3], BlockState)>,
}

#[derive(Default)]
struct ModState {
    pending: Vec<PrimedTnt>,
    active: Vec<PrimedTnt>,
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
            || self.pending.iter().any(|p| p.dim == dim && p.pos == pos)
        {
            return;
        }
        self.pending.push(PrimedTnt {
            dim,
            pos,
            index,
            fuse,
            tick_count: 0,
            dir,
            virtual_entity: false,
        });
    }
}

static STATE: OnceLock<Mutex<ModState>> = OnceLock::new();

fn state() -> &'static Mutex<ModState> {
    STATE.get_or_init(|| {
        Mutex::new(ModState {
            pending: Vec::new(),
            active: Vec::new(),
            last_snapshot: None,
            rng: 0x2545_F491_4F6C_DD1D,
        })
    })
}

fn rand_u32() -> u32 {
    state().lock().map(|mut s| s.next_u32()).unwrap_or(1)
}

fn rand_f64() -> f64 {
    state().lock().map(|mut s| s.next_f64()).unwrap_or(0.5)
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
    [1, 0]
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

fn set_block(level: LevelRef, host: &mut dyn ServerHost, pos: [i32; 3], st: BlockState) {
    let _ = level.set_block(
        host,
        pos,
        st,
        BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS,
    );
}

fn set_block_saved(
    level: LevelRef,
    host: &mut dyn ServerHost,
    pos: [i32; 3],
    st: BlockState,
    buf: &mut Vec<([i32; 3], BlockState)>,
) {
    if buf.len() < 8192 {
        if let Some(old) = level.block_state(host, pos) {
            if old != st {
                buf.push((pos, old));
            }
        }
    }
    set_block(level, host, pos, st);
}

fn save_snapshot(dim: &str, blocks: Vec<([i32; 3], BlockState)>) {
    if !blocks.is_empty() {
        if let Ok(mut st) = state().lock() {
            st.last_snapshot = Some(Snapshot {
                dim: dim.to_owned(),
                blocks,
            });
        }
    }
}

fn explode(level: LevelRef, host: &mut dyn ServerHost, center: [f64; 3], power: f32, fire: bool) {
    let _ = level.explode(
        host,
        None,
        center,
        power.clamp(1.0, 26.0),
        fire,
        ExplosionInteraction::Tnt,
        ExplosionSettings::default(),
    );
}

fn play_explode(level: LevelRef, host: &mut dyn ServerHost, center: [f64; 3], vol: f32) {
    let _ = level.play_sound(
        host,
        "minecraft:entity.generic.explode",
        center,
        SoundSource::Blocks,
        vol,
        1.0,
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

fn is_protected_for_tunneler(id: &str) -> bool {
    id == "minecraft:bedrock"
        || id == "minecraft:air"
        || id == "minecraft:ancient_debris"
        || id == "minecraft:spawner"
        || id == "minecraft:reinforced_deepslate"
        || id.ends_with("_ore")
        || id.contains("chest")
}

fn is_disallowed_randomise(id: &str) -> bool {
    matches!(
        id,
        "minecraft:air"
            | "minecraft:bedrock"
            | "minecraft:chest"
            | "minecraft:ender_chest"
            | "minecraft:glass"
            | "minecraft:glass_pane"
    ) || id.ends_with("_door")
}

fn pull_entities(level: LevelRef, host: &mut dyn ServerHost, center: [f64; 3], radius: f64, strength: f64) {
    let min = [center[0] - radius, center[1] - radius, center[2] - radius];
    let max = [center[0] + radius, center[1] + radius, center[2] + radius];
    let Some(entities) = level.entities_in(host, min, max) else {
        return;
    };
    for ent in entities {
        let Some(pos) = ent.position(host) else {
            continue;
        };
        let dx = center[0] - pos[0];
        let dy = center[1] - pos[1];
        let dz = center[2] - pos[2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        if dist > radius || dist < 0.01 {
            continue;
        }
        let s = strength / dist;
        let _ = ent.push(host, [dx * s, dy * s, dz * s]);
    }
}

fn repulse_entities(level: LevelRef, host: &mut dyn ServerHost, center: [f64; 3]) {
    let radius = 10.0;
    let strength = 3.6;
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
        let dist = (dx * dx + dy * dy + dz * dz).sqrt().max(0.1);
        if dist > radius {
            continue;
        }
        let power = strength * (1.0 - dist / radius);
        let _ = ent.push(host, [dx / dist * power, dy / dist * power + 1.2, dz / dist * power]);
    }
}

fn detonate(level: LevelRef, host: &mut dyn ServerHost, def: &TntDef, tnt: &PrimedTnt) {
    let cx = tnt.pos[0] as f64 + 0.5;
    let cy = tnt.pos[1] as f64 + 0.5;
    let cz = tnt.pos[2] as f64 + 0.5;
    let center = [cx, cy, cz];
    let mut snap = Vec::new();

    match def.behavior {
        Behavior::Blast => {
            explode(level, host, center, def.p1 as f32, def.fire);
            if def.p2 > 0 {
                // Multi-ring heavy / nuke blast
                for i in 0..8 {
                    let a = (i as f64) * std::f64::consts::TAU / 8.0;
                    let d = def.p2 as f64;
                    explode(
                        level,
                        host,
                        [cx + a.cos() * d, cy - 1.0, cz + a.sin() * d],
                        (def.p1 as f32 * 0.6).max(5.0),
                        def.fire,
                    );
                }
            }
        }
        Behavior::Shaft => {
            // Hole TNT (the-tnt-update): vertical pit down to bedrock
            let depth = def.p1.clamp(8, 64);
            let r = def.p2.clamp(1, 5);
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
                                if level.block_state(host, p).is_some_and(|s| s.block().id(host) != "minecraft:bedrock") {
                                    set_block_saved(level, host, p, air, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            play_explode(level, host, center, 4.0);
        }
        Behavior::WorldEater => {
            // World Eater TNT (the-tnt-update): massive multi-ring crater
            explode(level, host, center, 22.0, true);
            for ring in [10.0_f64, 18.0_f64] {
                for i in 0..10 {
                    let a = (i as f64) * std::f64::consts::TAU / 10.0;
                    explode(level, host, [cx + a.cos() * ring, cy - 2.0, cz + a.sin() * ring], 14.0, false);
                }
            }
            play_explode(level, host, center, 6.0);
        }
        Behavior::ReplaceSphere => {
            // Ore TNTs, Ice TNT, Nether TNT, Grass TNT, Sculk TNT
            let r = def.p1.clamp(3, 10);
            if let Some(st) = block_state(host, def.block) {
                for dx in -r..=r {
                    for dy in -r..=r {
                        for dz in -r..=r {
                            if dx * dx + dy * dy + dz * dz <= r * r {
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if let Some(cur) = level.block_state(host, p) {
                                    let bid = cur.block().id(host);
                                    if bid == "minecraft:bedrock" {
                                        continue;
                                    }
                                    if def.p2 == 0 && bid != "minecraft:air" {
                                        set_block_saved(level, host, p, st, &mut snap);
                                    } else if def.p2 == 1
                                        && bid != "minecraft:air"
                                        && level
                                            .block_state(host, [p[0], p[1] + 1, p[2]])
                                            .is_some_and(|u| u.block().id(host) == "minecraft:air")
                                    {
                                        set_block_saved(level, host, p, st, &mut snap);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            play_explode(level, host, center, 3.0);
        }
        Behavior::FluidDiamond => {
            // WeirdTNT Water/Lava TNT (Manhattan diamond radius 4) & more-tnt Fire/Water TNT
            let r = def.p1.clamp(3, 8);
            if let Some(st) = block_state(host, def.block) {
                for dx in -r..=r {
                    for dy in -r..=r {
                        for dz in -r..=r {
                            if dx.abs() + dy.abs() + dz.abs() <= r {
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if level.block_state(host, p).is_some_and(|s| s.block().id(host) != "minecraft:bedrock") {
                                    set_block_saved(level, host, p, st, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            play_explode(level, host, center, 4.0);
        }
        Behavior::Tunneler => {
            // Adrian-MC20/tunneler-tnt (MIT): LENGTH=16, RADIUS=4, noisy tunnel preserving ores/chests/spawners!
            let [fx, fz] = if tnt.dir == [0, 0] { [1, 0] } else { tnt.dir };
            let [rx, rz] = [-fz, fx];
            let len = def.p1.clamp(8, 24);
            let rad = def.p2.clamp(2, 5);
            if let Some(air) = block_state(host, "minecraft:air") {
                for step in 0..len {
                    for side in -rad..=rad {
                        for dy in -rad..=rad {
                            let d2 = side * side + dy * dy;
                            let noise = ((step * 7 + side * 13 + dy * 17) & 3) as i32;
                            if d2 <= rad * rad - noise {
                                let p = [
                                    tnt.pos[0] + fx * step + rx * side,
                                    tnt.pos[1] + dy,
                                    tnt.pos[2] + fz * step + rz * side,
                                ];
                                if let Some(cur) = level.block_state(host, p) {
                                    if !is_protected_for_tunneler(&cur.block().id(host)) {
                                        set_block_saved(level, host, p, air, &mut snap);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            explode(level, host, center, 4.0, false);
        }
        Behavior::UnderwaterBlast => {
            // more-tnt Underwater TNT: clears surrounding water/blocks cleanly and blasts!
            if let Some(air) = block_state(host, "minecraft:air") {
                let r = 4_i32;
                for dx in -r..=r {
                    for dy in -r..=r {
                        for dz in -r..=r {
                            if dx * dx + dy * dy + dz * dz <= r * r {
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if level.block_state(host, p).is_some_and(|s| s.block().id(host) == "minecraft:water") {
                                    set_block_saved(level, host, p, air, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            explode(level, host, center, def.p1 as f32, false);
        }
        Behavior::Cluster => {
            play_explode(level, host, center, 1.5);
            if tnt.virtual_entity && tnt.tick_count == -1 {
                explode(level, host, center, def.p2 as f32, false);
                return;
            }
            let r = def.p1.clamp(3, 5);
            if let Ok(mut st) = state().lock() {
                for dx in -r..=r {
                    for dy in 0..=2_i32 {
                        for dz in -r..=r {
                            let dist = dx.abs() + dy + dz.abs();
                            if dist > 0 && dist <= r && (dx + dz) % 2 == 0 {
                                st.active.push(PrimedTnt {
                                    dim: tnt.dim.clone(),
                                    pos: [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz],
                                    index: tnt.index,
                                    fuse: 35 + dist * 10,
                                    tick_count: -1,
                                    dir: [0, 0],
                                    virtual_entity: true,
                                });
                            }
                        }
                    }
                }
            }
            explode(level, host, center, 3.5, false);
        }
        Behavior::Attractor => {
            explode(level, host, center, 4.0, false);
        }
        Behavior::Repulsor => {
            repulse_entities(level, host, center);
            play_explode(level, host, center, 4.0);
        }
        Behavior::Blink => {
            let radius = 10.0;
            let min = [cx - radius, cy - radius, cz - radius];
            let max = [cx + radius, cy + radius, cz + radius];
            if let Some(entities) = level.entities_in(host, min, max) {
                for ent in entities {
                    let dx = (rand_u32() % 200) as f64 - 100.0;
                    let dz = (rand_u32() % 200) as f64 - 100.0;
                    let _ = ent.teleport_to(host, [cx + dx, cy + 16.0, cz + dz], None);
                }
            }
            if let Some(k) = KEYS.get() {
                send_particle(level, host, k.portal, center, [4.0, 2.0, 4.0], 0.2, 80);
            }
            let _ = level.play_sound(host, "minecraft:entity.enderman.teleport", center, SoundSource::Blocks, 2.5, 1.0);
        }
        Behavior::Bees => {
            play_explode(level, host, center, 4.0);
            for _ in 0..25 {
                let ox = rand_f64() * 2.0 - 1.0;
                let oz = rand_f64() * 2.0 - 1.0;
                let _ = level.spawn_mob(host, "minecraft:bee", [cx + ox, cy + 0.5, cz + oz], SpawnReason::Command);
            }
        }
        Behavior::Books => {
            play_explode(level, host, center, 3.0);
            if let Some(k) = KEYS.get() {
                for _ in 0..10 {
                    let vx = (rand_f64() - 0.5) * 0.6;
                    let vy = 0.35 + rand_f64() * 0.3;
                    let vz = (rand_f64() - 0.5) * 0.6;
                    let _ = level.spawn_item_with_motion(
                        host,
                        cx,
                        cy + 0.5,
                        cz,
                        ItemStack::of(k.book_item),
                        [vx, vy, vz],
                        10,
                    );
                }
            }
            explode(level, host, center, 2.0, false);
        }
        Behavior::ChunkClear => {
            let cx0 = tnt.pos[0].div_euclid(16) * 16;
            let cz0 = tnt.pos[2].div_euclid(16) * 16;
            if let Some(air) = block_state(host, "minecraft:air") {
                for x in cx0..(cx0 + 16) {
                    for z in cz0..(cz0 + 16) {
                        for dy in -32..=16 {
                            let p = [x, tnt.pos[1] + dy, z];
                            if p[1] <= -63 {
                                continue;
                            }
                            if let Some(st) = level.block_state(host, p) {
                                let bid = st.block().id(host);
                                if bid != "minecraft:air" && bid != "minecraft:bedrock" {
                                    set_block_saved(level, host, p, air, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            play_explode(level, host, center, 4.0);
        }
        Behavior::ChunkObsidian => {
            let cx0 = tnt.pos[0].div_euclid(16) * 16;
            let cz0 = tnt.pos[2].div_euclid(16) * 16;
            if let Some(obs) = block_state(host, "minecraft:obsidian") {
                for x in cx0..(cx0 + 16) {
                    for z in cz0..(cz0 + 16) {
                        for dy in -8..=8 {
                            let p = [x, tnt.pos[1] + dy, z];
                            if p[1] > -63 {
                                set_block_saved(level, host, p, obs, &mut snap);
                            }
                        }
                    }
                }
            }
            play_explode(level, host, center, 4.0);
        }
        Behavior::Gravity => {
            let radius = 6.0;
            let min = [cx - radius, cy - radius, cz - radius];
            let max = [cx + radius, cy + radius, cz + radius];
            if let Some(entities) = level.entities_in(host, min, max) {
                for ent in entities {
                    let _ = ent.push(host, [0.0, 2.2, 0.0]);
                }
            }
            play_explode(level, host, center, 4.0);
        }
        Behavior::Lightning => {
            play_explode(level, host, center, 4.0);
            for ring in 1..=3_i32 {
                let rad = (ring * 3) as f64;
                let bolts = 6 * ring;
                for i in 0..bolts {
                    let a = (i as f64) * std::f64::consts::TAU / (bolts as f64);
                    let _ = level.spawn_mob(
                        host,
                        "minecraft:lightning_bolt",
                        [cx + a.cos() * rad, cy, cz + a.sin() * rad],
                        SpawnReason::Command,
                    );
                }
            }
            let _ = level.spawn_mob(host, "minecraft:lightning_bolt", center, SpawnReason::Command);
        }
        Behavior::Rainbow => {
            let wool_ids = [
                "minecraft:red_wool",
                "minecraft:orange_wool",
                "minecraft:yellow_wool",
                "minecraft:lime_wool",
                "minecraft:cyan_wool",
                "minecraft:blue_wool",
                "minecraft:purple_wool",
                "minecraft:magenta_wool",
            ];
            let r = 5_i32;
            for dx in -r..=r {
                for dz in -r..=r {
                    if dx * dx + dz * dz <= r * r {
                        let p = [tnt.pos[0] + dx, tnt.pos[1] - 1, tnt.pos[2] + dz];
                        if let Some(st) = block_state(host, wool_ids[(rand_u32() as usize) % wool_ids.len()]) {
                            set_block_saved(level, host, p, st, &mut snap);
                        }
                        if rand_f64() < 0.25 {
                            let _ = level.spawn_mob(
                                host,
                                "minecraft:sheep",
                                [p[0] as f64 + 0.5, tnt.pos[1] as f64 + 0.5, p[2] as f64 + 0.5],
                                SpawnReason::Command,
                            );
                        }
                    }
                }
            }
            play_explode(level, host, center, 4.0);
        }
        Behavior::Randomise => {
            let r = 6_i32;
            let mut positions = Vec::new();
            let mut states = Vec::new();
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        if dx * dx + dy * dy + dz * dz <= r * r {
                            let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                            if let Some(st) = level.block_state(host, p) {
                                if !is_disallowed_randomise(&st.block().id(host)) {
                                    positions.push(p);
                                    states.push(st);
                                }
                            }
                        }
                    }
                }
            }
            if !states.is_empty() {
                for i in (1..states.len()).rev() {
                    let j = (rand_u32() as usize) % (i + 1);
                    states.swap(i, j);
                }
                for (p, st) in positions.into_iter().zip(states.into_iter()) {
                    set_block_saved(level, host, p, st, &mut snap);
                }
            }
            play_explode(level, host, center, 3.0);
        }
        Behavior::Restore => {
            let prev = state().lock().ok().and_then(|mut s| s.last_snapshot.take());
            if let Some(snapshot) = prev {
                if let Some(lv) = host.level(&snapshot.dim) {
                    for (pos, old_st) in snapshot.blocks {
                        set_block(lv, host, pos, old_st);
                    }
                }
            } else if let (Some(grass), Some(dirt)) = (
                block_state(host, "minecraft:grass_block"),
                block_state(host, "minecraft:dirt"),
            ) {
                let r = 6_i32;
                for dx in -r..=r {
                    for dz in -r..=r {
                        for dy in -r..=0_i32 {
                            if dx * dx + dy * dy + dz * dz <= r * r {
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if level.block_state(host, p).is_some_and(|s| s.block().id(host) == "minecraft:air") {
                                    set_block(level, host, p, if dy == 0 { grass } else { dirt });
                                }
                            }
                        }
                    }
                }
            }
            let _ = level.play_sound(host, "minecraft:block.beacon.activate", center, SoundSource::Blocks, 2.5, 1.2);
            return;
        }
    }

    save_snapshot(&tnt.dim, snap);
}

struct TntBlockPart {
    index: usize,
    auto_prime: bool,
    step_prime: bool,
}

#[mod_api::horizon_part]
impl BlockPart for TntBlockPart {
    fn set_placed_by(&self, host: &mut dyn ServerHost, event: &mut SetPlacedByEvent<'_>) {
        if !self.auto_prime {
            return;
        }
        let dim = event.level.dimension().id(host).unwrap_or_else(|| "minecraft:overworld".to_owned());
        if let Ok(mut st) = state().lock() {
            st.queue_prime(dim, event.pos, self.index, [1, 0], TNTS[self.index].fuse);
        }
    }

    fn step_on(&self, event: &mut StepOnEvent<'_>) {
        if !self.step_prime || event.client_side {
            return;
        }
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if let Ok(mut st) = state().lock() {
            st.queue_prime(event.dimension.to_owned(), pos, self.index, [1, 0], TNTS[self.index].fuse);
        }
    }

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
            let short_fuse = 10 + (st.next_u32() % 20) as i32;
            st.pending.push(PrimedTnt {
                dim,
                pos,
                index: self.index,
                fuse: short_fuse,
                tick_count: 0,
                dir: [1, 0],
                virtual_entity: true,
            });
        }
    }
}

#[derive(Default)]
struct OpenTntMod;

#[mod_api::horizon_mod]
impl Hooks for OpenTntMod {
    fn register(&self, reg: &mut dyn Registrar, _cx: &RegistrationContext) {
        let mut items = Vec::with_capacity(TNTS.len());
        for (index, def) in TNTS.iter().enumerate() {
            let id = format!("{MOD_ID}:{}", def.id);
            let block_key = reg.block_key(&id);
            let item_key = reg.item_key(&id);
            reg.attach_block_part(
                block_key,
                MOD_ID,
                Arc::new(TntBlockPart {
                    index,
                    auto_prime: def.id == "automatic_tnt",
                    step_prime: def.id == "sculk_sensor_tnt",
                }),
            );
            items.push(item_key);
        }
        let _ = KEYS.set(RegisteredKeys {
            items,
            book_item: reg.item_key("minecraft:book"),
            smoke: reg.particle_key("minecraft:smoke"),
            flame: reg.particle_key("minecraft:flame"),
            portal: reg.particle_key("minecraft:portal"),
        });
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(Command::new("opentnt"));
        event.commands.push(Command::new("opentnt list"));
        event.commands.push(Command::new("opentnt give <id:word>"));
        event.commands.push(Command::new("opentnt pack <source:word>"));
    }

    fn player_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut PlayerCommandEvent<'_>,
    ) -> Flow {
        let raw = event.command.trim();
        let raw = raw.strip_prefix('/').unwrap_or(raw);
        let mut parts = raw.split_whitespace();
        if parts.next() != Some("opentnt") {
            return Flow::Continue;
        }
        match parts.next().unwrap_or("list") {
            "list" => {
                event.replies.push(Text::literal(format!(
                    "Open TNT Collection ({} blocks). Packs: tnt_update, weirdtnt, more_tnt, tunneler, moni. Use /opentnt pack <source> | /opentnt give <id>",
                    TNTS.len()
                )));
            }
            "give" => {
                let (Some(player), Some(keys)) = (host.player(event.player), KEYS.get()) else {
                    return Flow::Cancel;
                };
                let name = parts.next().unwrap_or("");
                let clean = name.strip_prefix("luckytnt:").unwrap_or(name);
                if let Some((idx, def)) = TNTS.iter().enumerate().find(|(_, d)| d.id == clean) {
                    let _ = player.give_stack(host, ItemStack::of(keys.items[idx]));
                    event.replies.push(Text::literal(format!("Gave {MOD_ID}:{}", def.id)));
                } else {
                    event.replies.push(Text::literal(format!("Unknown TNT: {name}")));
                }
            }
            "pack" => {
                let (Some(player), Some(keys)) = (host.player(event.player), KEYS.get()) else {
                    return Flow::Cancel;
                };
                let src = parts.next().unwrap_or("");
                let mut count = 0;
                for (idx, def) in TNTS.iter().enumerate() {
                    if def.source.eq_ignore_ascii_case(src) || src.eq_ignore_ascii_case("all") {
                        let _ = player.give_stack(host, ItemStack::of(keys.items[idx]));
                        count += 1;
                    }
                }
                event.replies.push(Text::literal(format!("Gave {count} TNT blocks from '{src}'")));
            }
            _ => {
                event.replies.push(Text::literal("Usage: /opentnt list | /opentnt pack <tnt_update|weirdtnt|more_tnt|tunneler|moni|all> | /opentnt give <id>"));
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

        let (to_prime, due, ticking) = {
            let Ok(mut st) = state().lock() else {
                return;
            };
            let mut to_prime = Vec::new();
            let mut keep_pending = Vec::new();
            for p in st.pending.drain(..) {
                if p.dim == dim {
                    to_prime.push(p);
                } else {
                    keep_pending.push(p);
                }
            }
            st.pending = keep_pending;

            let mut due = Vec::new();
            let mut ticking = Vec::new();
            let mut keep_active = Vec::new();
            for mut p in st.active.drain(..) {
                if p.dim == dim {
                    p.fuse -= 1;
                    p.tick_count += 1;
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
            (to_prime, due, ticking)
        };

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

        let mut moved = Vec::new();
        for mut p in ticking {
            let def = &TNTS[p.index];
            let c = [p.pos[0] as f64 + 0.5, p.pos[1] as f64 + 0.5, p.pos[2] as f64 + 0.5];
            if def.behavior == Behavior::Attractor {
                pull_entities(level, host, c, 10.0, 0.15);
            }
            if def.id == "tele_tnt" && p.tick_count % 5 == 0 {
                let nx = p.pos[0] + ((rand_u32() % 11) as i32 - 5);
                let nz = p.pos[2] + ((rand_u32() % 11) as i32 - 5);
                let np = [nx, p.pos[1], nz];
                if level.block_state(host, np).is_some_and(|s| s.block().id(host) == "minecraft:air") {
                    if let (Some(air), Some(self_st)) = (
                        block_state(host, "minecraft:air"),
                        block_state(host, &format!("{MOD_ID}:tele_tnt")),
                    ) {
                        if !p.virtual_entity {
                            set_block(level, host, p.pos, air);
                            set_block(level, host, np, self_st);
                        }
                        p.pos = np;
                        if let Some(k) = KEYS.get() {
                            send_particle(level, host, k.portal, [nx as f64 + 0.5, p.pos[1] as f64 + 0.5, nz as f64 + 0.5], [0.5, 0.5, 0.5], 0.1, 12);
                        }
                    }
                }
            }
            if let Some(k) = KEYS.get() {
                if p.fuse % 4 == 0 {
                    send_particle(level, host, k.smoke, [c[0], c[1] + 0.6, c[2]], [0.15, 0.1, 0.15], 0.02, 4);
                    if p.fuse < 15 {
                        send_particle(level, host, k.flame, [c[0], c[1] + 0.6, c[2]], [0.15, 0.1, 0.15], 0.02, 3);
                    }
                }
            }
            moved.push(p);
        }
        if !moved.is_empty() {
            if let Ok(mut st) = state().lock() {
                for u in moved {
                    if let Some(slot) = st.active.iter_mut().find(|a| a.dim == u.dim && a.index == u.index && a.fuse == u.fuse) {
                        slot.pos = u.pos;
                    }
                }
            }
        }

        let air = block_state(host, "minecraft:air");
        for p in &due {
            if !p.virtual_entity {
                if let Some(air_state) = air {
                    set_block(level, host, p.pos, air_state);
                }
            }
            detonate(level, host, &TNTS[p.index], p);
        }
    }
}
