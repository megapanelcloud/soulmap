# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com), versions follow
[SemVer](https://semver.org).

## 0.5.0

### Added

- AI agents can help with the map through [SoulMCP](https://github.com/hthoene/SoulMCP): state and
  progress, markers, rendering, freezing maps and hiding players. Without SoulMCP nothing changes.
  See [AI agents](docs/agents.md).

### Fixed

- A change of the saved state that arrives while the plugin is being stopped or reloaded is refused
  instead of being lost.

## 0.4.0

**The web map needs [Soul2Web `0.2.0`](https://github.com/megapanelcloud/soul2web/releases/tag/v0.2.0) or newer.**
Put it into `plugins/` with this version; see [updating](README.md#updating-from-030). Without it
SoulMap runs on and draws the maps, only the map in the browser is off. Soulshale
`0.1.0-beta.39` or newer is needed, as before. With very many markers (above about 1 MiB for one
map), reload map pages that are open once after updating from 0.3.0.

### Changed

- The map is served by Soul2Web, the one web server for all plugins, instead of a web server inside
  SoulMap. Address, port, links, settings, live data and request limits stay as they are.
- Soul2Web keeps a quarter of `max-connections` free of live updates, so that open maps cannot lock
  everybody else out.
- The server's owner can move or close the map's address in Soul2Web's config.
- Without Soul2Web the console, `/soulmap status`, `/soulmap link` and `/soulmap maps` say what to
  install; players without `soulmap.admin.status` are sent to an admin. With
  `web-server.enabled = false` nothing is said about Soul2Web.
- Links inside a map's `tiles` folder that lead out of it are no longer followed. A `tiles` folder
  that is itself a link still works.
- Markers of a map above about 1 MiB are not sent over the live connection. Open pages load them
  over HTTP a few seconds after a change.

## 0.3.0

**Needs Soulshale `0.1.0-beta.39` or newer.** Older servers cannot run this version.

### Changed

- With `hide-vanished`, a player hidden from any online player is left off the map, not only one
  hidden from everybody by default. This also covers the player list and the placeholders. They stay
  off until a player who could not see them sees them again, or they rejoin.
- Somebody who has just joined appears on the map one update later.
- When the server cannot be asked about the players, the map shows none instead of old positions.

### Added

- `players.ignore-player-hiders` (off): does not ask players who see none of the others, such as
  somebody using a "hide players" item.

### Fixed

- The status could say "idle" while the region files of a world were still being compared.

## 0.2.2

### Changed

- The web map looks cleaner: one accent colour, rounded groups, a readable loading hint, a tidier
  info page (its tables no longer overlap on phones) and better German texts.
- Chat answers start with the plugin's name and use the same colours everywhere. The commands of
  the help can be clicked, and the link to the map is underlined.

### Added

- The web map says when it lost the connection or is too busy (`429`) and goes on by itself; its
  own page does the same instead of claiming that WebGL is missing.
- "Players" in the menu (phones had no button for the list), and texts for an empty list and an
  empty search.
- The buttons of the web map work with Tab, Enter and Space; Escape closes the menu.

### Fixed

- A click on `hide|show <player>` in the help typed a command that does not exist.
- An update no longer draws all maps again when nothing about the drawing changed.

## 0.2.1

### Changed

- A world that is loaded or unloaded only adds or takes out its own map. Textures, web server,
  open connections and the other maps stay; before, everything started again.
- The setting `accept-download`, the README and the documentation say clearly that turning it on
  also puts the map online, without a login, and that only the download depends on it.
- README and documentation warn that vanish plugins which hide a player from single viewers do not
  hide them on the map.

### Added

- Limits of requests per second, for everybody (`max-requests-per-second`) and for one address of
  the internet (`max-requests-per-second-per-address`); more get `429 Too Many Requests`.
- `NOTICE.md` names Kevin Chapelier (PRWM, MIT) and the other code of others inside the web app,
  with their license texts.

## 0.2.0

The first public release, for Soulshale 0.1.0-beta.37 (Minecraft 26.4.1).

- 3D tiles and three levels of far view of every world, drawn on own threads and kept up to date
- BlueMap's web app with perspective, flat and free flight view, built in with a web server
- Live players with skins, markers of five kinds, spawn markers
- Resource packs, render masks, cave removal, several maps per world
- `/soulmap` with 11 permission nodes, 24 placeholders, texts in English and German
