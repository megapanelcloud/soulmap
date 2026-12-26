# Commands

`/soulmap`, short `/smap`. Everybody sees only what they may use. `<map>` is a map's id, the name
of its file in `maps/`; the tab key completes it.

| Command | What it does | Permission |
|---|---|---|
| `/soulmap help` | Lists the subcommands (`/soulmap` alone does the same) | `soulmap.use` |
| `/soulmap link` | A link that opens the map at your position | `soulmap.use` |
| `/soulmap maps` | Lists the maps with links | `soulmap.use` |
| `/soulmap hide` | Hides you from the map; stays over restarts | `soulmap.hide` |
| `/soulmap show` | Shows you again | `soulmap.hide` |
| `/soulmap hide\|show <player>` | The same for somebody else who is online | `soulmap.hide.others` |
| `/soulmap status` | What is drawn, how far it is, how long it takes; web server and viewers | `soulmap.admin.status` |
| `/soulmap update [<map>\|here <radius>]` | Looks for changes on all maps, one map, or within a radius (1 to 10000 blocks) around you. Only what changed is drawn | `soulmap.admin.update` |
| `/soulmap force-update [<map>\|here <radius>]` | The same, but draws everything again even without changes | `soulmap.admin.update` |
| `/soulmap freeze <map>` | The map gets no updates; it stays online. Changes are remembered | `soulmap.admin.freeze` |
| `/soulmap unfreeze <map>` | It gets updates again, beginning with the remembered ones | `soulmap.admin.freeze` |
| `/soulmap stop` | Stops all drawing, also over restarts; the web app stays online | `soulmap.admin.render` |
| `/soulmap start` | Continues drawing | `soulmap.admin.render` |
| `/soulmap purge <map>` | Deletes the tiles of a map and draws it again. The map's file stays | `soulmap.admin.purge` |
| `/soulmap reload` | Reads `config.toml`, `maps/` and `packs/` again, restarts the render threads and tells Soul2Web the new web settings. With a mistake in a file everything goes on as before, and the answer names the mistake | `soulmap.admin.reload` |
| `/soulmap debug` | The tile you stand on, with its file and size | `soulmap.admin.debug` |

The console may use all of them except those that need a position (`here`, `debug`) or a player
(`hide`, `show` without a name).

AI agents reach a part of this through SoulMCP, see [AI agents](agents.md).

## You normally need none of them

Maps are drawn on their own: everything once after the installation, then what changes. Placed and
broken blocks show after `render.update-cooldown-seconds`; everything else (explosions, growth,
water, new chunks) with the next autosave.
