# Security

Soul2Web changes server settings from a browser. This says what somebody outside can reach and
what protects it.

## Who can reach it

By default only the server's machine (`127.0.0.1`). Everything below assumes it was opened, with a
proxy, `bind` or `game-port`.

## Without a login

| Reachable | What it does | Protection |
|---|---|---|
| `GET /`, `/ui/*`, `/favicon.ico` | The interface's own files, built into the plugin | No user data; `Content-Security-Policy` allows its own files only, no framing |
| `POST /api/login` | Trades a link's token for a session | 256-bit random token, works once, expires (5 minutes); own-origin check; 1 attempt per second and address |
| `/api/*` else | Nothing: `401` | |
| `/p/<plugin>/…` | `401`, or a redirect to the login page: the same for every name, so it does not say which plugins are installed | |
| Public paths a plugin declares | Whatever that plugin does there | The limits below; no user is named. **The plugin is responsible** |

## With a login

- A session is a 256-bit random value in a cookie: `HttpOnly`, `SameSite=Strict`, `Secure` behind
  HTTPS. It ends after 12 hours without use, after 7 days, with `/web logout`, or in the list of
  sessions. It is never passed to plugins and never logged.
- **Rights are checked with every request** (`soul2web.use` and the plugin's node; banned players
  have none). Open live connections are checked every 5 seconds.
- **Requests from other sites** cannot change anything: `POST`, `PUT`, `PATCH`, `DELETE` and
  WebSocket upgrades need an `Origin` that is this server's own.
- **Settings** are checked against the form the plugin describes at that moment. Secrets are never
  sent to the browser. All texts are put into the page as text, never as HTML.

## Players who left the game

A permission plugin may only know players who are online (soulshale-perms does not answer for
others). Soul2Web therefore notes, when a player leaves, which permissions they have. While they
are away only those count, and only for `login.away-minutes` (60; `0`: not at all). After that,
sessions, open live connections and unused links rest until the player is in the game again and
is asked anew. A permission that is not known counts as "no", also for operators. A ban, `/deop`
and `/web logout <player>` take effect at once.

**What remains:** if a permission plugin takes a right away while the player is offline, the web
interface still grants it for up to `login.away-minutes`. Use `/web logout <player>` to end that
player's sessions at once, or set `login.away-minutes = 0`.

A plugin that checks finer rights with `User::has_permission` gets "no" for a player who is away.

**Offline mode.** On a server with `online-mode = false` anybody can join with any name. Who
joins with an operator's name also gets the web interface with that operator's rights.

## Limits

| Against | Limit |
|---|---|
| Many connections | 256 in all, 32 per address (IPv6: per /64 network) |
| Many requests | 100 per second and address (IPv6: per /64), bursts of 400 |
| Slow or huge request heads | 15 seconds; 64 headers; about 32 KiB (anything from 64 KiB is refused) |
| Slow uploads | 30 seconds between pieces, one hour in all |
| Readers that stop | A blocked connection is closed after 60 seconds; live messages stop at 4 MiB |
| Silent WebSockets | Closed after 45 seconds without a pong |
| Large bodies | 1 MiB unless the plugin takes more; never above `max-upload-mb` |
| Large JSON | 1 MiB |
| Many links and sessions | 3 open links and 8 sessions per user, 512 sessions in all |
| Path tricks | `.`, `..`, empty parts, `\`, encoded `/` and control characters are refused |

## Plugins

- A plugin can offer only its own `<id>:web`, and its functions answer Soul2Web only.
- **Pages of all plugins share one origin with the settings.** A plugin's script can call Soul2Web's
  interface as the logged-in user. Treat a plugin with pages like the server itself. Native plugins
  have that power anyway.
- **Sandboxed (WebAssembly) plugins** get settings forms only. They serve pages and routes only
  when the owner lists them in `plugins.trusted`.
- A plugin cannot set `Service-Worker-Allowed`, `Clear-Site-Data`, `Strict-Transport-Security` or
  `Access-Control-Allow-Credentials`, nor Soul2Web's cookie, and its cookies stay below its own
  path. It may set its own `Content-Security-Policy`; without one it gets a strict default.
- A plugin that hangs keeps its own calls only (at most 4 to 32 at once). Every plugin has two
  threads of its own and shares 128 more, so several hanging plugins leave the others answering,
  and the game does not wait. The overview waits one second for a plugin that does not say what
  it offers.
- A plugin's failures are logged at most once in ten seconds, so requests cannot fill the log.

## What Soul2Web does not do

- **No TLS.** Without a proxy the traffic is readable and changeable on the way.
- No protection against somebody with access to the server's files or console: the console's login
  link is written to the server log.
- The limits per address do not stop an attack from many addresses. Behind a trusted proxy the
  connection limit per address is the proxy's job.
- What a plugin's public or logged-in routes do is the plugin's responsibility.
