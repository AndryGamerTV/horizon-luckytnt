# Open TNT Collection (Horizon 26.4.1) — v2.0.0

**58 real TNT blocks** ported strictly from **5 verified open-source (`Unlicense` / `MIT`) Minecraft mods** — zero procedural textures, zero throwable dynamite sticks!

## Included Mods (58 TNT blocks, `Open TNT (58)` Creative Tab)
| Source Mod | License | Blocks |
|------------|---------|--------|
| [SnurfTech/the-tnt-update](https://github.com/SnurfTech/the-tnt-update) | Unlicense | **28** (`2x`, `5x`, `10x`, `Immediate`, `Nuclear`, `Hole`, `World Eater`, `Ice`, `Nether`, + 19 Ore/Deepslate Ore/Ancient Debris TNTs) |
| [mackeyScott/WeirdTNT](https://github.com/mackeyScott/WeirdTNT) | MIT | **17** (`Attractor`, `Blink`, `BNT` (25 bees), `Book`, `Breach`, `Chunk`, `Cluster`, `GraviTNT`, `Lava`, `Lightning`, `Obsidian Chunk`, `Rainbow`, `Randomise`, `Repulsor`, `Restore`, `Teleporting`, `Water`) |
| [Mingli29M/more-tnt](https://github.com/Mingli29M/more-tnt) | MIT | **10** (`Automatic`, `Cluster`, `Condensed`, `Fire`, `Grass`, `Sculk Sensor`, `Sculk`, `Small`, `Underwater`, `Water`) |
| [Adrian-MC20/tunneler-tnt](https://github.com/Adrian-MC20/tunneler-tnt) | MIT | **2** (`Heavy TNT`, `Tunneler TNT` — noisy ore/chest/spawner-safe tunnel) |
| [Derec-Mods/MoniTNT](https://github.com/Derec-Mods/MoniTNT) | MIT | **1** (`Moni TNT`) |

## Excluded Mod
- `SlimingHD/LuckyTNTMod` & `LuckyTNTLib` were **not** copied because `mods.toml` inside the mod explicitly declares `license="All Rights Reserved"` (the repo's `LICENSE.txt` is default Forge MDK boilerplate, and `LuckyTNTLib` has no license file).

## Commands
- `/opentnt list` — overview & source pack names
- `/opentnt pack <tnt_update|weirdtnt|more_tnt|tunneler|moni|all>` — give a mod's TNT blocks
- `/opentnt give <id>` — give a specific TNT block
