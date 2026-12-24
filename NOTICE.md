# Notices

SoulMap is a port of [BlueMap](https://github.com/BlueMap-Minecraft/BlueMap) and contains parts
of it. SoulMap is not made or endorsed by the BlueMap project.

| Part | Where | What was done |
|---|---|---|
| Web app | `webapp/`, built into `assets/web/` | Taken over; name, logo, colours and the face of players without a skin changed; player names are shown as text instead of HTML |
| Resource extensions (models of chests, signs, banners, ... and block settings) | `assets/extensions/` | Taken over unchanged |
| Renderer, tile formats (PRBM, far view), resource pack loading, settings | `src/` | Written anew in Rust after BlueMap's Java code, compatible with its web app |

BlueMap is under the MIT License:

```
The MIT License (MIT)

Copyright (c) Blue <https://www.bluecolored.de>
Copyright (c) contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

The web app contains the font Quicksand (SIL Open Font License 1.1) and the libraries three.js,
Vue, vue-i18n, Hammer.js and hocon-parser (all MIT); see `webapp/package-lock.json`.

Minecraft's models and textures are not part of SoulMap. With `accept-download = true` the plugin
downloads the client from Mojang on the server that runs it, under the
[Minecraft EULA](https://www.minecraft.net/eula). Minecraft is a trademark of Mojang Synergies AB;
SoulMap is not affiliated with Mojang or Microsoft.
