# deadTorrent

A desktop BitTorrent client built with Rust, Tauri 2, librqbit, React, TypeScript, Vite, Tailwind CSS, and Zustand.

Download the x64 Windows installer from the [Windows release](https://github.com/deadcodeXO/deadTorrent/releases/latest).

## Features

- Add local `.torrent` files and magnet links.
- Pause, resume, forget, or remove torrents and their downloaded data.
- Inspect transfer progress, speeds, size, state, and connected peer addresses.
- View the selected torrent's known peer addresses on a theme-aware map, with offline city-level IP estimates and separate known/connected counts.
- Selectively choose torrent files through the engine IPC API.
- Search and filter the queue; organize torrents with local tags.
- Live queue and session snapshots delivered as Tauri events.
- Session statistics, speed history, download/upload rate limits, listen port, per-torrent peer cap, DHT, local peer discovery, UPnP port mapping, tracker communication, IPv4-only networking, start-new-torrents-paused, region/country blocking, custom IPv4/IPv6 CIDR blocks, and download location controls.
- Runtime themes: GitHub Dark, Nord, Dracula, Catppuccin Mocha, Gruvbox Dark, One Dark, Tokyo Night, and Solarized Dark.
- Settings are written to the operating system's app config directory. librqbit session persistence and fast resume are enabled under the app data directory.

## Requirements

- Node.js 20 or newer and npm.
- Rust stable with the platform's Tauri prerequisites. See the [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/).

## Run in development

```powershell
npm install
npm run tauri dev
```

`npm run dev` starts the browser frontend at `http://localhost:1420`; `npm run tauri dev` also launches the native desktop window and Rust commands.

To build a single-file portable Windows EXE:

```powershell
npm run bundle:portable
```

The command compiles the desktop client, then builds a self-extracting EXE that launches without installing deadTorrent. At first launch it checks for WebView2 and downloads/installs the runtime if needed, while showing a startup progress window.

## Project layout

```text
src/                 React UI, theme variables, Zustand state
src-tauri/src/       Tauri commands and managed librqbit Session + Api
src-tauri/capabilities/ Tauri v2 window permissions
```

## Notes

- For a browser-only Vite preview, the layout and theme system render, but torrent commands require the Tauri desktop runtime.
- Peer locations are resolved locally using the bundled DB-IP City Lite MMDB database. Peer IP addresses are not sent to a geolocation API. City names and coordinates are estimates of the IP network location, not the peer device's exact physical location; VPNs, mobile carriers, corporate gateways, and stale allocations can place a marker far from the device. The 2026-11 City Lite archive is about 60 MB compressed and is unpacked once into the app data directory. The map's OpenStreetMap tiles still need an internet connection.
- DB-IP City Lite and country-range data are redistributed under CC BY 4.0. Attribution is shown in the map panel; see `src-tauri/resources/THIRD_PARTY_NOTICES.txt` for dataset and metadata credits.
- Region blocking supports continents, ISO alpha-2 country codes, and custom CIDR ranges. librqbit applies the generated local blocklist to inbound and outbound peer connections. Rule changes take effect after restarting the app.
- Map tiles are served by OpenStreetMap and display the required attribution. Normal interactive map use is subject to the [OpenStreetMap tile usage policy](https://operations.osmfoundation.org/policies/tiles/).
- librqbit does not expose queue reordering in its public API. Up/Down rearranges the visible matrix locally, and the Sort control chooses the display order.
- The file picker provides the selected path; the frontend reads the `.torrent` file into bytes before passing it through the typed Tauri command.

## Portable Windows app

The `bundle:portable` target creates `artifacts/deadTorrent-0.15.0-portable.exe`. It uses Windows IExpress for the single-file self-extracting launcher. The app and startup splash run from a temporary extraction folder; WebView2 is installed per-user only when it is missing. The first run needs internet access for that dependency. Application settings and session data stay in the normal Windows app-data locations.
