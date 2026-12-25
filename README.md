# Soul2Web

<img src="docs/images/icon.png" alt="MegaPanel" width="96" align="right">

One web interface for all plugins of a [Soulshale](https://github.com/hthoene/soulshale) server.
Plugins connect with a few lines of code and get settings pages, their own pages and live
connections, with login and permissions, on one port. A public web app, such as a map, can get an
address of its own. No plugin needs a web server of its own.

![License](https://img.shields.io/badge/license-Apache--2.0-blue)
![Soulshale](https://img.shields.io/badge/Soulshale-0.1.0--beta.39%2B-6a5acd)

> [!TIP]
> **Need a Minecraft server?** Host your Soulshale server at [MegaPanel](https://megapanel.cloud/): free Soulshale package, plugins, console and backups in one panel.

![A settings page drawn by Soul2Web from a plugin's description](docs/images/settings.png)

## Features

- **Log in from the game.** `/web` sends you a link that works once. No passwords, no accounts;
  your permissions on the server count and are checked with every request
  ([also for players who left](#players-who-left-the-game)). You are told in the game when a
  browser signs in with your link, with a button that ends your sessions.
- **Editors from a command.** A plugin can offer `/<plugin> editor`: a one-time link for players
  and the console that opens that plugin and nothing else
  ([how](docs/CONNECT.md#an-editor-command)).
- **Settings without web code.** A plugin describes its settings; Soul2Web draws the form, checks
  the input and hands the changes to the plugin.
- **Everything else too.** Own pages and files, routes with any method, headers and cookies, large
  uploads and downloads, `Range`, server-sent events, WebSockets, public pages.
- **Web apps with their own address.** A plugin can ask for a port where its app lies at `/`,
  public and with its own limits, and have folders of files served without a single call into the
  plugin. You can move or close that address.
- **A broken plugin stays alone.** A plugin that hangs or crashes does not slow down the game or
  the other pages.
- **For phone and desktop**, light and dark, English and German. Nothing is loaded from other
  servers.

| Dark, with a mistake | Phone |
|---|---|
| ![The same form in the dark theme with a refused field](docs/images/settings-dark.png) | <img src="docs/images/phone-settings.png" alt="The settings page on a phone, in German" width="260"> |

![A plugin's own page with live chat, player list, events and files](docs/images/demo.png)

## Install

1. Needs Soulshale **0.1.0-beta.39** or newer.
2. Put `soul2web-<version>.soul` into `plugins/` and start the server.
3. Type `/web` in the game (operators) or `web` in the console, and open the link.

Out of the box the web interface listens on `127.0.0.1:7160`, so **only the server's own machine
can reach it**. To use it from elsewhere, put a reverse proxy with HTTPS in front:
[docs/SETUP.md](docs/SETUP.md).

> [!WARNING]
> Without HTTPS everybody on the way can read the traffic, including the login link and the
> session. `bind = "0.0.0.0"` and `game-port = true` both send it unencrypted.

By default the server does not go to sleep while plugins are loaded. With
`performance.sleep.with-plugins` it does, and the web interface is unreachable while it sleeps.

## Connect your plugin in 5 minutes

**1.** Add the crate next to the SDK, with the same Soulshale tag as Soul2Web:

```toml
[dependencies]
soul2web-api = { git = "https://github.com/megapanelcloud/soul2web", tag = "v0.2.0" }
soulshale-plugin = { git = "https://github.com/hthoene/soulshale", tag = "v0.1.0-beta.39+mc26.4.1" }
```

**2.** Name Soul2Web in `plugin.toml`, so that it loads first when it is there:

```toml
soft-depends = ["soul2web"]
```

**3.** Describe your settings in `load`:

```rust
use soul2web_api::prelude::*;
use soulshale_plugin::prelude::*;

struct Greeter {
    enabled: bool,
}

impl Plugin for Greeter {
    fn load(load: &mut Load<Self>) -> Result<Self> {
        load.web("greeter", "Greeter") // the id from plugin.toml, and a title
            .settings(
                |this, _, _| {
                    Settings::new()
                        .field(Field::toggle("enabled", "Greet players").value(this.enabled))
                },
                |this, _, _, values| {
                    this.enabled = values.bool("enabled").unwrap_or(this.enabled);
                    Ok(Saved::done()) // save your config here
                },
            )
            .register()?;
        Ok(Greeter { enabled: true })
    }
}

soulshale_plugin::export_plugin!(Greeter);
```

That is all. Without Soul2Web on the server your plugin runs as before and
[says once](docs/CONNECT.md#without-soul2web) that its web interface is off. Pages, uploads and live
connections and addresses of their own are in [docs/CONNECT.md](docs/CONNECT.md), and
[examples/demo](examples/demo) uses all of it. Plugins without the crate (WebAssembly, Java, C) speak [the protocol](docs/PROTOCOL.md).

## Commands and permissions

| Command | What it does | Permission |
|---|---|---|
| `/web` | A login link for you, or for the console | `soul2web.use` |
| `/web logout` | Ends your sessions | `soul2web.use` |
| `/web logout <player>` | Ends a player's sessions | `soul2web.admin` |
| `/web logout all` | Ends every session and live connection | `soul2web.admin` |
| `/web disconnect <plugin>` | Ends your editor of a plugin | `soul2web.use` |

A connected plugin can offer an editor command of its own, such as `/demo editor` in the example.

| Permission | Default | Allows |
|---|---|---|
| `soul2web.use` | operators | Logging in |
| `soul2web.admin` | operators | Plugins that name no permission of their own; everybody's sessions |

A connected plugin can name its own permission for its settings and pages (the example uses
`soul2web-demo.web`). A user needs `soul2web.use` **and** that permission.

> [!IMPORTANT]
> **Every operator has both permissions, also one of level 1**, and can so change the settings of
> every plugin that leaves its own permission to operators or names none. Whoever has
> `soul2web.admin` also sees the IP address and browser of everybody who is logged in. Make only
> people operators whom you trust with that, or set these permissions with a permission plugin.

## Players who left the game

A permission plugin such as soulshale-perms only knows players who are online. So when a player
leaves, Soul2Web notes which permissions they have at that moment. With exactly those, their web
access goes on for `login.away-minutes` (60 by default; `0`: not at all). Then their sessions,
open live connections and unused links rest until they play again and their permissions are
checked anew. This is the same for operators and for players whose rights come from a group.

`/deop`, `/ban` and `/web logout <player>` take effect at once, also for players who are away.
So do the server's own reasons to turn them away: the whitelist is on and they are not on it, or
the address they played from is banned. Behind a tunnel or proxy that does not pass on addresses,
all players have the same one, and a ban of it locks out all of them, here as in the game.
After `/deop` and `/ban`, whatever only flows to the browser (such as live events or a download)
ends within 5 seconds.

> [!IMPORTANT]
> A permission that a **permission plugin** takes away while the player is offline is not noticed
> until they join again or the time is up. The same holds for a ban that **only another plugin**
> knows, such as a ban plugin that keeps its own list and turns players away when they join. To
> end their access at once, use `/web logout <player>`.

## Configuration

`plugins/soul2web/config.toml`; restart the server after a change.

| Key | Default | Meaning |
|---|---|---|
| `web.bind` | `"127.0.0.1"` | Where the own port listens. `"0.0.0.0"` opens it to everybody who reaches the machine, **unencrypted**. `""`: no own port |
| `web.port` | `7160` | The own port |
| `web.public-url` | `""` | The address players open, such as `https://panel.example.com/soul2web` |
| `web.trusted-proxies` | `[]` | Proxies that may name the client's address (the log names one that is missing). **List only your own proxy**: whoever is listed can claim any address and is not limited per address |
| `web.game-port` | `false` | Also answer on the Minecraft port below `/web/`. **Unencrypted** |
| `login.link-minutes` | `5` | How long a `/web` link works (once) |
| `login.session-hours` | `12` | A session ends after this long without use, and after seven days |
| `login.away-minutes` | `60` | How long access goes on after a player left the game; `0`: not at all |
| `limits.connections` | `256` | Open connections of the own port |
| `limits.connections-per-address` | `32` | Of one client address (IPv6: of one /64 network) |
| `limits.requests-per-second` | `100` | Per address (IPv6: per /64), with bursts of four seconds; `0` switches it off |
| `limits.max-upload-mb` | `64` | The largest request body any plugin can take |
| `limits.call-timeout-seconds` | `10` | How long a plugin may take to answer (at most 30) |
| `plugins.trusted` | `[]` | Sandboxed (WebAssembly) plugins that may serve **pages**. Their scripts can then do all the logged-in user can |
| `plugins.own-policy` | `[]` | Plugins whose pages are not held to the [minimum `Content-Security-Policy`](docs/SECURITY.md#plugins): their own alone counts. Only for plugins you trust that need it |
| `plugins.own-addresses` | `true` | Plugins may open a further port for their web app, as their own config says. Such an address is **public**: nobody logs in there |
| `[address.<plugin>]` | | Your word about one plugin's address: `enabled`, `bind`, `port`, `public-url`, `connections`, `connections-per-address`, `requests-per-second`, `requests-per-second-per-address`, `live-connections`, `limit-local`. Each is optional and overrides what the plugin asks for |

The `limits` above are those of Soul2Web's own port; every own address has
[its own](docs/CONNECT.md#limits-of-the-address). If a proxy stands in front of an own address,
list it in `web.trusted-proxies` too.

## Placeholders

With [soulshale-placeholders](https://github.com/MobilGame06/soulshale-placeholders), or any plugin
that resolves the server's placeholders:

| Placeholder | Example |
|---|---|
| `%soul2web_url%` | `https://panel.example.com` |
| `%soul2web_plugins%` | `3` |
| `%soul2web_sessions%` | `1` |

## Security in short

Changes need a login and a JSON request from Soul2Web's own pages; the session cookie is `HttpOnly` and
`SameSite=Strict`; secrets are never sent to the browser. **A plugin with its own pages is trusted
like the server itself**: its scripts run in the same origin as the settings. Such pages run only
script files served from this address, no inline script, whatever the plugin says. Native plugins can do anything on the server
anyway; sandboxed ones get settings forms only, marked as sandboxed, unless you list them in
`plugins.trusted`. **An address of a plugin's own is public** and only reads unless the plugin says
otherwise. All of it, with what an attacker can reach: [docs/SECURITY.md](docs/SECURITY.md).

## Good to know

- Sessions live in memory: after a restart or reload of Soul2Web, log in again.
- A link made in the console is written to the server log. It works once and only for a few
  minutes.
- Admins see all sessions by name, with address and browser, also those of vanished players.
- A plugin that is not concurrent cannot handle events while it answers the web. Plugins with slow
  work should be concurrent.
- A WebSocket message and live bytes hold at most 512 KiB, a live event or text 1 MiB. A client that falls 4 MiB behind
  misses messages.
- On the Minecraft port the server allows 8 connections per address and 30 seconds of silence.

## Performance

Measured with `wrk` on a 25-core machine, one address, rate limit off:

| What | Requests per second | Typical (99 %) |
|---|---|---|
| 8 KiB tile answered by a plugin, one connection | 2 400 | 0.4 ms (0.6 ms) |
| The same, 64 connections | 24 700 | 2.6 ms (5.0 ms) |
| Small JSON of a plugin, 16 connections | 25 000 | 0.6 ms (1.5 ms) |

A WebSocket round trip through a plugin takes 0.12 ms (100 bytes) or 0.18 ms (8 KiB). The game
kept its 20 TPS at 0.3 ms per tick during the load.

Map tiles from a [served folder](docs/CONNECT.md#served-folders) on an own address (90 gzipped
tiles of 15 KiB on average, no call into the plugin, same machine):

| Connections | Requests per second | Typical (99 %) |
|---|---|---|
| 1 | 2 300 | 0.3 ms (0.8 ms) |
| 64 | 53 000 | 1.0 ms (3.6 ms) |
| 256 | 52 000 | 4.6 ms (8.3 ms) |

The ticks stayed below 1 ms on average. A web server that only sends one plugin's files can do
about twice as much.

## Build

```bash
cargo test --workspace
scripts/package.sh   # dist/soul2web-<version>.soul and dist/SHA256SUMS
```

Rust is picked up from `rust-toolchain.toml`. With `cargo-zigbuild` and zig installed the library
is built for glibc 2.28. How it works inside: [docs/DESIGN.md](docs/DESIGN.md).

## License

Apache-2.0, see [LICENSE](LICENSE). The licences of the libraries in the package are in
[THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES). The MegaPanel name and logo are not covered by the
Apache-2.0 license.

---
Made by [MegaPanel](https://megapanel.cloud/) · Host your Soulshale server now at [megapanel.cloud](https://megapanel.cloud/)

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.
