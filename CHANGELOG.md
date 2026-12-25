# Changelog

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
