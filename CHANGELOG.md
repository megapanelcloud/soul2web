# Changelog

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
