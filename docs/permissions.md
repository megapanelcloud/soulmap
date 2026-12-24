# Permissions

SoulMap registers these nodes when it loads. Without a permissions plugin the *default* column
decides; with one (for example `soulshale-perms`) the plugin decides and the default counts for
nodes it says nothing about.

| Node | Default | Allows |
|---|---|---|
| `soulmap.use` | everybody | `/soulmap`, `/soulmap help`, `link` and `maps` |
| `soulmap.hide` | everybody | `/soulmap hide` and `show` for oneself |
| `soulmap.hide.others` | operators | `/soulmap hide <player>` and `show <player>` |
| `soulmap.hidden` | nobody | Not a right but a mark: whoever has it is never on the map, whatever `show` says |
| `soulmap.admin.status` | operators | `/soulmap status` with progress, threads and errors |
| `soulmap.admin.update` | operators | `/soulmap update` and `force-update` |
| `soulmap.admin.freeze` | operators | `/soulmap freeze` and `unfreeze` (one map) |
| `soulmap.admin.render` | operators | `/soulmap stop` and `start` (all drawing) |
| `soulmap.admin.purge` | operators | `/soulmap purge`: deletes a map's tiles and draws it again |
| `soulmap.admin.reload` | operators | `/soulmap reload` |
| `soulmap.admin.debug` | operators | `/soulmap debug` |

The console may do everything. A player only sees the subcommands they may use, in the tab
completion as well as in `/soulmap help`.

## Typical setups

With [soulshale-perms](https://github.com/MobilGame06/soulshale-perms) (LuckPerms syntax):

- **Moderators may look but not touch:** give the group `soulmap.admin.status`.
- **Map team:** give `soulmap.admin.*`.
- **Nobody may hide:** set `soulmap.hide` to `false` for the group `default`.
- **Team members never show up:** give the team `soulmap.hidden`. Operators do *not* have this
  node on their own; a wildcard such as `soulmap.*` or `*` includes it, so exclude it there with
  `soulmap.hidden` = `false` if your team should stay visible.

## Who can see the web map

The nodes are about the game. The web page itself has no login: whoever reaches the address sees
the maps and the visible players. [Reverse proxy](reverse-proxy.md) shows how to put a password in
front of it.
