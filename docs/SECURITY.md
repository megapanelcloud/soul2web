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
  have none).
- **Who has them.** Both of Soul2Web's permissions, and those of most plugins, are the operators'
  by default, **also of level 1**: such a user can change the settings of every plugin. With
  `soul2web.admin` the list of sessions shows everybody's **IP address and browser**.
- **Logins are not silent.** A player hears in the game of every browser that signs in with their
  link, `/web` or editor, with a button that ends it: at once, or as soon as they are in the game
  and may use the web interface. The server log names every login (who, from where, which
  browser) and every saved setting (who, which plugin, which settings, **never the values**).
- **What stays open ends with the login.** When a session ends (disconnect, logout, a new editor,
  expiry), its WebSockets, event streams, uploads and downloads are cut off at once, also when the
  client does not read or messages still wait for the plugin: the connection of a download is
  closed within a second. On the Minecraft port the server may hold the TCP connection of a client
  that does not read for about 28 seconds longer, with only what was already sent off. A
  permission taken away or a ban stops what the browser sends at once, as each message, piece and
  save is checked again when it is the plugin's turn; what only flows to the browser ends within
  5 seconds. What was already on its way to the browser may still arrive.
- **Requests from other sites** cannot change anything: `POST`, `PUT`, `PATCH`, `DELETE` and
  WebSocket upgrades need an `Origin` that is this server's own.
- **A form is not enough.** A `POST` under `/api/` is only taken with
  `Content-Type: application/json` and answered with `415` otherwise. All plugin pages share the
  origin, and an HTML form, for example one that player text slipped into a page, can send a body
  that reads as JSON without any script. A plugin's own routes have to check this themselves
  ([CONNECT.md](CONNECT.md#changing-things)).
- **Settings** are checked against the form the plugin describes at that moment. Secrets are never
  sent to the browser. All texts are put into the page as text, never as HTML.

## Editor links

A plugin's command such as `/shop editor` hands out a link whose login opens that plugin only.

- **Only through the command.** Settings are reached with a login and nothing else: no public path
  and no address of a plugin's own leads to them, and a login comes from a one-time link that
  only the game or the console hands out.
- The link is used up by the first browser that opens it, lapses after `link-minutes`, and works
  below `/editor/<plugin>/` only. The player hears of the opening and can disconnect it: at once,
  or, when they are not in the game or lack `soul2web.use` then, as soon as both are right again.
- The login is a session like any other (`HttpOnly`, `SameSite=Strict`, rights checked with every
  request) in a cookie of its own, limited to that path. The server takes it for that plugin only:
  its settings, pages, routes, uploads and live connections, and who is connected. Everything else
  is refused, and `/web` logins neither grow nor vanish by it.
- A new editor of the same user and plugin ends the earlier link and login.
- **The console's link** goes to who ran the command in the console or over RCON, and into the
  server log. A player can't get it: commands run "as" somebody stay the player's, command blocks
  and entities get none. A scheduled function of a data pack (`/schedule`, the `tick` tag) runs as
  the console, also when a command block scheduled it: an editor command in one puts the link into
  the log, where no player sees it, and ends the console's earlier editor. Whoever can make the
  server run console commands, such as a plugin that runs them for players, can open it, as with
  everything the console can do.
- The plugin asks for the link. A native plugin could ask for its own at any time; it gains
  nothing by it, as it has its data anyway.
- The limit is on the login, not on the browser: scripts of installed plugins' pages share one
  origin (see [Plugins](#plugins)).

## Addresses of plugins' own

A plugin may have Soul2Web listen on a further port for its web app (the demo's status page, for
example). The owner sees it in the log and on the overview, and can move or close it
(`plugins.own-addresses`, `[address.<plugin>]`).

- **Public.** Nobody logs in there, and none of Soul2Web is served there: no interface, no
  `/api`, no `/web/` link. A request names no user. What the plugin offers on the paths it
  releases is open to everybody who reaches the port, and `bind` is the plugin's choice unless the
  owner sets it.
- **Only reads** unless the plugin declares `interactive`: other methods and WebSockets get `405`.
  Upload prefixes are closed there, for every method, unless the address is `interactive` and the
  plugin names them for it.
- **Stricter rules count at once.** When a plugin takes `interactive` back or changes `only`, the
  live connections of the address end, and nothing more of an old WebSocket reaches the plugin.
- **The session stays out.** Soul2Web's cookie is removed before a request reaches the plugin, and
  a plugin's `Set-Cookie` cannot name it.
- **No actions for a logged-in user.** Cookies do not separate ports, so a browser sends the
  session cookie to Soul2Web also from a page of another port of the same host name. Soul2Web
  refuses changes and WebSockets whose `Origin` is not its own, and another origin cannot read
  its answers.
- **What remains of the shared host name:** the page of an app cannot read or replace the
  `HttpOnly` session cookie, but it can add a cookie of the same name for a narrower path, which
  breaks the login or puts the browser into another session. An app that runs untrusted scripts
  is safer under its own host name.
- **One origin behind a proxy.** If a proxy serves the app and Soul2Web under the same scheme, host
  and port, the app's pages can act as whoever is logged in. Soul2Web warns when it sees that in
  the two `public-url`s; give the app its own host name or port. It can only see it when it knows
  both: `web.public-url` and the app's, from the plugin or `[address.<plugin>] public-url`. **If
  an app shares host and port with Soul2Web, enter both**, or there is neither the warning nor the
  minimum policy below.
- **No policy is added.** Soul2Web sets `X-Content-Type-Options` only; a plugin's pages there get no
  `Content-Security-Policy` unless the plugin sends one. The exception is an app that shares
  Soul2Web's origin and whose `public-url` Soul2Web knows ("One origin behind a proxy" above):
  it is held to the minimum policy of the pages below `/p/`.
- **Room for requests.** A quarter of an address's connections is never taken by live ones, so
  viewers cannot lock everybody else out.
- **Its own limits** ([defaults](CONNECT.md#limits-of-the-address)). The addresses are served by
  threads of their own, so a crowd or an attack on one does not stall the settings. The limits per
  address leave out this machine and local networks unless `limit-local` is set: **behind a local
  proxy, list it in `web.trusted-proxies`**, or all visitors count as that local address.

## Served folders

A plugin can name folders that Soul2Web reads itself, with the server's rights. That gives a
native plugin nothing new. Sandboxed plugins cannot: they would get files the sandbox denies
them. Below a folder, names starting with `.`, `..`, `\`, `:` and links that lead outside the
folder are refused; the opened file itself is checked (on Linux), so a link that changes meanwhile
does not help. A folder inside which other people can write is served with whatever they put there.

## Players who left the game

A permission plugin may only know players who are online (soulshale-perms does not answer for
others). Soul2Web therefore notes, when a player leaves, which permissions they have. While they
are away only those count, and only for `login.away-minutes` (60; `0`: not at all). After that,
sessions, open live connections and unused links rest until the player is in the game again and
is asked anew. A permission that is not known counts as "no", also for operators. A ban, `/deop`
and `/web logout <player>` take effect at once.

The server's own reasons to turn a player away count too: with the whitelist on, a player who is
not on it, and a banned address, namely the one the player last played from, have no access after
leaving. Where all players arrive with one address (a tunnel, a proxy without forwarding), a ban
of it shuts out all of them, as the server does. Who is still in the game stays in it, and keeps
access.

**What remains:** if a permission plugin takes a right away while the player is offline, or only
**another plugin** knows of a ban (one that keeps its own list and turns players away as they
join), the web interface still grants access for up to `login.away-minutes`. Use
`/web logout <player>` to end that player's sessions at once, or set `login.away-minutes = 0`.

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
| Many links and sessions | 3 open `/web` links and 8 sessions per user, one editor per user and plugin, 512 sessions in all |
| Files read at once | 32 for the folders of Soul2Web's port, 32 for each own address |
| Packed files for clients without gzip | Unpacked 64 KiB at a time as the client takes them, two pieces at once for all, at most 64 MiB a file |
| Kept live events | 3 MiB per channel, 8 MiB and 1,024 events per plugin |
| Path tricks | `.`, `..`, empty parts, `\`, encoded `/` and control characters are refused |

## Plugins

- A plugin can offer only its own `<id>:web`, and its functions answer Soul2Web only.
- **Pages of all plugins share one origin with the settings** (below `/p/`). A plugin's script can call Soul2Web's
  interface as the logged-in user. Treat a plugin with pages like the server itself. Native plugins
  have that power anyway.
- **A minimum `Content-Security-Policy`** holds for every page and file below `/p/`, as a second
  policy next to the plugin's own, so that a plugin can tighten it but not loosen it:
  `script-src 'self' 'wasm-unsafe-eval'; worker-src 'self' blob:; object-src 'none';
  base-uri 'self'; form-action 'self'; frame-ancestors 'self'`. So no inline script, no `eval()`
  and no script from another server, also where player text slips into a page as HTML. `'self'`
  means **every** script file served from this address, not only those of the plugin whose page
  it is, and the policy does not limit what such a file does. The server's owner can free single
  plugins with `plugins.own-policy`.
- **Sandboxed (WebAssembly) plugins** get settings forms only, and the overview and the form say
  that they are sandboxed. They serve pages and routes only
  and get an address of their own only when the owner lists them in `plugins.trusted`; served
  folders are never theirs.
- A plugin cannot set `Service-Worker-Allowed`, `Clear-Site-Data`, `Strict-Transport-Security` or
  `Access-Control-Allow-Credentials`, nor Soul2Web's cookie, and its cookies stay below its own
  path. It may set its own `Content-Security-Policy` (above the minimum); without one it gets a
  strict default.
- A plugin that hangs keeps its own calls only (at most 4 to 32 at once). Every plugin has two
  threads of its own and shares 128 more, so several hanging plugins leave the others answering,
  and the game does not wait. The overview waits one second for a plugin that does not say what
  it offers.
- A plugin's failures are logged at most once in ten seconds, so requests cannot fill the log.

## What Soul2Web does not do

- **No TLS.** Without a proxy the traffic is readable and changeable on the way.
- No protection against somebody with access to the server's files or console: the console's login
  link is written to the server log.
- Own addresses have no login; a plugin that needs one keeps its pages below `/p/<id>/`.
- The limits per address do not stop an attack from many addresses. Behind a trusted proxy the
  connection limit per address is the proxy's job.
- What a plugin's public or logged-in routes do is the plugin's responsibility.
