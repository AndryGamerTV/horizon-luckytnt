# Weird TNT (Horizon 26.4.1 Port)

Faithful Rust port (`api = "0.2"`, MIT) of **[mackeyScott/WeirdTNT](https://github.com/mackeyScott/WeirdTNT)** for **Horizon 26.4.1**.

All previously generated custom TNTs, dynamites, and detonator have been removed — this mod contains **only the 17 original WeirdTNT blocks** with their real textures, real crafting recipes, and ported behaviors.

## All 17 WeirdTNT Blocks (`Weird TNT` Creative Tab)
| ID | Name | Behavior |
|----|------|----------|
| `attractor_tnt` | Attractor TNT | Pulls entities inward during 80-tick fuse, then explodes |
| `blink_tnt` | Blink TNT | Teleports nearby entities randomly far away |
| `bnt` | BNT | Spawns 25 bees |
| `book_tnt` | Book TNT | Scatters 10 books outward and explodes |
| `breach_tnt` | Breach TNT | Fast 5-tick breach explosion |
| `chunk_tnt` | Chunk TNT | Clears the 16×16 chunk slice |
| `cluster_tnt` | Cluster TNT | Delayed diamond cluster of secondary explosions |
| `gravity_tnt` | GraviTNT | Launches nearby entities skyward |
| `lava_tnt` | Lava TNT | Fills Manhattan diamond (r=4) with lava |
| `lightning_tnt` | Lightning TNT | Strikes expanding rings of lightning bolts |
| `otower_tnt` | Obsidian Chunk TNT | Fills chunk slice with obsidian |
| `rainbow_tnt` | Rainbow TNT | Places rainbow wool & spawns sheep |
| `randomise_tnt` | Randomise TNT | Shuffles solid blocks (skips air/bedrock/chests/glass/doors) |
| `repulsor_tnt` | Repulsor TNT | Blasts nearby entities outward & upward |
| `restore_tnt` | Restore TNT | Restores the last destroyed snapshot (or fills terrain mound) |
| `tele_tnt` | Teleporting TNT | Teleports itself every 5 ticks during fuse, then explodes |
| `water_tnt` | Water TNT | Fills Manhattan diamond (r=4) with water |

## Commands
- `/weirdtnt list` — list all 17 TNT IDs
- `/weirdtnt give` — give all 17 WeirdTNT blocks
- `/weirdtnt give <id>` — give a specific block

## Credits & License
Original mod: [mackeyScott/WeirdTNT](https://github.com/mackeyScott/WeirdTNT) — Copyright (c) 2025 mackeyScott, **MIT License**.
