# Lucky TNT & Dynamite (Horizon) v0.3.0

Clean-room Rust native mod (`api = "0.2"`, MIT) for **Horizon 26.4.1** featuring:
- **200 unique TNT blocks** in the **Lucky TNT (200)** creative tab (`power`, `nuke`, `cluster`, `element`, `biome`, `build`, `mine`, `mob`, `weather`, `chaos`)
- **20 throwable dynamite sticks** with simulated gravity flight, block raycast collision (`LevelRef::clip`), smoke/flame trail, and impact detonation — in the **Lucky Dynamite** creative tab
- **Remote Detonator** (`luckytnt:detonator`) — triggers all primed TNTs instantly
- **Real entity physics:** Vortex/Black Hole pull, Shockwave/Repulsor blast push, Blink teleport
- **Block shuffle (`Randomise`)** & **Explosion Undo (`/ltnt undo`)** snapshot restore
- **621 original procedural 16×16 textures** + **EN / RU / UK** translations

## Open-source Inspiration (MIT)
Special mechanics inspired by:
- [mackeyScott/WeirdTNT](https://github.com/mackeyScott/WeirdTNT) (MIT) — Attractor, Repulsor, Blink, Randomise, Restore
- [Mingli29M/more-tnt](https://github.com/Mingli29M/more-tnt) (MIT) — Throwable Dynamite sticks

## Commands
- `/ltnt list` — overview & pack names
- `/ltnt give <id>` — give any TNT, dynamite, or `detonator`
- `/ltnt pack <category|dynamite>` — give an entire pack
- `/ltnt random` — random TNT
- `/ltnt undo` — restore the last explosion snapshot
