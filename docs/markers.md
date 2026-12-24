# Markers

Markers are points, lines and areas on a map. They are in the map's file, `maps/<id>.toml`, in sets
that viewers can turn on and off. After a change run `/soulmap reload`.

```toml
[marker-sets.places]
label = "Places"

[marker-sets.places.markers.market]
type = "poi"
label = "Market"
position = [120.5, 70, -40.5]
detail = "<b>Market</b><br>Open every Friday. Online now: %server_online%"

[marker-sets.places.markers.railway]
type = "line"
label = "Railway"
line = [[0, 72, 0], [200, 72, 0], [200, 80, 150]]
line-color = "#d03030"
line-width = 4

[marker-sets.places.markers.city]
type = "extrude"
label = "City limits"
shape = [[-100, -100], [100, -100], [100, 100], [-100, 100]]
shape-min-y = 60
shape-max-y = 90
line-color = "#f2b90f"
fill-color = "#f2b90f40"
```

`places`, `market` and the like are ids: any name, once per set. A marker with a mistake is left out,
and the console says why.

## Sets

| Field | Default | Meaning |
|---|---|---|
| `label` | | Its name in the marker list |
| `toggleable` | `true` | Whether viewers can turn it off |
| `default-hidden` | `false` | Whether it is off at first |
| `sorting` | `0` | Lower numbers come first |
| `markers` | | Its markers |

## Types

| `type` | What it is | Needs |
|---|---|---|
| `poi` | A picture at a place, with text on a click | `position` |
| `html` | Your own HTML at a place | `position`, `html` |
| `line` | A line through the world | `line`, two points or more |
| `shape` | A flat area at one height | `shape`, three corners or more; `shape-y` |
| `extrude` | An area with walls | `shape`; `shape-min-y`, `shape-max-y` |

## Fields

| Field | For | Meaning |
|---|---|---|
| `label` | all | Its name; needed |
| `position` | all | `[x, y, z]`. Lines and areas use their middle when it is missing |
| `detail` | all | HTML shown on a click; the label when it is missing |
| `html` | `html` | The HTML at the place |
| `icon` | `poi` | Address of a picture; your own go to `web/`, e.g. `icon = "shop.png"` |
| `anchor` | `poi`, `html` | The pixel of the picture that lies on the place, `[x, y]` |
| `classes` | `poi`, `html` | CSS classes for your own styles |
| `line` | `line` | Its points, `[[x, y, z], ...]` |
| `shape` | `shape`, `extrude` | Its corners, `[[x, z], ...]` |
| `holes` | `shape`, `extrude` | Areas cut out of it, a list of shapes |
| `shape-y` | `shape` | Its height |
| `shape-min-y`, `shape-max-y` | `extrude` | Lower and upper end |
| `line-color`, `fill-color` | line and areas | `"#rrggbb"` or, with opacity, `"#rrggbbaa"` |
| `line-width` | line and areas | In pixels |
| `depth-test` | line and areas | Whether the land in front hides it |
| `link`, `new-tab` | line and areas | An address to open on a click, in a new tab or not |
| `min-distance`, `max-distance` | all | Shown only when the camera is within this distance, in blocks |
| `listed` | all | `false` leaves it out of the marker list |
| `sorting` | all | Lower numbers come first in the list |

## Placeholders

`label`, `detail` and `html` may use placeholders of every plugin, filled in every
`markers.update-interval-seconds` and without a player: `%server_online%` works,
`%player_name%` does not. Values are escaped, so a player cannot put HTML on your map through a
name. What you write into the file yourself is used as it is.

The spawn marker is made by SoulMap; `markers.spawn = false` in `config.toml` removes it.
