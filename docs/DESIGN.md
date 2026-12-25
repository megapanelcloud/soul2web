# Design

Soul2Web is one web server for all plugins of a Soulshale server. Plugins connect to it instead of
opening a port of their own, and get settings forms, pages, routes and live connections, with
login and permissions already solved.

## Parts

```mermaid
flowchart LR
    browser((Browser)) -- "HTTP, SSE, WebSocket" --> s2w
    subgraph server["Soulshale server"]
        s2w["Plugin soul2web<br/>web server, login, UI"]
        a["Your plugin<br/>+ crate soul2web-api"]
        b["Any other plugin<br/>(speaks the protocol)"]
        s2w -- "soulshale.interop: describe, settings, http, socket" --> a
        s2w -- "soulshale.interop" --> b
        a -- "send, count, close, link" --> s2w
    end
```

| Part | What it is |
|---|---|
| `soul2web` (this repository's root) | The plugin: web server, login, permissions, settings UI |
| `api/` (`soul2web-api`) | A small crate for Rust plugins: builder, request and response types, live pushes |
| `examples/demo` | A plugin that uses everything |
| [PROTOCOL.md](PROTOCOL.md) | The wire protocol, for plugins without the crate (WebAssembly, Java, C) |

## How a plugin connects

A plugin **offers** functions under `<its id>:web`, version `1.x`
([functions other plugins call](https://github.com/hthoene/soulshale/blob/dev/docs/plugins-calls.md)). There is no registration: Soul2Web
looks at what is offered when it starts and follows `PluginApiAdded` and `PluginApiRemoved`. So the
load order does not matter, a plugin can come, reload and go at any time, and a plugin runs
unchanged without Soul2Web (nobody calls its functions then; the log says once that
the web interface is off).

Why interop and not a Rust library or a native service table: it works for native, WebAssembly and
Java plugins, the server says who calls (no plugin can pretend to be Soul2Web), and the server
takes care of a plugin that disappears in the middle of a call.

**Versions.** The major version of the API is the protocol. Fields and functions are only added;
both sides ignore what they do not know and have a default for what is missing. A plugin built
against an older crate keeps working with a newer Soul2Web.

## Three levels

1. **Describe settings.** Fields with types, limits and texts. Soul2Web draws the form, checks the
   input and calls the plugin to save. The plugin ships no HTML.
2. **Own pages and files** under `/p/<id>/`.
3. **Full control** of everything under `/p/<id>/`: any method, headers, cookies, uploads, large
   and streamed answers, `Range`, server-sent events, WebSockets, pages without login.

Levels 2 and 3 are one protocol function (`http`); serving the files built into a plugin is
something the crate does.

## Web apps of their own

What a public web app needs beyond the three levels is part of the manifest, so any plugin in any
language can ask for it:

- **`address`:** Soul2Web binds the port, serves the plugin's paths at `/` and applies the
  address's own limits. A task looks twice a second at what the connected plugins want and opens,
  moves and closes listeners to match; a port that is taken is tried again. These addresses run on
  threads of their own (a quarter of the cores, 2 to 8).
- **`folders`:** `GET` and `HEAD` for files on disk are answered without a call, so thousands of
  tiles cost no lane and no thread of the plugin.
- **`retain`:** the latest event of each name is sent to newcomers, so a page shows the current
  state without asking the plugin.

**No login on own addresses** is deliberate. A second login surface would need its own cookie
rules on a port the plugin chooses, and everything that changes a server already has a place with
a login: below `/p/<id>/`. An own address is for what everybody may see; `interactive` is for
apps that decide themselves what a stranger may do.

## Threads: who waits for whom

The web server has its own threads (tokio). No server thread ever waits for the web.

- Soul2Web calls a plugin **from its own threads**, not as a task on a tick. A call costs
  microseconds and does not wait for the next tick. `call_later` was rejected: it runs the function
  as a task of the plugin, adds up to a tick (50 ms) per call and ends after 30 seconds.
- Every plugin has its own **lane**: at most 4 calls at a time (a plugin may ask for up to 32),
  and an answer must come within `call-timeout-seconds`. A call also needs a thread: each plugin
  has 2 of its own and shares 128 more with all others. A plugin that hangs fills only its lane;
  however many hang, the others keep their own threads.
- `describe` is asked in the background as soon as a plugin offers it. A failure is remembered for
  10 seconds, and nobody but the call itself waits more than a second for it in the overview or
  without a login.
- A serialized plugin (the default of the SDK) runs its web functions under its one lock, like its
  event handlers: while a web function runs, its handlers wait, and the world they run on with
  them. No web host can change that. A plugin whose web functions can take more than a few
  milliseconds should be a `ConcurrentPlugin`. Soul2Web logs calls that take longer than 250 ms,
  at most once in ten seconds per plugin.
- Stopping or reloading Soul2Web closes live connections with a goodbye and waits at most 1.5
  seconds for calls that still run.

## Large bodies, streams, live data

One call carries at most 1 MiB, so:

- **Upload:** the first call (`http`) has the head and the first piece; the plugin refuses early
  or asks for more; further pieces come with `body`. Soul2Web reads the next piece from the client
  only after the plugin took the last one (backpressure).
- **Download:** the answer names a stream; Soul2Web calls `read` for the next piece only when the
  client took the last one. Nothing is held in memory.
- **Live** (server-sent events, WebSocket, chunked answers): the answer of `http` names a channel.
  Soul2Web keeps the connection, sends heartbeats and forwards what the plugin passes to
  `soul2web.send`. A client that reads too slowly has at most 4 MiB waiting, then it is skipped or
  closed; `send` says how many were skipped. WebSocket messages of the client come to the plugin
  with `socket`, one after another per connection.

## Login and permissions

- No passwords. `/web` (permission `soul2web.use`, operators by default) makes a link that works
  once and for 5 minutes. A player gets it in their own chat only, the console in the console.
  The token is in the fragment of the URL, which browsers do not send, so no web server or proxy
  logs it. The console's link is console output and therefore in the server log.
- The session is a random 256-bit cookie (`HttpOnly`, `SameSite=Strict`, `Secure` behind HTTPS),
  kept in memory: a restart or reload logs everybody out. `/web logout` and the UI end sessions.
- **Every request** asks the server again: not banned, still `soul2web.use`, and the permission the
  plugin names (default `soul2web.admin`). Open connections and transfers end with their session, else
  are checked every 5 seconds.
- A permission plugin may only know players who are online (soulshale-perms does). On
  `PlayerLeave`, Soul2Web notes what a player with a session or a link is permitted. While they
  are away only that counts, for `login.away-minutes`, and no longer once they lose operator.
- A plugin can ask Soul2Web to send a player a link to its page (`link`). The plugin never sees
  the token.

## What a plugin may do (trust)

All pages come from one origin. A script on a plugin's page can do what the logged-in user can do,
including other plugins' settings.

| Plugin | Settings forms | Own pages, routes, sockets |
|---|---|---|
| Native, Java | yes | yes (it can do anything on the server already) |
| WebAssembly (sandboxed) | yes | only when listed in `trusted` in Soul2Web's config |

Settings forms are safe for everybody: Soul2Web draws them and shows every text as text. A
sandboxed plugin can therefore not use the web to get rights the sandbox denies it.

For every plugin, Soul2Web also:

- never passes its own session cookie to a plugin, and keeps plugin cookies under `/p/<id>/`;
- sets `X-Content-Type-Options: nosniff` and, unless the plugin sets its own, a
  Content-Security-Policy without inline scripts (so a plugin that forgets to escape a player name
  is not an open door);
- drops headers that reach beyond the plugin (`Service-Worker-Allowed`, `Clear-Site-Data`,
  `Strict-Transport-Security`, `Access-Control-Allow-Credentials`);
- refuses state-changing requests and WebSockets of a logged-in user unless `Origin` is Soul2Web's
  own (no tokens in forms needed).

Secret settings are write-only: the value never goes to the browser.

## Network

- Own port by default (`127.0.0.1:7160`): safe until the owner decides otherwise.
- Optional on the Minecraft port (`game-port = true`, `network::on_http`) under `/web/`. Limits of
  the server there: 8 connections per address, closed after 30 seconds without traffic (heartbeats
  keep live connections), a connection must begin with `GET`, `HEAD` or `POST`.
- Behind a reverse proxy: `public-url` (may have a sub-path) and `trusted-proxies`; only those may
  say who the client is (`X-Forwarded-For`) and that it used HTTPS (`X-Forwarded-Proto`).
- Limits: connections in total and per address, requests per second per address, header size and
  time (slowloris), body size per plugin, idle connections that move no byte.
- HTTP parsing is [hyper](https://hyper.rs), WebSockets are tungstenite: a surface that changes
  server settings should not rest on a parser of its own.
- No TLS in the plugin: put a proxy in front. Without HTTPS from outside, the console and the UI
  warn.

## Could SoulMap run on this?

Tried with SoulMap 0.3.0, on a copy that is not published. Its web server was replaced by about
80 lines on the crate, with no change to Soul2Web:

| SoulMap needs | Soul2Web |
|---|---|
| The map at `/` of its own port, same links and settings | `address` with the plugin's `ip`, `port`, `public-url` and limits |
| Tiles from disk, `ETag`/`304`, `204` for empty tiles, packed `gzip` tiles | a served folder per map, `precompressed`, `Missing::Empty` |
| `textures.json`, player heads | served file and folder |
| Web app, settings and other answers | the plugin's `http` handler |
| Live players, markers and tile changes (SSE) | a channel per map, `retain_event` for the current state |
| A page while too many ask | `busy_page` |

What differs: without Soul2Web on the server there is no web map, and tiles cost more processor
time than with SoulMap's own server, which does nothing else (see the README). A live answer that
is checked against a login, `Range` on served folders and HTTPS are not part of this.
