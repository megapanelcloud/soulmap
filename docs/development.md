# Development

## Building

You need Rust (the version in `rust-toolchain.toml`). The built web app is in the repository, so Node is
needed only for changes to it.

```sh
cargo build --release          # target/release/libsoulmap.so
./scripts/package.sh           # dist/soulmap-<version>.soul for this platform
./scripts/build-webapp.sh      # webapp/ -> assets/web/ (Node 20 or newer)
```

`package.sh` takes targets (`./scripts/package.sh x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu`)
and puts all of them into one package. With [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild)
installed the Linux libraries run from glibc 2.28 on, like the server; without it they need the
glibc of the machine that built them, and the script warns.

To try a build put a folder into the server's `plugins/` with `plugin.toml`, `lang/` and the library
next to each other. The server never unloads plugins: restart it for a new build.

## Tests

```sh
cargo test
cargo clippy --all-targets
cargo fmt --check
```

The tests need no server and no download: the world, the resource packs and the clock are small
stand-ins (`engine::map::MemoryWorld`, `Pack::embedded`). They cover the formats down to the byte, the
renderer face by face, the queue with real threads, and everything the map's address answers. Tests also
read the documentation: a command, permission, placeholder or setting that is missing in `docs/`
fails.

For everything that needs a server use [soulshale-bots](https://github.com/hthoene/soulshale-bots).

## How it works

```
events, commands ──> plugin ──> manager ──> map ──> render ──> tiles ──> web ──> browser
                                  ^          |
                       what, when |          └── chunks of the world (capture_chunks)
```

| Module | Job |
|---|---|
| `plugin/`, `commands/`, `events/` | The only parts that know the server. `plugin/service/` starts and reloads everything on a thread of its own and adds or takes out the maps of worlds that come and go, `plugin/live.rs` asks for players and markers |
| `engine/manager/` | Decides what is drawn when: changed places first, then what is new, from the middle outwards. Render threads, breaks, freezing |
| `engine/map.rs` | One map: draws a job of 4×4 tiles from 9×9 chunks, if their hashes changed |
| `engine/lowres.rs` | The far view |
| `logic/chunk/` | Reads a chunk's NBT: blocks, light, biomes, heightmaps, and the hash of all of it |
| `logic/render/` | From blocks to faces: models, liquids, masks, tinting, corner shading; `mesh.rs` writes PRBM |
| `logic/resources/` | Packs, blockstates, models, textures, biomes |
| `logic/` (the rest) | Markers, players, permissions, positions of tiles |
| `download.rs` | Downloads the client from Mojang and checks its SHA-1 |
| `storage/` | Atomic writes, which tile was drawn from what, what admins and players set |
| `web/` | What the map's address answers: the web app, settings, players and markers, and which folders Soul2Web sends by itself |
| `plugin/web.rs` | The connection to [Soul2Web](https://github.com/megapanelcloud/soul2web), which listens, limits requests and holds the live connections |
| `config.rs`, `map_config.rs`, `placeholders.rs` | Settings and the values of the placeholders |

Things worth knowing:

- **No callback waits.** Events only leave a note for the manager. Chunks are read by
  `World::capture_chunks` on the render threads.
- **An empty server is paused.** Tasks of worlds do not run then; tasks of `Owner::Global` do. Ask
  the global owner for what is needed at the start.
- **`World::all` also lists unloaded worlds.** Look at `world_flag::LOADED`.
- **Hashes decide.** A tile is drawn again when the hash of its chunks, settings or packs differs.
  When the picture is the same (something changed in a cave), nothing is written or sent. Raise
  `RENDER_VERSION` in `map_config.rs` when the renderer draws something differently. A new
  version alone draws nothing again: a release that changes what is drawn sets `DRAWN_SINCE` in
  `src/plugin/service/inputs.rs` to its version.
- **Formats are BlueMap's.** Tiles (`tiles/0/x../z...prbm`), the far view (`tiles/1..3/*.png`: colours
  above, heights and light below), `textures.json`, `settings.json` and `live/*.json` are what
  BlueMap's web app reads. Do not change them on one side only.
- **Values from others are text.** Player names and placeholders are escaped before they get into
  marker HTML; the web app shows names with `textContent`.

## Updating the web app

`webapp/` is BlueMap's web app with a few changes (listed in [NOTICE.md](../NOTICE.md)). To take a
newer one over, copy its `common/webapp`, apply the changes again, run `scripts/build-webapp.sh`, and
compare the formats above. `assets/extensions/` is BlueMap's `resourceExtensions`.
