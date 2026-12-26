# AI agents

With [SoulMCP](https://github.com/hthoene/SoulMCP) installed, an AI agent can look after the map
for you: ask how far it is drawn, have a changed place drawn again or take a player off the map.
Without SoulMCP nothing changes, and SoulMap needs no setting for it. SoulMCP itself needs
Soulshale `0.1.0-beta.39` or newer, as SoulMap does.

SoulMap offers its functions as `soulmap:tools`, after
[SoulKit's agreement](https://github.com/hthoene/SoulKit/blob/main/docs/tools.md), so other
plugins can call them too.

## Functions

| Function | Class | What it does | Input |
|---|---|---|---|
| `status` | read | Whether the map runs, its public address, what is being drawn, viewers, and each map with its world and progress | `from`, `limit` |
| `markers` | read | The fixed markers from the files of a world's maps | `world`, `map`, `from`, `limit` |
| `render.update` | change | Draws what changed on a world's maps, like `/soulmap update`; with `x`, `z`, `radius` only around that place | `world`, `map`, `x`, `z`, `radius` |
| `render.redraw` | danger | Draws again, also what has not changed, like `/soulmap force-update` | `world`, `map`, `x`, `z`, `radius` |
| `map.freeze` | change | Stops (`frozen: true`) or continues the updates of a world's maps, like `/soulmap freeze` and `unfreeze` | `world`, `map`, `frozen` |
| `player.hide` | change | Takes a player off the map, like `/soulmap hide <player>` | `player` |
| `player.show` | danger | Ends that, like `/soulmap show <player>` | `player` |

SoulMCP names them `soulmap_status`, `soulmap_render_update` and so on. It asks a person before it
runs a function of the class `danger`.

- `world` is a world's id, such as `minecraft:overworld`. Keys of SoulMCP that are limited to some
  worlds are held to it. `map` is a map's id from `status`; without it all maps of the world are
  meant.
- `radius` is at most 2000 blocks. A map can be asked to update or redraw once a minute.
- `player.hide` and `player.show` take the name of any player the server knows, online or not. The
  answer is the same either way, so it does not tell who is online or vanished.
- Lists hold at most 50 entries and are cut earlier when they grow large; `next` in the answer says
  where to go on. Names and labels are cut to 64 letters.

## Who may use them

What a key of SoulMCP may do is set in SoulMCP, not by SoulMap's permissions. A plugin in a
sandbox needs the owner's approval to call any of them.

`/soulmap stop`, `start`, `purge` and `reload` are not offered: stopping and starting have no
world to hold a key to, and `map.freeze` does the same per map. No function tells where players
are.

## Log

Every change is written to the server log with the plugin that called, the agent it names and
what was sent, for example:

```
soulmcp (agent helper) used map.freeze: world=minecraft:overworld frozen=true (before: frozen: overworld=false)
```
