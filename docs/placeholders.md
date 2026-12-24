# Placeholders

SoulMap offers its values under the namespace `soulmap` in Soulshale's own placeholder
service. Every plugin that fills in placeholders through the server (scoreboards, tab lists, chat,
holograms, ...) can use them; [soulshale-placeholders](https://github.com/MobilGame06/soulshale-placeholders)
is not required, but adds `/papi parse` to try them out, `{…}` in braces and nesting:

```
/papi parse me Map: %soulmap_status% (%soulmap_progress% %)
```

## About all maps

| Placeholder | Shows | Example |
|---|---|---|
| `%soulmap_url%` | The address of the web app (`web-server.public-url`) | `https://map.example.org` |
| `%soulmap_status%` | `rendering`, `idle`, `paused` (by an admin or the player limit), `starting` or `off` | `rendering` |
| `%soulmap_progress%` | How far the running full updates are, in percent; `100.0` when none runs | `42.5` |
| `%soulmap_eta%` | How long they still take; `-` when none runs or it is not known yet | `3m 20s` |
| `%soulmap_queue%` | Parts of the maps that wait to be drawn (128×128 blocks each) | `312` |
| `%soulmap_drawn%` | Tiles drawn since the server started | `4992` |
| `%soulmap_maps%` | The names of the maps | `Overworld, The Nether` |
| `%soulmap_map_count%` | How many maps there are | `3` |
| `%soulmap_players%` | Players who are visible on the map | `7` |
| `%soulmap_viewers%` | People who have a map open in their browser | `2` |
| `%soulmap_version%` | The version of the plugin | `0.1.2` |

## About a player

Without a player `link` is the address of the web app, `map` and `map_id` are empty, and `visible`
stays as it is written.

| Placeholder | Shows | Example |
|---|---|---|
| `%soulmap_link%` | A link to the player's position on the map; the address of the web app when their world has no map | `https://map.example.org/#overworld:12:64:-30:150:0:0.9:0:0:perspective` |
| `%soulmap_map%` | The name of the map of the player's world | `Overworld` |
| `%soulmap_map_id%` | Its id | `overworld` |
| `%soulmap_visible%` | Whether the player is on the map: `yes` or `no` | `yes` |

## About one map

`<map>` is the id of a map, the name of its file in `maps/`: `%soulmap_progress_the_nether%`.

| Placeholder | Shows | Example |
|---|---|---|
| `%soulmap_name_<map>%` | Its name | `The Nether` |
| `%soulmap_url_<map>%` | The address that opens it | `https://map.example.org/#the_nether` |
| `%soulmap_status_<map>%` | `rendering`, `idle` or `frozen` | `idle` |
| `%soulmap_progress_<map>%` | How far its full update is, in percent | `100.0` |
| `%soulmap_eta_<map>%` | How long that still takes, or `-` | `-` |
| `%soulmap_queue_<map>%` | Its parts that wait to be drawn | `0` |
| `%soulmap_drawn_<map>%` | Its tiles drawn since the server started | `1024` |
| `%soulmap_updated_<map>%` | How long ago a tile of it changed, or `-` | `1m 5s` |
| `%soulmap_players_<map>%` | Visible players in its world | `3` |

## Placeholders of other plugins on the map

It works the other way round too. SoulMap fills in placeholders in

- the names of players: `players.name-format`, e.g. `"%perms_prefix%{name}"`;
- labels, details and HTML of markers (`maps/<id>.toml`), again every
  `markers.update-interval-seconds`: `label = "Shop (%server_online% online)"`.

Colour codes are removed, and what a placeholder answers is escaped before it goes into HTML, so
a player's name can never add markup to the page.
