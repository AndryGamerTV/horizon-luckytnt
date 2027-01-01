//! WeirdTNT for Horizon 26.4.1 (`api = "0.2"`)
//!
//! Faithful Rust port of **WeirdTNT** by mackeyScott (MIT License):
//! https://github.com/mackeyScott/WeirdTNT
//!
//! All 17 original TNT blocks, textures, and crafting recipes ported directly:
//! Attractor TNT, Blink TNT, BNT (Bee TNT), Book TNT, Breach TNT, Chunk TNT,
//! Cluster TNT, GraviTNT, Lava TNT, Lightning TNT, Obsidian Chunk TNT,
//! Rainbow TNT, Randomise TNT, Repulsor TNT, Restore TNT, Teleporting TNT, Water TNT.

use mod_api::item::item_stack::ItemStack;
use mod_api::{
    BlockPart, BlockState, BlockUpdateFlags, Command, ExplosionInteraction, ExplosionSettings,
    Flow, Hooks, HostSide, InteractionResult, ItemKey, LevelDimension, LevelRef,
    LevelTickPostEvent, LevelTicksHost, NeighborChangedEvent, OnBlockExplodedEvent, ParticleKey,
    ParticleOptions, PlayerCommandEvent, RegisterCommandsEvent, Registrar, RegistrationContext,
    ServerHost, SoundSource, SpawnReason, Text, UseItemOnEvent,
};
use std::sync::{Arc, Mutex, OnceLock};

const MOD_ID: &str = "luckytnt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WeirdKind {
    Attractor,
    Blink,
    Bnt,
    Book,
    Breach,
    Chunk,
    Cluster,
    Gravity,
    Lava,
    Lightning,
    OTower,
    Rainbow,
    Randomise,
    Repulsor,
    Restore,
    Tele,
    Water,
}

impl WeirdKind {
    const ALL: &'static [WeirdKind] = &[
        WeirdKind::Attractor,
        WeirdKind::Blink,
        WeirdKind::Bnt,
        WeirdKind::Book,
        WeirdKind::Breach,
        WeirdKind::Chunk,
        WeirdKind::Cluster,
        WeirdKind::Gravity,
        WeirdKind::Lava,
        WeirdKind::Lightning,
        WeirdKind::OTower,
        WeirdKind::Rainbow,
        WeirdKind::Randomise,
        WeirdKind::Repulsor,
        WeirdKind::Restore,
        WeirdKind::Tele,
        WeirdKind::Water,
    ];

    fn name(self) -> &'static str {
        match self {
            WeirdKind::Attractor => "attractor_tnt",
            WeirdKind::Blink => "blink_tnt",
            WeirdKind::Bnt => "bnt",
            WeirdKind::Book => "book_tnt",
            WeirdKind::Breach => "breach_tnt",
            WeirdKind::Chunk => "chunk_tnt",
            WeirdKind::Cluster => "cluster_tnt",
            WeirdKind::Gravity => "gravity_tnt",
            WeirdKind::Lava => "lava_tnt",
            WeirdKind::Lightning => "lightning_tnt",
            WeirdKind::OTower => "otower_tnt",
            WeirdKind::Rainbow => "rainbow_tnt",
            WeirdKind::Randomise => "randomise_tnt",
            WeirdKind::Repulsor => "repulsor_tnt",
            WeirdKind::Restore => "restore_tnt",
            WeirdKind::Tele => "tele_tnt",
            WeirdKind::Water => "water_tnt",
        }
    }

    fn fuse(self) -> i32 {
        match self {
            WeirdKind::Breach => 5,
            _ => 80,
        }
    }

    fn from_name(s: &str) -> Option<WeirdKind> {
        let clean = s.strip_prefix("luckytnt:").unwrap_or(s);
        let clean = clean.strip_prefix("weirdtnt:").unwrap_or(clean);
        Self::ALL.iter().copied().find(|k| k.name() == clean)
    }
}

struct RegisteredKeys {
    items: Vec<(WeirdKind, ItemKey)>,
    book_item: Option<ItemKey>,
    smoke: ParticleKey,
    portal: ParticleKey,
    flame: ParticleKey,
}

static KEYS: OnceLock<RegisteredKeys> = OnceLock::new();

#[derive(Clone, Debug)]
struct PrimedTnt {
    dim: String,
    pos: [i32; 3],
    kind: WeirdKind,
    fuse: i32,
    tick_count: i32,
    /// True for sub-explosions (e.g. Cluster TNT children or chain-detonated blocks).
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

    fn queue_prime(&mut self, dim: String, pos: [i32; 3], kind: WeirdKind, fuse: i32) {
        if self.active.iter().any(|p| p.dim == dim && p.pos == pos)
            || self.pending.iter().any(|p| p.dim == dim && p.pos == pos)
        {
            return;
        }
        self.pending.push(PrimedTnt {
            dim,
            pos,
            kind,
            fuse,
            tick_count: 0,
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

fn rand_f64() -> f64 {
    state().lock().map(|mut s| s.next_f64()).unwrap_or(0.5)
}

fn rand_u32() -> u32 {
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

fn play_explode(level: LevelRef, host: &mut dyn ServerHost, center: [f64; 3], volume: f32) {
    let _ = level.play_sound(
        host,
        "minecraft:entity.generic.explode",
        center,
        SoundSource::Blocks,
        volume,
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

/// Exact WeirdTNT `AttractorTntEntity.pullEntities()` (radius=10, strength=0.15)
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

/// Exact WeirdTNT `RepulsorTntEntity.repulseEntities()` (radius=10, strength=20 scaled for Horizon velocity)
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

fn explode(level: LevelRef, host: &mut dyn ServerHost, center: [f64; 3], power: f32) {
    let _ = level.explode(
        host,
        None,
        center,
        power,
        false,
        ExplosionInteraction::Tnt,
        ExplosionSettings::default(),
    );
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

fn detonate(level: LevelRef, host: &mut dyn ServerHost, tnt: &PrimedTnt) {
    let cx = tnt.pos[0] as f64 + 0.5;
    let cy = tnt.pos[1] as f64 + 0.5;
    let cz = tnt.pos[2] as f64 + 0.5;
    let center = [cx, cy, cz];
    let mut snap = Vec::new();

    match tnt.kind {
        WeirdKind::Attractor => {
            explode(level, host, center, 4.0);
        }
        WeirdKind::Blink => {
            // Teleports entities within radius 10 randomly away (matches WeirdTNT fallback)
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
            let _ = level.play_sound(
                host,
                "minecraft:entity.enderman.teleport",
                center,
                SoundSource::Blocks,
                2.5,
                1.0,
            );
        }
        WeirdKind::Bnt => {
            // Exact WeirdTNT BntEntity: spawns 25 bees!
            play_explode(level, host, center, 4.0);
            for _ in 0..25 {
                let ox = rand_f64() * 2.0 - 1.0;
                let oz = rand_f64() * 2.0 - 1.0;
                let _ = level.spawn_mob(
                    host,
                    "minecraft:bee",
                    [cx + ox, cy + 0.5, cz + oz],
                    SpawnReason::Command,
                );
            }
        }
        WeirdKind::Book => {
            // Exact WeirdTNT BookTntEntity: scatters 10 books outward!
            play_explode(level, host, center, 3.0);
            if let Some(book_key) = KEYS.get().and_then(|k| k.book_item) {
                for _ in 0..10 {
                    let vx = (rand_f64() - 0.5) * 0.6;
                    let vy = 0.35 + rand_f64() * 0.3;
                    let vz = (rand_f64() - 0.5) * 0.6;
                    let _ = level.spawn_item_with_motion(
                        host,
                        cx,
                        cy + 0.5,
                        cz,
                        ItemStack::of(book_key),
                        [vx, vy, vz],
                        10,
                    );
                }
            }
            explode(level, host, center, 2.0);
        }
        WeirdKind::Breach => {
            // Exact WeirdTNT BreachTntEntity: short 5-tick fuse, power 4.0
            explode(level, host, center, 4.0);
            play_explode(level, host, center, 4.0);
        }
        WeirdKind::Chunk => {
            // Clears the entire 16x16 chunk slice (within loaded vertical bounds)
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
        WeirdKind::Cluster => {
            // Exact WeirdTNT ClusterTntEntity: Manhattan diamond radius 4, fuse 40 + distance * 10
            play_explode(level, host, center, 1.5);
            if tnt.virtual_entity && tnt.fuse <= 0 && tnt.tick_count == -1 {
                explode(level, host, center, 4.0);
                return;
            }
            let radius = 4_i32;
            if let Ok(mut st) = state().lock() {
                for dx in -radius..=radius {
                    for dy in 0..=2_i32 {
                        for dz in -radius..=radius {
                            let dist = dx.abs() + dy + dz.abs();
                            if dist > 0 && dist <= radius && (dx + dz) % 2 == 0 {
                                st.active.push(PrimedTnt {
                                    dim: tnt.dim.clone(),
                                    pos: [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz],
                                    kind: WeirdKind::Cluster,
                                    fuse: 40 + dist * 10,
                                    tick_count: -1,
                                    virtual_entity: true,
                                });
                            }
                        }
                    }
                }
            }
            explode(level, host, center, 4.0);
        }
        WeirdKind::Gravity => {
            // Exact WeirdTNT GravityTntEntity: lifts entities in radius 6 into the sky!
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
        WeirdKind::Lava => {
            // Exact WeirdTNT LavaTntEntity: Manhattan diamond radius 4 filled with lava!
            if let Some(lava) = block_state(host, "minecraft:lava") {
                let r = 4_i32;
                for dx in -r..=r {
                    for dy in -r..=r {
                        for dz in -r..=r {
                            if dx.abs() + dy.abs() + dz.abs() <= r {
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if level
                                    .block_state(host, p)
                                    .is_some_and(|s| s.block().id(host) != "minecraft:bedrock")
                                {
                                    set_block_saved(level, host, p, lava, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            play_explode(level, host, center, 4.0);
        }
        WeirdKind::Lightning => {
            // Exact WeirdTNT LightningTntEntity: expanding rings of lightning bolts!
            play_explode(level, host, center, 4.0);
            for ring in 1..=3_i32 {
                let radius = (ring * 3) as f64;
                let bolts = 6 * ring;
                for i in 0..bolts {
                    let angle = (i as f64) * std::f64::consts::TAU / (bolts as f64);
                    let _ = level.spawn_mob(
                        host,
                        "minecraft:lightning_bolt",
                        [cx + angle.cos() * radius, cy, cz + angle.sin() * radius],
                        SpawnReason::Command,
                    );
                }
            }
            let _ = level.spawn_mob(host, "minecraft:lightning_bolt", center, SpawnReason::Command);
        }
        WeirdKind::OTower => {
            // Exact WeirdTNT OTowerTntEntity: fills the 16x16 chunk slice with obsidian!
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
        WeirdKind::Rainbow => {
            // Exact WeirdTNT RainbowTntEntity: spawns colorful sheep + wool in radius 5!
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
        WeirdKind::Randomise => {
            // Exact WeirdTNT RandomiseTntEntity: shuffles solid blocks skipping air/bedrock/chests/glass/doors
            let r = 6_i32;
            let mut positions = Vec::new();
            let mut states = Vec::new();
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        if dx * dx + dy * dy + dz * dz <= r * r {
                            let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                            if let Some(st) = level.block_state(host, p) {
                                let bid = st.block().id(host);
                                if !is_disallowed_randomise(&bid) {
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
        WeirdKind::Repulsor => {
            // Exact WeirdTNT RepulsorTntEntity: repulseEntities(radius=10) + visual explode(0.0)
            repulse_entities(level, host, center);
            play_explode(level, host, center, 4.0);
        }
        WeirdKind::Restore => {
            // Restores the saved snapshot from the previous TNT blast! Or fills a dirt/grass mound if none saved.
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
                                if level
                                    .block_state(host, p)
                                    .is_some_and(|s| s.block().id(host) == "minecraft:air")
                                {
                                    set_block(level, host, p, if dy == 0 { grass } else { dirt });
                                }
                            }
                        }
                    }
                }
            }
            let _ = level.play_sound(
                host,
                "minecraft:block.beacon.activate",
                center,
                SoundSource::Blocks,
                2.5,
                1.2,
            );
            return;
        }
        WeirdKind::Tele => {
            explode(level, host, center, 4.0);
            play_explode(level, host, center, 4.0);
        }
        WeirdKind::Water => {
            // Exact WeirdTNT WaterTntEntity: Manhattan diamond radius 4 filled with water!
            if let Some(water) = block_state(host, "minecraft:water") {
                let r = 4_i32;
                for dx in -r..=r {
                    for dy in -r..=r {
                        for dz in -r..=r {
                            if dx.abs() + dy.abs() + dz.abs() <= r {
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if level
                                    .block_state(host, p)
                                    .is_some_and(|s| s.block().id(host) != "minecraft:bedrock")
                                {
                                    set_block_saved(level, host, p, water, &mut snap);
                                }
                            }
                        }
                    }
                }
            }
            play_explode(level, host, center, 4.0);
        }
    }

    save_snapshot(&tnt.dim, snap);
}

struct WeirdTntPart {
    kind: WeirdKind,
}

#[mod_api::horizon_part]
impl BlockPart for WeirdTntPart {
    fn use_item_on(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseItemOnEvent<'_>,
    ) -> Option<InteractionResult> {
        if !is_igniter(host, event.click.stack) {
            return None;
        }
        let dim = dim_to_id(event.click.dimension);
        if let Ok(mut st) = state().lock() {
            st.queue_prime(dim, event.click.pos, self.kind, self.kind.fuse());
        }
        Some(InteractionResult::SuccessServer)
    }

    fn neighbor_changed(&self, host: &mut dyn LevelTicksHost, event: &mut NeighborChangedEvent) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if !host.has_neighbor_signal(pos) {
            return;
        }
        let dim = dim_to_id(event.dimension);
        if let Ok(mut st) = state().lock() {
            st.queue_prime(dim, pos, self.kind, self.kind.fuse());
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
                kind: self.kind,
                fuse: short_fuse,
                tick_count: 0,
                virtual_entity: true,
            });
        }
    }
}

#[derive(Default)]
struct WeirdTntMod;

#[mod_api::horizon_mod]
impl Hooks for WeirdTntMod {
    fn register(&self, reg: &mut dyn Registrar, _cx: &RegistrationContext) {
        let mut items = Vec::with_capacity(WeirdKind::ALL.len());
        for &kind in WeirdKind::ALL {
            let id = format!("{MOD_ID}:{}", kind.name());
            let block_key = reg.block_key(&id);
            let item_key = reg.item_key(&id);
            reg.attach_block_part(block_key, MOD_ID, Arc::new(WeirdTntPart { kind }));
            items.push((kind, item_key));
        }
        let _ = KEYS.set(RegisteredKeys {
            items,
            book_item: Some(reg.item_key("minecraft:book")),
            smoke: reg.particle_key("minecraft:smoke"),
            portal: reg.particle_key("minecraft:portal"),
            flame: reg.particle_key("minecraft:flame"),
        });
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(Command::new("weirdtnt"));
        event.commands.push(Command::new("weirdtnt list"));
        event.commands.push(Command::new("weirdtnt give"));
        event.commands.push(Command::new("weirdtnt give <id:word>"));
    }

    fn player_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut PlayerCommandEvent<'_>,
    ) -> Flow {
        let raw = event.command.trim();
        let raw = raw.strip_prefix('/').unwrap_or(raw);
        let mut parts = raw.split_whitespace();
        if parts.next() != Some("weirdtnt") {
            return Flow::Continue;
        }
        let sub = parts.next().unwrap_or("list");
        match sub {
            "list" => {
                let list = WeirdKind::ALL
                    .iter()
                    .map(|k| k.name())
                    .collect::<Vec<_>>()
                    .join(", ");
                event
                    .replies
                    .push(Text::literal(format!("WeirdTNT (17): {list}")));
            }
            "give" => {
                let Some(player) = host.player(event.player) else {
                    event.replies.push(Text::literal("Player not found."));
                    return Flow::Cancel;
                };
                let Some(keys) = KEYS.get() else {
                    event.replies.push(Text::literal("WeirdTNT keys not ready."));
                    return Flow::Cancel;
                };
                if let Some(name) = parts.next() {
                    let Some(target) = WeirdKind::from_name(name) else {
                        event
                            .replies
                            .push(Text::literal(format!("Unknown WeirdTNT: {name}")));
                        return Flow::Cancel;
                    };
                    if let Some(&(_, item_key)) = keys.items.iter().find(|(k, _)| *k == target) {
                        let _ = player.give_stack(host, ItemStack::of(item_key));
                        event
                            .replies
                            .push(Text::literal(format!("Gave {MOD_ID}:{}", target.name())));
                    }
                } else {
                    for &(_, item_key) in &keys.items {
                        let _ = player.give_stack(host, ItemStack::of(item_key));
                    }
                    event
                        .replies
                        .push(Text::literal("Gave all 17 WeirdTNT blocks!"));
                }
            }
            _ => {
                event
                    .replies
                    .push(Text::literal("Usage: /weirdtnt list | /weirdtnt give [id]"));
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

        // Per-tick WeirdTNT behaviors (Attractor pull, Teleport random jumps, Smoke)
        let mut moved_back = Vec::new();
        for mut p in ticking {
            let c = [p.pos[0] as f64 + 0.5, p.pos[1] as f64 + 0.5, p.pos[2] as f64 + 0.5];
            if p.kind == WeirdKind::Attractor {
                pull_entities(level, host, c, 10.0, 0.15);
            }
            if p.kind == WeirdKind::Tele && p.tick_count % 5 == 0 {
                let nx = p.pos[0] + ((rand_u32() % 11) as i32 - 5);
                let nz = p.pos[2] + ((rand_u32() % 11) as i32 - 5);
                let np = [nx, p.pos[1], nz];
                if level
                    .block_state(host, np)
                    .is_some_and(|s| s.block().id(host) == "minecraft:air")
                {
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
                            send_particle(
                                level,
                                host,
                                k.portal,
                                [nx as f64 + 0.5, p.pos[1] as f64 + 0.5, nz as f64 + 0.5],
                                [0.5, 0.5, 0.5],
                                0.1,
                                12,
                            );
                        }
                        let _ = level.play_sound(
                            host,
                            "minecraft:entity.enderman.teleport",
                            [nx as f64 + 0.5, p.pos[1] as f64 + 0.5, nz as f64 + 0.5],
                            SoundSource::Blocks,
                            0.6,
                            1.0,
                        );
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
            moved_back.push(p);
        }
        if !moved_back.is_empty() {
            if let Ok(mut st) = state().lock() {
                // Update active list positions for any Tele TNT that jumped
                for updated in moved_back {
                    if let Some(slot) = st
                        .active
                        .iter_mut()
                        .find(|a| a.dim == updated.dim && a.kind == updated.kind && a.fuse == updated.fuse)
                    {
                        slot.pos = updated.pos;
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
            detonate(level, host, p);
        }
    }
}
