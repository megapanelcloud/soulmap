<p align="center"><img src="docs/images/icon.png" width="96" alt="MegaPanel logo"></p>

# SoulMap

**3D web map for Soulshale servers.** Players open a link, fly over the worlds,
zoom from a single block to the whole continent, and see each other move live.

![The web map with a small village, two players and markers](docs/images/map-players.png)

> [!TIP]
> **Need a Minecraft server?** Host your Soulshale server at [MegaPanel](https://megapanel.cloud/): free Soulshale package, plugins, console and backups in one panel.

SoulMap is a native port of [BlueMap](https://github.com/BlueMap-Minecraft/BlueMap) to
[Soulshale](https://soulshale.org): the renderer is written anew in Rust and runs inside the
server; the web app is BlueMap's, with another name and colours. It is not made or endorsed by the
BlueMap project. [What comes from where](NOTICE.md).

- **Real 3D.** The models and textures of the game, resource packs, biome colours, water, light,
  soft shadows in corners; near places as 3D models, far ones as a relief with three zoom levels.
- **Every world.** Overworld, Nether, End and extra worlds get a map on their own, also when they
  are loaded later. Several maps of one world with different settings are possible.
- **Live.** Players with their skins, day and night, markers; built blocks appear after some
  seconds without reloading the page.
- **Off the tick.** Own threads that read chunks without holding up a world and take breaks when
  the server is busy. Only what changed is drawn.
- **Permissions and placeholders.** [Nodes](docs/permissions.md) for every command, hiding from the
  map, and 24 [placeholders](docs/placeholders.md) for scoreboards, tab lists and the like. Markers
  and names on the map can show other plugins' placeholders.
- **One file.** Web app and web server are inside; no Java, no database.

| Up close | From far away |
|---|---|
| ![Snowy mountains and forest in 3D](docs/images/map-terrain.png) | ![The whole explored world from above](docs/images/map-overview.png) |

## Installation

1. Download `soulmap-<version>.soul` from the
   [releases page](https://github.com/megapanelcloud/soulmap/releases), put it into the server's
   `plugins/` folder and restart the server.
2. SoulMap draws with the models and textures of the Minecraft client, which only Mojang may
   distribute. Open `plugins/soulmap/config.toml`, read the note, and if you agree with the
   [Minecraft EULA](https://www.minecraft.net/eula) set

   ```toml
   accept-download = true
   ```

3. Run `/soulmap reload`. The client (about 40 MB) is downloaded once per Minecraft version, then
   the worlds are drawn. `/soulmap status` shows how far it is.
4. Open `http://<your server>:8100`. The port must be open in the firewall. Set
   `web-server.public-url` to the address players use, so `/soulmap link` works for them.

It needs Soulshale `0.1.0-beta.37` for Minecraft 26.4.1 or newer with native plugins turned on (the
default). The package has the library of the systems it was built for, see
[Development](docs/development.md#building); tested is Linux on x86_64 (glibc 2.28 or newer).

## Everyday use

| You want to | Do |
|---|---|
| Send players to the map | `/soulmap link`, or `%soulmap_url%` in another plugin |
| Not be seen on the map | `/soulmap hide` |
| See what it is doing | `/soulmap status` |
| Change settings | edit `config.toml` or `maps/<map>.toml`, then `/soulmap reload` |
| Leave a world out | `maps.ignore-worlds` in `config.toml`, and delete its file in `maps/` |
| Hide a secret base | `render-mask` in the map's file: leaves out the place and who stands there |
| Use a resource pack | put it into `plugins/soulmap/packs/`, then `/soulmap reload` |
| Offer HTTPS or a password | [a reverse proxy](docs/reverse-proxy.md) |

## Placeholders

For scoreboards, tab lists and other plugins, in Soulshale's placeholder service;
[soulshale-placeholders](https://github.com/MobilGame06/soulshale-placeholders) adds `/papi parse`
to try them out.

| Placeholder | Shows | Example |
|---|---|---|
| `%soulmap_url%` | The address of the map | `https://map.example.org` |
| `%soulmap_link%` | A link to the player's own position | `https://map.example.org/#overworld:12:64:…` |
| `%soulmap_status%` | What it is doing | `rendering` |
| `%soulmap_progress%` | How far the drawing is, in percent | `42.5` |
| `%soulmap_players%` | Players who are visible on the map | `7` |
| `%soulmap_viewers%` | People who have the map open | `2` |

[All 24 placeholders](docs/placeholders.md), also per map.

## Documentation

- [Commands](docs/commands.md) · [Permissions](docs/permissions.md) · [Placeholders](docs/placeholders.md)
- [Configuration](docs/configuration.md): every setting, resource packs, files, disk space
- [Markers](docs/markers.md): points, lines and areas on the map
- [Reverse proxy](docs/reverse-proxy.md): HTTPS, a password, a path of your website
- [Development](docs/development.md): building, tests, how it works
- [Changes](CHANGELOG.md)

## Speed

On a desktop with 24 threads, 8 of them drawing, a fully generated overworld of 1088×1088 blocks
(1156 tiles) took 3.1 seconds from purge to finished and 80 MB on disk. The server process, plugin
included, used at most 484 MB meanwhile. Your numbers depend on processor and terrain.

## What BlueMap has and SoulMap does not

- BlueMap's add-ons and its API for other plugins do not work here.
- Its storages in SQL databases, and running without a server (its command line version).
- Entities are not drawn, like in BlueMap without add-ons.
- Blurred edges of render masks: edges are sharp.
- BlueMap reads worlds of many Minecraft versions; SoulMap draws the running server's worlds.

The files of a BlueMap installation (its configuration and tiles) are not taken over.

## License

[MIT](LICENSE). Parts of BlueMap, also MIT: see [NOTICE.md](NOTICE.md). Minecraft's models and
textures belong to Mojang; they are not part of this repository or package.
The MegaPanel name and logo are not covered by the MIT license.

---
Made by [MegaPanel](https://megapanel.cloud/) · Host your Soulshale server now at [megapanel.cloud](https://megapanel.cloud/)

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.
