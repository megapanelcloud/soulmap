# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com), versions follow
[SemVer](https://semver.org).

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
