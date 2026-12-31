# Lucky TNT (Horizon)

Clean-room Rust native mod (`api = "0.2"`) for **Horizon 26.4.1** (`nightly-2026-12-31-b7fad5b`).
Adds 12 custom explosive TNT blocks with original procedural pixel-art textures, crafting recipes, loot tables, redstone/flint-and-steel/chain ignition, and a `/ltnt` command.

> Original clean-room implementation inspired by classic custom TNT mods. Contains no third-party JAR code or assets.

## Included TNTs (12)
| ID | Name | Effect |
|----|------|--------|
| `luckytnt:tnt_x5` | TNT x5 | 5x power crater blast |
| `luckytnt:tnt_x20` | TNT x20 | Massive multi-stage crater |
| `luckytnt:nuclear_tnt` | Nuclear TNT | Long fuse, warning smoke/flames, huge fallout crater |
| `luckytnt:cluster_tnt` | Cluster TNT | Splits into 10 secondary primed blasts in a ring |
| `luckytnt:lava_tnt` | Lava TNT | Craters and fills the floor with lava & magma |
| `luckytnt:ice_tnt` | Ice TNT | Flash-freezes area into packed ice, ice & snow |
| `luckytnt:water_tnt` | Water TNT | Creates a flooded crater |
| `luckytnt:tunnel_tnt` | Tunnel TNT | Bores a 28-block horizontal tunnel away from the player |
| `luckytnt:meteor_tnt` | Meteor TNT | Calls down a fiery meteor crater after countdown |
| `luckytnt:lightning_tnt` | Lightning TNT | Summons a ring of real lightning bolts |
| `luckytnt:bouncy_tnt` | Bouncy TNT | Chains 4 hopping explosions across the ground |
| `luckytnt:obsidian_buster` | Obsidian Buster | Breaks obsidian & reinforced blocks in a tight sphere |

## Triggers & Commands
- Right-click with **Flint and Steel** or **Fire Charge**
- Power with **Redstone**
- Destroy by another **Explosion** (chain reaction)
- `/ltnt` or `/ltnt list` — list all TNT IDs
- `/ltnt give` — give yourself all 12 TNTs
- `/ltnt give <id>` — give yourself a specific TNT (e.g. `/ltnt give nuclear_tnt`)
