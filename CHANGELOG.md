# Changelog

## 0.2.1

- A player is told when a browser signs in with their `/web` link, with a button that ends their
  sessions. The server log names every login, and who changed which settings of which plugin,
  never the values.
- Pages below `/p/` are held to a minimum `Content-Security-Policy` that a plugin cannot loosen:
  only script files served from this address run, no inline script. The server's owner can free
  a plugin (`plugins.own-policy`).
- Changes through Soul2Web's API (`/api/`) are only taken as `application/json`: an HTML form,
  for example one that player text slipped into a plugin's page, can no longer change settings
  or end sessions.
- After a player left the game, their web access also ends when the whitelist is on without them
  or their address is banned.
- Warnings in the log for a proxy that is missing in `web.trusted-proxies`, and for an HTTPS
  `public-url` while the web interface also answers without it.
- Settings forms of sandboxed (WebAssembly) plugins are marked as such.
- Fixed: a download whose client does not read is closed with its login, not up to a minute
  later.

## 0.2.0

Soul2Web is now a framework for whole web apps.

- **An address of its own** for a plugin's web app: an own port where the app lies at `/`, public,
  read-only unless the plugin says otherwise, with its own limits and a page for when it is busy.
  The plugin can ask where it listens and how many connections it holds.
  The server's owner can move or close it (`plugins.own-addresses`, `[address.<plugin>]`).
- **Editor commands:** a plugin can offer `/<plugin> editor`, for players and the console. The
  link works once and logs in to that plugin only; a new one ends the old one, the player is told
  when a browser opens it, and `/web disconnect <plugin>` ends it. The crate: `send_editor`.
- A player who was away or lacked the permission when their editor was opened is told as soon as
  they can be. A form without fields still shows its explanation.
- A browser that finds no page is shown a short one in the look of the web interface, in English
  or German, light or dark.
- The crate says clearly when a live event is larger than the 1 MiB a call holds.
- Fixed: WebSockets, event streams, uploads and downloads end as soon as their login or editor
  does, also when the client does not read; nothing that still waited reaches the plugin, also not
  a settings save whose body arrives late. A running upload stops (`Aborted`) when its address takes
  no uploads any more; a moved `public-url` that lands on Soul2Web's origin is warned about; a broken
  `.gz` file is logged at most once in ten seconds.
- A plugin whose own config switches its web interface off no longer warns about a missing
  Soul2Web (`Web::wanted`, `set_wanted`).
- **Served folders:** files Soul2Web sends itself, with `ETag`/`304`, packed `.gz` files and
  `204` for missing ones, without a call into the plugin.
- **Kept live events** (`retain_event`) give new viewers the current state (3 MiB per channel,
  8 MiB per plugin; send it again after Soul2Web restarted), and `count` says how many are
  watching. Each plugin's connections are kept apart, so many viewers of one do not hold
  up another.
- The crate: `Web::address`, `Web::folders`, `Request::base` and `own_address`, `own_address()`,
  `live_connections()`.
- Fixed: a plugin's `Set-Cookie` without a name is dropped, as a browser could read its value as
  the name of Soul2Web's cookie.
- A plugin whose description keeps failing is asked, and logged, less and less often.
- Fixed: a large answer that was thrown away before anybody read it now always ends with `closed`,
  so the plugin does not keep the stream.
- A server without a fitting Soul2Web is told so: a plugin built with the new crate logs once
  that its web interface is off (missing, switched off or too old), and `send_link` tells the
  player.
- A new look for the web interface, the demo page and `plugin.css`: grouped settings with
  switches, light and dark, sheets on phones, larger touch targets and a question before changes
  are thrown away or you log out. `plugin.css` has new classes and variables for
  plugin pages; the old ones keep working.
- New settings in `config.toml`; an existing file keeps working. Plugins built against 0.1.x keep
  working. The new functions need a plugin built against the tag `v0.2.0`.

## 0.1.1

- An upload no longer stays unfinished when its handler takes longer than
  `call-timeout-seconds`, when the browser disconnects meanwhile, or when all calls of the plugin
  are busy: the plugin gets `Piece::Last` or `Piece::Aborted`, the latter possibly much later.
  Part of the fix is in the `soul2web-api` crate: connected plugins have to be rebuilt with the
  tag `v0.1.1`.
- Not every end can be told: nothing comes when Soul2Web or the server stops or reloads, and
  nothing from a plugin whose calls never return. Remove leftover part files when your plugin
  starts.
- Taking operator from a player who is away shows the normal login page, no longer the hint that
  the access rests. That hint appears only after `login.away-minutes`.

## 0.1.0

First version.

- One web interface for all plugins: an overview, settings pages with search, sessions, light and
  dark, phone and desktop, English and German.
- Login with a one-time link from `/web`; permissions are checked with every request. After a
  player left the game, their access goes on with the permissions they had for
  `login.away-minutes` (60).
- The `soul2web-api` crate and a documented protocol: settings forms, own pages and files, routes,
  streamed uploads and downloads, `Range`, server-sent events, WebSockets, public paths.
- An own port (local by default), optionally the Minecraft port, or behind a reverse proxy with
  HTTPS and below a sub-path.
- Placeholders `%soul2web_url%`, `%soul2web_plugins%` and `%soul2web_sessions%`.
- An example plugin that uses all of it.
