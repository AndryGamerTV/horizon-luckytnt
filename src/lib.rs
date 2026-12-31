//! Lucky TNT (Horizon) — clean-room native mod (`api = "0.2"`) for Horizon 26.4.1.
//!
//! Twelve custom explosive TNT blocks with original Fuse ticking, redstone ignition,
//! flint & steel / fire charge ignition, chain explosions, creative tab entries, and `/ltnt`.

use mod_api::item::item_stack::ItemStack;
use mod_api::{
    BlockClick, BlockPart, BlockState, BlockUpdateFlags, BuildCreativeModeTabContentsEvent,
    ClientHost, Command, ExplosionInteraction, ExplosionSettings, Flow, Hooks, HostSide,
    InteractionResult, ItemKey, LevelDimension, LevelRef, LevelTickPostEvent,
    LevelTicksHost, NeighborChangedEvent, OnBlockExplodedEvent, ParticleKey, ParticleOptions,
    PlayerCommandEvent, RegisterCommandsEvent, Registrar, RegistrationContext, ServerHost,
    SoundSource, SpawnReason, Text, UseItemOnEvent,
};
use std::sync::{Arc, Mutex, OnceLock};

const MOD_ID: &str = "luckytnt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TntKind {
    X5,
    X20,
    Nuclear,
    Cluster,
    Lava,
    Ice,
    Water,
    Tunnel,
    Meteor,
    Lightning,
    Bouncy,
    ObsidianBuster,
}

impl TntKind {
    const ALL: &'static [TntKind] = &[
        TntKind::X5,
        TntKind::X20,
        TntKind::Nuclear,
        TntKind::Cluster,
        TntKind::Lava,
        TntKind::Ice,
        TntKind::Water,
        TntKind::Tunnel,
        TntKind::Meteor,
        TntKind::Lightning,
        TntKind::Bouncy,
        TntKind::ObsidianBuster,
    ];

    fn name(self) -> &'static str {
        match self {
            TntKind::X5 => "tnt_x5",
            TntKind::X20 => "tnt_x20",
            TntKind::Nuclear => "nuclear_tnt",
            TntKind::Cluster => "cluster_tnt",
            TntKind::Lava => "lava_tnt",
            TntKind::Ice => "ice_tnt",
            TntKind::Water => "water_tnt",
            TntKind::Tunnel => "tunnel_tnt",
            TntKind::Meteor => "meteor_tnt",
            TntKind::Lightning => "lightning_tnt",
            TntKind::Bouncy => "bouncy_tnt",
            TntKind::ObsidianBuster => "obsidian_buster",
        }
    }

    fn id(self) -> String {
        format!("{MOD_ID}:{}", self.name())
    }

    fn from_short(s: &str) -> Option<TntKind> {
        let s = s.strip_prefix("luckytnt:").unwrap_or(s);
        Self::ALL.iter().copied().find(|k| k.name() == s)
    }

    fn fuse_ticks(self) -> i32 {
        match self {
            TntKind::X5 => 60,
            TntKind::X20 => 90,
            TntKind::Nuclear => 140,
            TntKind::Cluster => 60,
            TntKind::Lava => 70,
            TntKind::Ice => 60,
            TntKind::Water => 60,
            TntKind::Tunnel => 50,
            TntKind::Meteor => 100,
            TntKind::Lightning => 60,
            TntKind::Bouncy => 40,
            TntKind::ObsidianBuster => 70,
        }
    }
}

struct RegisteredKeys {
    items: Vec<(TntKind, ItemKey)>,
    smoke: ParticleKey,
    flame: ParticleKey,
    explosion: ParticleKey,
    snowflake: ParticleKey,
    lava: ParticleKey,
    splash: ParticleKey,
}

static KEYS: OnceLock<RegisteredKeys> = OnceLock::new();

#[derive(Clone, Debug)]
struct PrimedTnt {
    dim: String,
    pos: [i32; 3],
    kind: TntKind,
    fuse: i32,
    /// Horizontal direction for Tunnel / Bouncy TNTs.
    dir: [i32; 2],
    /// Remaining bounces (for Bouncy) or stage index (for secondary Cluster sub-munitions).
    stage: u8,
    /// If true, this is a virtual secondary burst (do not remove block on prime).
    virtual_burst: bool,
}

#[derive(Default)]
struct ModState {
    pending_prime: Vec<PrimedTnt>,
    active: Vec<PrimedTnt>,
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

    fn queue_prime(&mut self, dim: String, pos: [i32; 3], kind: TntKind, dir: [i32; 2], fuse: i32) {
        if self.active.iter().any(|p| p.dim == dim && p.pos == pos)
            || self.pending_prime.iter().any(|p| p.dim == dim && p.pos == pos)
        {
            return;
        }
        self.pending_prime.push(PrimedTnt {
            dim,
            pos,
            kind,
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
            rng: 0x517C_C1B7_2722_0A95,
        })
    })
}

fn dim_to_id(dim: LevelDimension, host: &dyn mod_api::Host) -> String {
    match dim {
        LevelDimension::Overworld => "minecraft:overworld".to_owned(),
        LevelDimension::Nether => "minecraft:the_nether".to_owned(),
        LevelDimension::End => "minecraft:the_end".to_owned(),
        LevelDimension::Custom(key) => {
            let _ = host;
            let _ = key;
            "minecraft:overworld".to_owned()
        }
    }
}

fn player_cardinal_dir(host: &dyn mod_api::Host, click: &BlockClick<'_>) -> [i32; 2] {
    let px = click.hit.point[0];
    let pz = click.hit.point[2];
    let dx = (click.pos[0] as f64 + 0.5) - px;
    let dz = (click.pos[2] as f64 + 0.5) - pz;
    if let Some(player) = host.player(click.player) {
        if let Some(rot) = player.entity().rotation(host) {
            let yaw = rot[0].to_radians();
            let fx = -yaw.sin() as f64;
            let fz = yaw.cos() as f64;
            if fx.abs() >= fz.abs() {
                return [if fx >= 0.0 { 1 } else { -1 }, 0];
            } else {
                return [0, if fz >= 0.0 { 1 } else { -1 }];
            }
        }
    }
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
    let id = stack.item().id(host);
    matches!(id.as_str(), "minecraft:flint_and_steel" | "minecraft:fire_charge")
}

fn block_state(host: &dyn mod_api::Host, id: &str) -> Option<BlockState> {
    let key = host.block_key(id)?;
    host.block_state_default(key)
}

fn set_block(level: LevelRef, host: &mut dyn ServerHost, pos: [i32; 3], state: BlockState) {
    let _ = level.set_block(
        host,
        pos,
        state,
        BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS,
    );
}

fn safe_explode(level: LevelRef, host: &mut dyn ServerHost, center: [f64; 3], radius: f32, fire: bool) {
    let _ = level.explode(
        host,
        None,
        center,
        radius,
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

fn detonate(level: LevelRef, host: &mut dyn ServerHost, tnt: &PrimedTnt) {
    let cx = tnt.pos[0] as f64 + 0.5;
    let cy = tnt.pos[1] as f64 + 0.5;
    let cz = tnt.pos[2] as f64 + 0.5;
    let center = [cx, cy, cz];
    let keys = KEYS.get();

    match tnt.kind {
        TntKind::X5 => {
            safe_explode(level, host, center, 10.0, false);
            for (ox, oz) in [(2.5, 0.0), (-2.5, 0.0), (0.0, 2.5), (0.0, -2.5)] {
                safe_explode(level, host, [cx + ox, cy, cz + oz], 6.0, false);
            }
        }
        TntKind::X20 => {
            safe_explode(level, host, center, 16.0, true);
            for i in 0..8 {
                let a = (i as f64) * std::f64::consts::TAU / 8.0;
                safe_explode(
                    level,
                    host,
                    [cx + a.cos() * 7.0, cy - 1.0, cz + a.sin() * 7.0],
                    10.0,
                    false,
                );
            }
            safe_explode(level, host, [cx, cy - 5.0, cz], 12.0, false);
        }
        TntKind::Nuclear => {
            safe_explode(level, host, center, 20.0, true);
            for ring in [8.0_f64, 15.0_f64] {
                let n = if ring < 10.0 { 8 } else { 12 };
                for i in 0..n {
                    let a = (i as f64) * std::f64::consts::TAU / (n as f64);
                    safe_explode(
                        level,
                        host,
                        [cx + a.cos() * ring, cy - 2.0, cz + a.sin() * ring],
                        10.0,
                        true,
                    );
                }
            }
            // Mushroom plume
            if let Some(k) = keys {
                for y in 0..18 {
                    let w = if y > 12 { 5.0 } else { 1.8 };
                    send_particle(
                        level,
                        host,
                        k.smoke,
                        [cx, cy + y as f64 * 1.4, cz],
                        [w, 0.8, w],
                        0.04,
                        28,
                    );
                    if y < 10 {
                        send_particle(
                            level,
                            host,
                            k.flame,
                            [cx, cy + y as f64 * 1.1, cz],
                            [1.6, 0.6, 1.6],
                            0.05,
                            18,
                        );
                    }
                }
                send_particle(level, host, k.explosion, [cx, cy + 16.0, cz], [6.0, 2.0, 6.0], 0.1, 20);
            }
            let _ = level.play_sound(
                host,
                "minecraft:entity.generic.explode",
                center,
                SoundSource::Blocks,
                6.0,
                0.45,
            );
        }
        TntKind::Cluster => {
            if tnt.stage == 0 {
                safe_explode(level, host, center, 5.0, false);
                if let Ok(mut st) = state().lock() {
                    for i in 0..10 {
                        let a = (i as f64) * std::f64::consts::TAU / 10.0;
                        let dist = 4.0 + st.next_f64() * 7.0;
                        let dx = (a.cos() * dist).round() as i32;
                        let dz = (a.sin() * dist).round() as i32;
                        let dy = (st.next_f64() * 4.0).round() as i32;
                        let delay = 12 + (st.next_u32() % 28) as i32;
                        st.active.push(PrimedTnt {
                            dim: tnt.dim.clone(),
                            pos: [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz],
                            kind: TntKind::Cluster,
                            fuse: delay,
                            dir: [0, 0],
                            stage: 1,
                            virtual_burst: true,
                        });
                    }
                }
            } else {
                safe_explode(level, host, center, 4.5, false);
            }
        }
        TntKind::Lava => {
            safe_explode(level, host, center, 8.0, true);
            let lava = block_state(host, "minecraft:lava");
            let magma = block_state(host, "minecraft:magma_block");
            let r: i32 = 8;
            for dx in -r..=r {
                for dz in -r..=r {
                    let dist_sq = dx * dx + dz * dz;
                    if dist_sq > r * r {
                        continue;
                    }
                    let px = tnt.pos[0] + dx;
                    let pz = tnt.pos[2] + dz;
                    if dist_sq <= (r - 2) * (r - 2) {
                        if let Some(st) = lava {
                            for dy in -3..=-1 {
                                set_block(level, host, [px, tnt.pos[1] + dy, pz], st);
                            }
                        }
                    } else if let Some(st) = magma {
                        set_block(level, host, [px, tnt.pos[1] - 1, pz], st);
                    }
                }
            }
            if let Some(k) = keys {
                send_particle(level, host, k.lava, center, [5.0, 2.0, 5.0], 0.1, 80);
            }
        }
        TntKind::Ice => {
            let packed_ice = block_state(host, "minecraft:packed_ice");
            let blue_ice = block_state(host, "minecraft:blue_ice");
            let snow = block_state(host, "minecraft:snow_block");
            let air = block_state(host, "minecraft:air");
            let r: i32 = 9;
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        let d2 = dx * dx + dy * dy + dz * dz;
                        if d2 > r * r {
                            continue;
                        }
                        let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                        let Some(cur) = level.block_state(host, p) else {
                            continue;
                        };
                        let id = cur.block().id(host);
                        if id == "minecraft:bedrock" || id == "minecraft:air" {
                            continue;
                        }
                        if id == "minecraft:water" || id == "minecraft:lava" {
                            if let Some(st) = packed_ice {
                                set_block(level, host, p, st);
                            }
                        } else if d2 <= (r - 3) * (r - 3) {
                            if let Some(st) = blue_ice {
                                set_block(level, host, p, st);
                            }
                        } else if d2 <= (r - 1) * (r - 1) {
                            if let Some(st) = packed_ice {
                                set_block(level, host, p, st);
                            }
                        } else if dy >= 0 {
                            if let Some(st) = snow {
                                set_block(level, host, p, st);
                            }
                        } else if let Some(st) = air {
                            let _ = st;
                        }
                    }
                }
            }
            if let Some(k) = keys {
                send_particle(level, host, k.snowflake, center, [6.0, 4.0, 6.0], 0.08, 120);
            }
            let _ = level.play_sound(
                host,
                "minecraft:block.glass.break",
                center,
                SoundSource::Blocks,
                3.0,
                0.7,
            );
        }
        TntKind::Water => {
            safe_explode(level, host, center, 8.0, false);
            let water = block_state(host, "minecraft:water");
            let r: i32 = 8;
            if let Some(st) = water {
                for dx in -r..=r {
                    for dz in -r..=r {
                        if dx * dx + dz * dz <= r * r {
                            for dy in -3..=0 {
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if let Some(cur) = level.block_state(host, p) {
                                    if cur.block().id(host) == "minecraft:air" {
                                        set_block(level, host, p, st);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(k) = keys {
                send_particle(level, host, k.splash, center, [6.0, 2.5, 6.0], 0.2, 140);
            }
        }
        TntKind::Tunnel => {
            let [fx, fz] = if tnt.dir == [0, 0] { [1, 0] } else { tnt.dir };
            let [rx, rz] = [-fz, fx];
            let air = block_state(host, "minecraft:air");
            if let Some(air_state) = air {
                for step in 0..28_i32 {
                    for side in -2..=2_i32 {
                        for dy in -1..=3_i32 {
                            let p = [
                                tnt.pos[0] + fx * step + rx * side,
                                tnt.pos[1] + dy,
                                tnt.pos[2] + fz * step + rz * side,
                            ];
                            if let Some(cur) = level.block_state(host, p) {
                                if cur.block().id(host) != "minecraft:bedrock" {
                                    set_block(level, host, p, air_state);
                                }
                            }
                        }
                    }
                }
            }
            safe_explode(level, host, center, 3.5, false);
            safe_explode(
                level,
                host,
                [cx + (fx * 14) as f64, cy + 1.0, cz + (fz * 14) as f64],
                3.0,
                false,
            );
            let _ = level.play_sound(
                host,
                "minecraft:entity.generic.explode",
                center,
                SoundSource::Blocks,
                3.0,
                0.8,
            );
        }
        TntKind::Meteor => {
            let fire = block_state(host, "minecraft:fire");
            let magma = block_state(host, "minecraft:magma_block");
            let obsidian = block_state(host, "minecraft:obsidian");
            safe_explode(level, host, center, 13.0, true);
            // Diagonal fiery trail from the sky
            if let Some(k) = keys {
                for s in 0..24 {
                    let f = s as f64;
                    send_particle(
                        level,
                        host,
                        k.flame,
                        [cx - f * 0.7, cy + f * 1.4, cz - f * 0.4],
                        [1.2, 1.2, 1.2],
                        0.05,
                        18,
                    );
                    send_particle(
                        level,
                        host,
                        k.smoke,
                        [cx - f * 0.7, cy + f * 1.4, cz - f * 0.4],
                        [1.8, 1.8, 1.8],
                        0.03,
                        14,
                    );
                }
            }
            // Meteor core at impact
            for dx in -2..=2_i32 {
                for dy in -2..=1_i32 {
                    for dz in -2..=2_i32 {
                        let d2 = dx * dx + dy * dy + dz * dz;
                        if d2 <= 5 {
                            let target = if d2 <= 2 { magma } else { obsidian };
                            if let Some(st) = target {
                                set_block(level, host, [tnt.pos[0] + dx, tnt.pos[1] - 2 + dy, tnt.pos[2] + dz], st);
                            }
                        } else if dy == 1 {
                            if let Some(st) = fire {
                                set_block(level, host, [tnt.pos[0] + dx, tnt.pos[1] + 1, tnt.pos[2] + dz], st);
                            }
                        }
                    }
                }
            }
        }
        TntKind::Lightning => {
            safe_explode(level, host, center, 4.0, false);
            for i in 0..12 {
                let a = (i as f64) * std::f64::consts::TAU / 12.0;
                let r = if i % 2 == 0 { 4.0 } else { 9.0 };
                let _ = level.spawn_mob(
                    host,
                    "minecraft:lightning_bolt",
                    [cx + a.cos() * r, cy, cz + a.sin() * r],
                    SpawnReason::Triggered,
                );
            }
            let _ = level.spawn_mob(host, "minecraft:lightning_bolt", center, SpawnReason::Triggered);
        }
        TntKind::Bouncy => {
            safe_explode(level, host, center, 5.5, false);
            if tnt.stage < 3 {
                let [dx, dz] = if tnt.dir == [0, 0] { [1, 0] } else { tnt.dir };
                let next_pos = [tnt.pos[0] + dx * 6, tnt.pos[1] + 1, tnt.pos[2] + dz * 6];
                if let Ok(mut st) = state().lock() {
                    st.active.push(PrimedTnt {
                        dim: tnt.dim.clone(),
                        pos: next_pos,
                        kind: TntKind::Bouncy,
                        fuse: 18,
                        dir: [dx, dz],
                        stage: tnt.stage + 1,
                        virtual_burst: true,
                    });
                }
            }
        }
        TntKind::ObsidianBuster => {
            let air = block_state(host, "minecraft:air");
            let r: i32 = 5;
            if let Some(air_state) = air {
                for dx in -r..=r {
                    for dy in -r..=r {
                        for dz in -r..=r {
                            if dx * dx + dy * dy + dz * dz <= r * r {
                                let p = [tnt.pos[0] + dx, tnt.pos[1] + dy, tnt.pos[2] + dz];
                                if let Some(cur) = level.block_state(host, p) {
                                    let bid = cur.block().id(host);
                                    if bid != "minecraft:bedrock" && bid != "minecraft:air" {
                                        set_block(level, host, p, air_state);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            safe_explode(level, host, center, 6.0, false);
        }
    }
}

struct LuckyTntPart {
    kind: TntKind,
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
        let dim = dim_to_id(event.click.dimension, host);
        let dir = player_cardinal_dir(host, event.click);
        if let Ok(mut st) = state().lock() {
            st.queue_prime(dim, event.click.pos, self.kind, dir, self.kind.fuse_ticks());
        }
        Some(InteractionResult::SuccessServer)
    }

    fn neighbor_changed(&self, host: &mut dyn LevelTicksHost, event: &mut NeighborChangedEvent) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if !host.has_neighbor_signal(pos) {
            return;
        }
        let dim = match event.dimension {
            LevelDimension::Overworld => "minecraft:overworld".to_owned(),
            LevelDimension::Nether => "minecraft:the_nether".to_owned(),
            LevelDimension::End => "minecraft:the_end".to_owned(),
            LevelDimension::Custom(_) => "minecraft:overworld".to_owned(),
        };
        if let Ok(mut st) = state().lock() {
            st.queue_prime(dim, pos, self.kind, [1, 0], self.kind.fuse_ticks());
        }
    }

    fn on_block_exploded(&self, _host: &mut dyn ServerHost, event: &mut OnBlockExplodedEvent<'_>) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let dim = event.explosion.dimension.to_owned();
        if let Ok(mut st) = state().lock() {
            let short_fuse = 10 + (st.next_u32() % 20) as i32;
            st.pending_prime.push(PrimedTnt {
                dim,
                pos,
                kind: self.kind,
                fuse: short_fuse,
                dir: [1, 0],
                stage: 0,
                virtual_burst: true,
            });
        }
    }
}

#[derive(Default)]
struct LuckyTntMod;

#[mod_api::horizon_mod]
impl Hooks for LuckyTntMod {
    fn register(&self, reg: &mut dyn Registrar, _cx: &RegistrationContext) {
        let mut items = Vec::with_capacity(TntKind::ALL.len());
        for &kind in TntKind::ALL {
            let id = kind.id();
            let block_key = reg.block_key(&id);
            let item_key = reg.item_key(&id);
            reg.attach_block_part(block_key, MOD_ID, Arc::new(LuckyTntPart { kind }));
            items.push((kind, item_key));
        }
        let _ = KEYS.set(RegisteredKeys {
            items,
            smoke: reg.particle_key("minecraft:smoke"),
            flame: reg.particle_key("minecraft:flame"),
            explosion: reg.particle_key("minecraft:explosion"),
            snowflake: reg.particle_key("minecraft:snowflake"),
            lava: reg.particle_key("minecraft:lava"),
            splash: reg.particle_key("minecraft:splash"),
        });
    }

    fn build_creative_mode_tab_contents(
        &self,
        _host: &mut dyn ClientHost,
        event: &mut BuildCreativeModeTabContentsEvent<'_>,
    ) {
        if event.tab != "minecraft:redstone_blocks" {
            return;
        }
        if let Some(keys) = KEYS.get() {
            for &(_kind, item_key) in &keys.items {
                event.items.push(ItemStack::of(item_key));
            }
        }
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.push(Command::new("ltnt"));
        event.commands.push(Command::new("ltnt list"));
        event.commands.push(Command::new("ltnt give"));
        event.commands.push(Command::new("ltnt give <tnt:word>"));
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
                let list = TntKind::ALL
                    .iter()
                    .map(|k| k.name())
                    .collect::<Vec<_>>()
                    .join(", ");
                event
                    .replies
                    .push(Text::literal(format!("Lucky TNT ({}): {list}", TntKind::ALL.len())));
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
                if let Some(name) = parts.next() {
                    let Some(target) = TntKind::from_short(name) else {
                        event.replies.push(Text::literal(format!("Unknown TNT: {name}")));
                        return Flow::Cancel;
                    };
                    if let Some(&(_, item_key)) = keys.items.iter().find(|(k, _)| *k == target) {
                        let _ = player.give_stack(host, ItemStack::of(item_key));
                        event.replies.push(Text::literal(format!("Gave {}", target.id())));
                    }
                } else {
                    for &(_, item_key) in &keys.items {
                        let _ = player.give_stack(host, ItemStack::of(item_key));
                    }
                    event
                        .replies
                        .push(Text::literal(format!("Gave all {} Lucky TNTs!", keys.items.len())));
                }
            }
            _ => {
                event
                    .replies
                    .push(Text::literal("Usage: /ltnt list | /ltnt give [id]"));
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
            (to_prime, due, ticking)
        };

        // Start newly primed TNTs: play sound and move into active list.
        let air = block_state(host, "minecraft:air");
        let mut newly_active = Vec::new();
        for p in to_prime {
            if !p.virtual_burst {
                // Keep the block visible during fuse so the player sees it smoking!
                // Remove it right before detonation below.
                let _ = &air;
            }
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

        // Fuse warning particles every 3 ticks.
        if let Some(keys) = KEYS.get() {
            for p in &ticking {
                if p.fuse % 3 == 0 {
                    let c = [p.pos[0] as f64 + 0.5, p.pos[1] as f64 + 1.05, p.pos[2] as f64 + 0.5];
                    send_particle(level, host, keys.smoke, c, [0.15, 0.1, 0.15], 0.02, 4);
                    if matches!(p.kind, TntKind::Nuclear | TntKind::Meteor | TntKind::Lava)
                        || p.fuse < 20
                    {
                        send_particle(level, host, keys.flame, c, [0.2, 0.12, 0.2], 0.03, 4);
                    }
                }
            }
        }

        // Detonate finished fuses.
        for p in &due {
            if !p.virtual_burst {
                if let Some(air_state) = air {
                    set_block(level, host, p.pos, air_state);
                }
            }
            detonate(level, host, p);
        }
    }
}
