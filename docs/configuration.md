# Configuration

Everything is in `plugins/soulmap/`. The files are created with comments on the first start.

| Path | What it is |
|---|---|
| `config.toml` | Settings for everything |
| `maps/<id>.toml` | One map each; the file name is its id |
| `packs/` | Resource packs, folders or `.zip` |
| `web/` | Your own files for the web app |
| `state.json` | What admins and players set by command: stopped, frozen maps, hidden players |
| `data/` | Everything SoulMap makes itself; may be deleted while the server is off, it is made again |

After a change run `/soulmap reload`. It checks all files first: with a mistake (also a misspelled
name) nothing changes, the maps stay online, and the message names file, line and reason.

A world that is loaded or unloaded while the server runs needs no reload: within some seconds its
map is added or taken out. The other maps, the web address and open pages stay as they are; a page
that is open lists a new map after it is loaded again. Should a file in `maps/` have a mistake at
that moment, no map is added until it is fixed and reloaded.

## config.toml

| Setting | Default | Meaning |
|---|---|---|
| `config-version` | `1` | The version of this file; do not change it |
| `accept-download` | `false` | Whether SoulMap may download the Minecraft client from Mojang, under the [Minecraft EULA](https://www.minecraft.net/eula). **Turning it on also puts the map online**, see [who can see the map](#who-can-see-the-map) |

### `[render]`

| Setting | Default | Meaning |
|---|---|---|
| `threads` | `0` | Threads that draw. `0`: a third of the cores, at least one |
| `max-mspt` | `40.0` | Above this many milliseconds per tick threads take breaks, down to one. `0`: never |
| `player-limit` | `0` | Stops drawing while this many players are online. `0`: never |
| `update-cooldown-seconds` | `15` | How long a changed place waits before it is drawn again |
| `full-update-minutes` | `1440` | How often all region files are compared with the maps. `0`: only at the start |

### `[maps]`

| Setting | Default | Meaning |
|---|---|---|
| `ignore-worlds` | `[]` | Worlds that get no map on their own, e.g. `["minecraft:the_nether"]`. A file in `maps/` still counts |

### `[web-server]`

[Soul2Web](https://github.com/megapanelcloud/soul2web) (0.2.0 or newer) serves the map on the port
set here; SoulMap opens none of its own. Without it the maps are drawn, but nobody can open them,
and the console says what to install. The server's owner can also move or close the address in
Soul2Web's `config.toml` (`[address.soulmap]`); `/soulmap link` and `%soulmap_url%` follow.
The admins of Soul2Web can open the map in its web interface as well.

| Setting | Default | Meaning |
|---|---|---|
| `enabled` | `true` | Without it the maps are drawn, but nobody can open them |
| `ip` | `"0.0.0.0"` | Where it listens. `"127.0.0.1"` behind a [reverse proxy](reverse-proxy.md) |
| `port` | `8100` | Its port (TCP) |
| `public-url` | `""` | The address for players, in `/soulmap link` and `%soulmap_url%`. Empty: `http://localhost:<port>` |
| `max-connections` | `512` | Open connections, at most 10000; an open map needs up to about seven. A quarter of them stays free of live updates |
| `max-connections-per-address` | `64` | Of them by one address of the internet, so that nobody can take all. This machine and local networks are not limited, also visitors a host passes on through a gateway with a local address. `0`: no limit, for a proxy or CDN elsewhere |
| `max-requests-per-second` | `2000` | Requests per second that are answered, of everybody together; more get `429 Too Many Requests`. `0`: no limit |
| `max-requests-per-second-per-address` | `500` | The same for one address of the internet. This machine and local networks are not limited by it. `0`: no limit |
| `keep-server-awake` | `true` | Keeps an empty server from going to sleep, so the map can always be reached |

#### Who can see the map

**With the defaults the map is public.** It listens on every address of the machine
(`0.0.0.0:8100`) and has no login: anyone who can reach the port sees all mapped worlds and the
players online, live. To limit that, set `ip = "127.0.0.1"` and put a
[reverse proxy](reverse-proxy.md) with a password in front, close the port in the firewall, or set
`enabled = false`. `ignore-worlds`, `render-mask` and `[players]` limit what is shown.

`accept-download` only controls the download of the client. Without it, and without a client
downloaded before, nothing is drawn and the map is not served. Once the client is in
`data/`, SoulMap draws and serves the map also with `accept-download = false`.

#### Live updates

Open maps get players, markers and changed tiles over a live connection.

- Markers of one map above about 1 MiB do not fit into it. Open pages then load them over HTTP,
  spread over a few seconds so that not all viewers ask at once, and the console says so once.
- A viewer whose connection falls more than 4 MiB behind misses updates. They see the current
  state with the next change or after loading the page again.

#### Request limits

Every file the web app loads is one request, so is every tile. Each limit is a bucket of five
seconds of its rate (10000 and 2500 requests with the defaults), filled again at that rate: opening
a map, also at the highest view distances, passes at once. A tile that was refused stays empty
for that viewer until they move away and back or load the page again, so raise the limits if many
people look at the map at once with high view distances (about 2500 requests each at the highest,
a few hundred with the default ones).

What the limits do not do:

- **Behind a reverse proxy, a CDN on a local address or a host's gateway** (MegaPanel among others)
  all visitors have the same local address. The limit per address does not apply to them; only
  the limit for everybody does, and one visitor who asks too much can use it up for all. Limit
  single visitors at the proxy, if you have one.
- **A proxy or CDN with a public address** counts as one visitor: set
  `max-requests-per-second-per-address = 0` then, like `max-connections-per-address`.
- They are no protection against a flood of connections or traffic; that is the job of a firewall
  or a proxy. `429` answers cost little, but they are not free.

### `[web-app]`

| Setting | Default | Meaning |
|---|---|---|
| `use-cookies` | `true` | Remembers each viewer's settings in their browser |
| `default-to-flat-view` | `false` | Opens maps from above |
| `start-location` | `""` | The part of an address after `#` to open first. Empty: the first map |
| `min-zoom-distance`, `max-zoom-distance` | `5`, `100000` | How near and far viewers can zoom, in blocks |
| `resolution-default` | `1.0` | Sharpness: `0.5`, `1` or `2` |
| `hires-slider` | `{ min = 0, default = 100, max = 500 }` | View distance of the 3D models, in blocks |
| `lowres-slider` | `{ min = 500, default = 2000, max = 7000 }` | View distance of the far view, in blocks |
| `scripts`, `styles` | `[]` | Extra scripts and styles, see [your own files](#your-own-files) |

### `[players]`

| Setting | Default | Meaning |
|---|---|---|
| `enabled` | `true` | Shows players on the map |
| `update-interval-ms` | `1000` | How often positions are sent, at least 250 |
| `hide-game-modes` | `["spectator"]` | Players in these modes are not shown |
| `hide-vanished` | `true` | Hides players another plugin hides, see [Vanished players](#vanished-players) |
| `ignore-player-hiders` | `false` | Does not ask players who see none of the others, see [Vanished players](#vanished-players) |
| `hide-invisible` | `true` | Hides players with the invisibility effect |
| `hide-sneaking` | `false` | Hides sneaking players |
| `hide-below-sky-light` | `0` | Hides players at places with less sky light (0 to 15), e.g. `1`: who is under ground |
| `hide-below-block-light` | `0` | The same with block light |
| `hide-in-other-worlds` | `false` | Leaves players of other worlds out of a map's list |
| `name-format` | `"{name}"` | The name on the map; [placeholders](placeholders.md) of other plugins work |
| `skin-download` | `true` | Fetches skins from Mojang for the faces; otherwise everybody is Steve |

Players can also hide themselves (`/soulmap hide`), and `soulmap.hidden` hides somebody for good
([permissions](permissions.md)). Hidden players are not sent to browsers at all, and neither are
players in worlds that have no map, such as those in `ignore-worlds`, or in places the
`render-mask` of the maps leaves out.

#### Vanished players

The map has no viewer of its own: whoever has the link sees it. So with `hide-vanished`, a player
is **left off the map as soon as they are hidden from anybody**:

- A plugin hides them from everybody by default, or
- a plugin hides them from at least one online player (`hideEntity`), for example a vanish that
  still shows them to the staff.
- They stay off after that player has left, until somebody who could not see them sees them again,
  or until they rejoin.
- Somebody who has just joined appears one update later, and nobody is shown while the server
  cannot be asked.

The player list, `players.json`, `%soulmap_players%` and `%soulmap_visible%` follow the same rule.

> [!WARNING]
> **A vanish that hides from single players can only be noticed while somebody is online who cannot
> see the vanished player.** Somebody who vanishes alone, or among staff who all see them, is shown.
> Give your team `soulmap.hidden`, or let them use `/soulmap hide`, to keep them off for good.

Every plugin that hides players counts, also one that hides them for another reason: whoever it
hides from somebody is not on the map. One case has a setting of its own: a player who sees **none
of the others**, typically through a "hide players" item in a lobby, takes all of them off the map
while they do (when there are at least two others). With `ignore-player-hiders = true` such players
are not asked.

> [!CAUTION]
> With `ignore-player-hiders = true`, two or more vanished players are shown if the only players
> who cannot see them see nobody else at all, for example one visitor on an otherwise empty server.

`hide-vanished = false` shows everybody who is hidden by another plugin.

### `[markers]`

| Setting | Default | Meaning |
|---|---|---|
| `spawn` | `true` | Marks the world's spawn |
| `update-interval-seconds` | `10` | How often placeholders in [markers](markers.md) are filled in again |

## maps/\<id\>.toml

Every loaded world gets a file with settings that fit it. For another map of the same world copy
the file under a new name; to remove a map delete its file and add the world to `ignore-worlds`.
Settings marked ⟳ draw the map again.

| Setting | Overworld | Meaning |
|---|---|---|
| `world` ⟳ | | The world, e.g. `"minecraft:overworld"` |
| `name` | | Its name in the web app |
| `sorting` | `0` | Lower numbers come first |
| `start-pos` | the spawn | Where the map opens, `[x, z]` |
| `sky-color`, `void-color` | `"#7dabff"`, `"#000000"` | Colours above and below the world |
| `sky-light` | `1.0` | How bright the sun is when the map opens, 0 to 1 |
| `ambient-light` | `0.1` | Light in complete darkness, 0 to 1 |
| `remove-caves-below-y` ⟳ | `55` | Leaves out dark places below this height. `10000`: everywhere, `-10000`: keeps all caves |
| `cave-detection-ocean-floor` ⟳ | `-5` | Counts only what is this far below the sea floor as a cave. `10000`: off |
| `cave-detection-uses-block-light` ⟳ | `false` | Keeps lit caves |
| `min-inhabited-time` ⟳ | `0` | Shows only chunks players were near for this many ticks |
| `render-mask` ⟳ | `[]` | Which part is shown, see below |
| `render-edges` ⟳ | `true` | Draws the cut where the mask ends |
| `edge-light-strength` ⟳ | `8` | Light on that cut, 0 to 15 |
| `enable-perspective-view`, `enable-flat-view`, `enable-free-flight-view` | `true` | Views the web app offers. With only the flat view tiles are smaller ⟳ |
| `enable-hires` ⟳ | `true` | The 3D models. Without them only the far view is drawn: fast and small |
| `ignore-missing-light-data` ⟳ | `false` | Draws chunks without light fully lit instead of leaving them out |
| `marker-sets` | | [Markers](markers.md) |

### Showing a part of a world

`render-mask` is a list of areas. Without any everything is shown. Otherwise the last area that
contains a block decides: it shows it, or with `subtract = true` hides it. If the first area
subtracts, everything outside of it is shown.

```toml
# A circle around the spawn, without a secret base in it.
render-mask = [
  { type = "circle", center-x = 0, center-z = 0, radius = 2000 },
  { type = "box", min-x = 300, max-x = 364, min-z = -80, max-z = -16, max-y = 40, subtract = true },
]
```

| Type | Fields |
|---|---|
| `box` | `min-x`, `max-x`, `min-z`, `max-z`; what is missing has no limit |
| `circle` | `center-x`, `center-z`, `radius` |
| `ellipse` | `center-x`, `center-z`, `radius-x`, `radius-z` |
| `polygon` | `shape = [[x, z], [x, z], [x, z]]` |

All of them take `min-y` and `max-y`. Edges are cut exactly at blocks. A mask hides places on the
map, and the players who stand there; it does not keep players from finding them in the game.

After a change of the mask and a reload, the map's tiles are deleted and drawn again, so nothing
that is now left out stays behind. Browsers that have the map open may keep the old picture until
the page is loaded again.

## Resource packs

Put packs into `packs/` as a folder or `.zip` and reload. They go over each other in the order of
their names, the last one on top, and all of them over the game's own files. Data packs with biomes
belong there too when the colours of their biomes should be right. A changed pack draws all maps
again. Shaders and models of mods with their own format are not used.

## Your own files

Files in `web/` are served next to the web app and win over its own files of the same name:

```toml
[web-app]
styles = ["custom.css"]      # plugins/soulmap/web/custom.css
```

Pictures for markers go there as well. Everything in `web/` is public.

## Space and time

The 3D models take most of the space: about 70 KB for each tile of 32×32 blocks, 80 MB for the
1088×1088 blocks we measured. `remove-caves-below-y`, a mask, `min-inhabited-time` or, most of all,
`enable-hires = false` make it less; turning it off deletes the map's tiles and draws the far view
again. `/soulmap purge <map>` deletes a map's tiles; the folders of maps you removed stay in
`data/maps/` until you delete them. When the map cannot be saved, for example on a full disk,
drawing waits and says so in the console until saving works again.

## Sleeping and pausing

An empty server pauses its worlds after `pause-when-empty-seconds`. The web map stays online, and
drawing goes on. Blocks changed by the console during the pause show when the next player joins, or
with `/soulmap update`. Whether the server may go to sleep completely, and the map with it, is up
to `keep-server-awake`; a running render always finishes first.
