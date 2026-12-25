# Connecting a plugin

A plugin connects with the `soul2web-api` crate and one call in `load`:

```rust
load.web("shop", "Shop")      // the id from plugin.toml, and the title
    // ... what the plugin offers ...
    .register()?;
```

There are three levels. Use as many as you need; they go together. A web app for visitors can
also get [an address of its own](#4-an-address-of-its-own).

| Level | You write | Soul2Web does |
|---|---|---|
| [1. Settings](#1-settings) | Which fields there are, and what to do with changes | The form, its checks, the buttons, both themes |
| [2. Pages](#2-pages-and-files) | HTML, CSS, JavaScript | Serves them below `/p/<id>/` to users who may see them |
| [3. Full control](#3-full-control) | Request handlers | Login, limits, streaming, WebSockets |
| [4. Own address](#4-an-address-of-its-own) | A bind address and a port | A public web app at `/`, with limits of its own |

[`examples/demo`](../examples/demo) is a complete plugin with all three.

## Before you start

```toml
# Cargo.toml: the same Soulshale tag as Soul2Web
[dependencies]
soul2web-api = { git = "https://github.com/megapanelcloud/soul2web", tag = "v0.2.0" }
soulshale-plugin = { git = "https://github.com/hthoene/soulshale", tag = "v0.1.0-beta.39+mc26.4.1" }
```

```toml
# plugin.toml
soft-depends = ["soul2web"]
```

Plugins built with an older `v0.1.x` of the crate keep working. Addresses of their own, served
folders and kept events need Soul2Web 0.2.0 on the server; an older one ignores them.

The plugin runs on servers without Soul2Web too: [what happens then](#without-soul2web).

```rust
load.web("shop", "Shop")
    .description(Label::from("Prices and offers").de("Preise und Angebote"))
    .permission("shop.web")   // registered for operators; without one: soul2web.admin
```

Every text the web interface shows can be a plain string or a `Label` with translations.

## Where your code runs

Web handlers are called from Soul2Web's own threads, not from the game.

- The `Ctx` they get **owns no world, region or entity**. Read what is safe from any thread, and
  change the game with `scheduler::run_on`.
- A **serialized** plugin (`Plugin`) is locked while a handler runs: its events wait. Answer fast,
  or make the plugin a `ConcurrentPlugin`.
- Soul2Web calls a plugin at most 4 times at once (`.concurrency(n)`, up to 32) and gives up after
  10 seconds (`limits.call-timeout-seconds`). The visitor then sees that the plugin did not answer;
  the call itself still runs to its end.

## 1. Settings

`show` describes the form with the current values. `save` gets **only what changed**, already
checked against the fields.

```rust
load.web("shop", "Shop")
    .settings(
        |shop, _ctx, _user| {
            Settings::new()
                .section("Prices")
                .description("What the shop asks for.")
                .field(Field::integer("tax", "Tax in percent").range(0, 50).value(shop.tax))
                .field(Field::choice("currency", "Currency")
                    .option("coins", "Coins")
                    .option("gems", "Gems")
                    .value(shop.currency.as_str()))
                .field(Field::secret("api_key", "API key").is_set(!shop.api_key.is_empty()))
        },
        |shop, _ctx, _user, values| {
            if values.int("tax") == Some(13) {
                return Ok(Saved::invalid("tax", "Not 13."));
            }
            shop.tax = values.int("tax").unwrap_or(shop.tax);
            if let Some(key) = values.text("api_key") {
                key.clone_into(&mut shop.api_key);
            }
            shop.save()?;
            Ok(Saved::done())
        },
    )
```

| Field | Value in `Values` | Options |
|---|---|---|
| `toggle` | `bool` | |
| `integer`, `number` | `int`, `number` | `range`, `step` |
| `text`, `multiline` | `text` | `max_length`, `placeholder` |
| `list` | `list` (one entry per line) | `max_length` per line |
| `choice` | `text` | `option(value, label)` |
| `color` | `text` (`#rrggbb`) | |
| `secret` | `text`, only when somebody typed a new one | `is_set` |

Every field also takes `help`, `required`, `readonly` and `restart` (the page then says that the
change needs a restart, as `Saved::restart_needed` does). A secret's value never leaves the
server: say with `is_set` whether there is one.

`show` and `save` are asked each time, so the form may differ between users and change with the
plugin's state. Check anything that the fields cannot express in `save` and refuse it with
`Saved::invalid` or `Saved::error`; then keep nothing of that request.

## 2. Pages and files

```rust
load.web("shop", "Shop")
    .file("index.html", include_bytes!("../web/index.html"))  // adds an "Open page" button
    .file("shop.js", include_bytes!("../web/shop.js"))
```

```html
<!-- web/index.html -->
<link rel="icon" href="../../ui/icon.png">
<link rel="stylesheet" href="../../ui/plugin.css">  <!-- the look of Soul2Web, light and dark -->
<script src="shop.js" defer></script>
<header class="bar"><a href="../../">← Soul2Web</a> <strong>Shop</strong></header>
<main><section class="card"><h2>Offers</h2></section></main>
```

- The page is at `/p/shop/`. **Use relative addresses** (`api/offers`, not `/api/offers`): Soul2Web
  may sit below a sub-path.
- Scripts come as files from this address: no inline `<script>`, no `onclick="..."`, no `eval()`,
  nothing from other servers. A `Content-Security-Policy` of your own cannot change that: below
  `/p/` Soul2Web adds a [minimum policy](SECURITY.md#plugins), which also keeps forms from being
  sent elsewhere. Without one of your own, a strict default also keeps images, styles, fonts and
  requests to your own files. WebAssembly and workers from blobs need a policy of your own that
  allows them (`'wasm-unsafe-eval'`, `worker-src blob:`).
- `'self'` allows **every** script file of this address, also one that a visitor uploaded to some
  plugin. Serve uploaded files as `application/octet-stream` with `Content-Disposition:
  attachment`, and keep them out of [served folders](#served-folders), which answer by a file's
  ending.
- Put text of players into the page with `textContent`, never `innerHTML`.
- `../../#/plugin/shop` leads from the page to your [settings form](#1-settings), in a `/web` login
  and in an [editor](#an-editor-command) alike. The address is kept in later versions. Show the
  link only to those who may change something there.

To send a player straight to your page, for example from a command:

```rust
soul2web_api::send_link(player.uuid(), "/")?;   // false: they may not use it, or there is none
```

The path is the one of a URL below your pages: percent-encode names that hold `?`, `#` or `%`. A
query and a fragment are kept.

## An editor command

A command of your own, such as `/shop editor`, can hand out a link that opens **your plugin and
nothing else**. It works for players and for the console, and whoever runs it is the login: no
password, no account.

```rust
load.command(
    Command::literal("shop").then(
        Command::literal("editor")
            .requires("shop.web")          // the permission of your web side
            .executes(|_, _, inv| Ok(i32::from(soul2web_api::send_editor(inv, "")?))),
    ),
)?;
```

The second argument says where the link leads: `""` to your [settings form](#1-settings) (or to
your page when you have no form), `"/"` to your page, or any path below your pages, as for
`send_link`. From the form a button opens the page, and `../../` on a page leads back to the form.
Say `.needs_soul2web("0.2.0")` in `load`, so that an older Soul2Web is reported at the start.

What the link and the login behind it do:

- The link works **once**, for a few minutes (`link-minutes`). A player gets it in their chat only.
  The console gets it in the answer to its command. No command of a player leads there: one run
  "as" somebody stays the player's, and command blocks and entities get no link.
- It logs in with the rights of who ran the command, checked with every request: `soul2web.use`
  and your permission. `/deop`, a ban and `/web logout` work at once, also on open WebSockets and
  running uploads: your plugin gets no further message or piece.
- It opens **your plugin only**: form, pages, routes, uploads and live connections. The overview,
  sessions and other plugins are refused by the server.
- A new editor of the same user for your plugin ends their old link and login. Reloading the page
  keeps working.
- When a browser opens it, the player is told, with a button that disconnects it
  (`/web disconnect <plugin>`).
- A browser that is also logged in with `/web` keeps that login as it was: the editor lives below
  `/editor/<plugin>/`, with a cookie of its own.

Your pages need nothing extra, as long as they use relative addresses. `request.user()` names who
is connected. A page can also ask `GET ../../api/session`, which answers
`{ "user": { "name", "console", "admin" }, "editor": "shop", … }`; `editor` is `null` in a login
through `/web`.

## 3. Full control

```rust
load.web("shop", "Shop")
    .http(|shop, _ctx, request| {
        Ok(match (request.method(), request.path()) {
            ("GET", "/api/offers") => Response::json(shop.offers_json()),
            ("GET", "/api/events") => Response::events("offers"),
            ("GET", "/api/live") => Response::websocket("live"),
            ("GET", "/export.csv") => Response::file(&shop.export_path()),
            _ => Response::not_found(),
        })
    })
```

`http` gets every request below `/p/<id>/` that no file answers.

### Requests

| Method | Gives |
|---|---|
| `method`, `path`, `is(method, path)` | The path below the plugin, decoded, without `..` |
| `query(name)`, `query_string`, `form(name)` | Query and URL-encoded form |
| `header(name)`, `headers`, `cookie(name)` | Headers; Soul2Web's own cookie is never passed on |
| `body` | The whole body (default at most 1 MiB, `.max_body(bytes)` to change) |
| `user` | Who is logged in, with `has_permission` (`false` for a player who is not in the game); `None` on a public path |
| `remote` | The client's address. Use this, not `X-Forwarded-For` |

### Answers

`Response::text`, `html`, `json`, `bytes(type, data)`, `redirect`, `not_found`, `new(status)` with
`.status(..)` and `.header(..)`. Any size works. `Response::file(path)` and `reader(type, impl
Read)` are sent piece by piece as fast as the client takes them; files and byte bodies answer
`Range` requests. Escape player text in HTML with `Response::escape`.

For many files that the plugin does not have to look at, such as map tiles, let Soul2Web
[serve the folder](#served-folders) instead.

**Never build a file path from what a client sent without checking it.** `Request::path` has no
`..`, but a name may still be `.hidden` or something your folder should not serve.

### Changing things

`GET` requests must only read. For `POST`, `PUT`, `PATCH`, `DELETE` and WebSockets Soul2Web checks
that a logged-in user's request comes from its own pages. It does **not** check what the user may
do beyond the plugin's permission: for finer rights use `request.user()` and `has_permission`.

**Check the `Content-Type` of every route that changes something.** The pages of all plugins have
the same origin, and an HTML form there can send a `POST` whose body reads as JSON
(`enctype="text/plain"`) without any script. A route that reads JSON, or no body at all, takes
`application/json` only and answers everything else with `415`; your page sends that header with
`fetch`. A route that takes files asks for a header of its own instead, which a form cannot set.

```rust
let json = request.header("content-type").is_some_and(|kind| {
    let kind = kind.split(';').next().unwrap_or_default();
    kind.trim().eq_ignore_ascii_case("application/json")
});
if !json {
    return Ok(Response::new(415));
}
```

### Large uploads

A handler for a path prefix gets the body in pieces of up to 512 KiB, up to
`limits.max-upload-mb`:

```rust
.upload("/upload/", |shop, _ctx, request, piece| {
    match piece {
        Piece::Data(data) => shop.append(request.id(), data).map(|()| None),
        Piece::Last(data) => {
            shop.finish(request.id(), data)?;
            Ok(Some(Response::new(201)))
        }
        Piece::Aborted => {
            shop.discard(request.id());   // the client gave up
            Ok(None)
        }
    }
})
```

A response before the last piece ends the upload early. `Piece::Aborted` comes when an upload
will not be finished for another reason, also after your handler returned an error, and when the
uploader's login or editor ends or your address takes no uploads any more. It waits
until your plugin has room for the call, so it may come late.

It does not come when Soul2Web or the server stops or reloads, while your plugin's calls never
return, or when more than 256 such notices already wait for your plugin. So remove what is left
of old uploads when your plugin starts. A browser that disconnects after sending everything does
not abort the upload: you get `Piece::Last`.

### Live connections

`Response::events(channel)` (server-sent events), `Response::websocket(channel)` and
`Response::live(type, channel)` (a chunked answer you write) keep the connection open. Send from
anywhere in your plugin, also from game events:

```rust
Live::channel("offers").event("sold", &json)?;   // events and WebSockets
Live::channel("offers").text(&json)?;
Live::channel("offers").bytes(&tile)?;           // at most 512 KiB a message
Live::channel("offers").close()?;
```

Sending never waits. `Sent { sent, full }` says how many connections took the message and how many
were too far behind. Connections end by themselves when the login ends or the plugin reloads;
browsers should reconnect.

**The current state for newcomers.** `retain_event` sends an event and keeps it; whoever joins the
channel later gets the latest event of each name first, without a call into your plugin:

```rust
Live::channel("offers").retain_event("prices", &json)?;
let watching = Live::channel("offers").count()?;   // live_connections(): all channels
```

**One event holds at most 1 MiB**, with its name and the channel's, as no call between plugins
holds more. A larger `event`, `text` or `retain_event` fails with an error that says so and sends
nothing; the event kept before under that name **stays**, so newcomers get the older state until
you send a smaller one.

At most 3 MiB are kept per channel, and 1,024 events and 8 MiB per plugin; above that
`retain_event` fails and sends nothing. `close` forgets those of its channel. Skip the work of
building a message to `send` while `count()` is 0.

**What is kept lives in Soul2Web.** It is gone when Soul2Web stops, reloads or is switched off.
Send your current state again when a new one is there, or new visitors see nothing until the next
change:

```rust
load.on::<event::PluginApiAdded>().handle(|shop, _, e| {
    if e.name() == "soul2web" {
        // A tick later, send the state with retain_event again.
    }
    Ok(())
})?;
```

What clients write on a WebSocket comes to the socket handler, one message after the other:

```rust
.socket(|shop, _ctx, socket, event| {
    if let SocketEvent::Text(text) = event {
        socket.send(&shop.answer(text))?;
    }
    Ok(())
})
```

### Public paths

```rust
.public("/status.json")   // one path
.public("/public/")       // and everything below
```

They need no login, so **anybody who reaches Soul2Web can call them**. Do not put upload handlers
or anything that changes state below them, and do not show vanished players there.

## 4. An address of its own

A web app for everybody, such as a map or a status page, usually has its own port and its own
links. Ask Soul2Web for one; you do not open a web server:

```rust
load.web("shop", "Shop")
    .public("/public/")
    .address(|shop, _ctx| {
        shop.config.web.enabled.then(|| {
            Address::new(&shop.config.web.ip, shop.config.web.port)
                .public_url(&shop.config.web.public_url)   // "": http://localhost:<port>
                .only("/public/")
        })
    })
```

- The app lies at `/` there. The same pages stay below `/p/shop/`, so **use relative addresses**
  and the app works at both. `request.base()` and `request.own_address()` say which one it is.
- Take the address from your plugin's own config. The server's owner can move or close it in
  Soul2Web's config (`[address.shop]`), so do not build links from your config: ask
  `soul2web_api::own_address()`, which gives the URL, whether it is open and if not, why, where it listens and how many
  connections it holds. `soul2web_api::version()` tells which Soul2Web the server has, so that you can
  say what to update.
- After the config was read again, call `soul2web_api::refresh()`: Soul2Web asks once more and
  opens, moves or closes the address. It also closes it when your plugin is unloaded.
- A port that is taken is logged, shown to admins on the overview and tried again.

### It is public and only reads

**Nobody is logged in on an own address.** `request.user()` is `None` there, and the address does
not ask your `permission`. Every path your app serves is open to everybody who reaches the port,
so either give it only what everybody may see (`only`), or write the handlers accordingly.

| Method | Effect |
|---|---|
| `only(path)` | Serves only this path there (repeatable; a trailing `/` covers what is below). Everything else is `404` |
| `interactive()` | Also lets `POST`, `PUT`, `PATCH`, `DELETE` and WebSockets through. Without it they get `405` |
| `upload(prefix)` | With `interactive()`, takes [large uploads](#large-uploads) there too. Otherwise upload paths are `404` there, whatever the method |
| `busy_page(html)` | What a person gets while there are too many requests (at most 64 KiB); it reloads by itself |
| `limits(AddressLimits)` | See below |

When you take `interactive()` back or change `only`, the live connections of the address end:
`EventSource` reconnects by itself, a page has to open its WebSocket again.

With `interactive()`, check in every handler what an unknown visitor may do, and check the
`Origin` header and the [content type](#changing-things) yourself if the request relies on a
cookie of your own: Soul2Web does not.
Soul2Web adds no `Content-Security-Policy` there, so set your own for pages that show player text
(an app under the same host and port as Soul2Web is held to the [minimum](SECURITY.md#plugins)).

### Limits of the address

Every address has its own, so a crowd on one app does not take the settings or another app down.

| `AddressLimits` | Default | Counts |
|---|---|---|
| `connections` | 512 | Open connections in all |
| `connections_per_address` | 64 | Of one client address; 0: no limit |
| `requests_per_second` | 2000 | Of everybody, bursts of five seconds; 0: no limit |
| `requests_per_second_per_address` | 500 | Of one client address; 0: no limit |
| `live_connections` | 384 | Events, WebSockets and live answers at once; further ones get `503` |
| `limit_local` | `false` | Whether the per-address limits also count for this machine and local networks |

A live connection is also one of the `connections`. So that pages still load while many watch, a
quarter of `connections` is never taken by live ones: a higher `live_connections` counts as three
quarters of `connections`. For more viewers, raise both.

Above the request limits a visitor gets `429` with `Retry-After`. Name your reverse proxy in
Soul2Web's `web.trusted-proxies`, so that it counts visitors and not the proxy.

## Served folders

Files that need no decision of your plugin are served by Soul2Web itself: no call into the plugin,
so no lane is busy and the game thread is not involved.

```rust
.folders(|shop, _ctx| {
    vec![
        Folder::new("/public/pictures/", &shop.pictures).cache("public, max-age=3600"),
        Folder::new("/public/offers.json", &shop.offers_file).precompressed(),
        Folder::new("/public/tiles/", &shop.tiles).missing(Missing::Empty),
    ]
})
```

- `at` is a path below the plugin. Ending in `/` it is a folder (`…/` serves its `index.html`),
  otherwise a single file. The longest match wins.
- The same rules as for your handler apply: below `/p/<id>/` a login unless the path is
  `public`, on an own address everything that `only` lets through.
- Answers have an `ETag`, and `If-None-Match` gets `304`. The default `Cache-Control` is
  `no-cache`: browsers keep the file and ask whether it changed.
- `precompressed()`: `name.gz` next to (or instead of) `name` is sent as `Content-Encoding: gzip`;
  a client without gzip gets it unpacked piece by piece (without `Content-Length` above 64 KiB).
  Above 64 MiB unpacked the connection is cut off.
- A file that is not there gets `404`, `204` (`Missing::Empty`) or goes on to your files and
  handler (`Missing::Plugin`).
- Hidden files (a name starting with `.`) and links that lead out of the folder are never served.
- Write a file under another name and rename it, so that nobody reads half of it.
- `GET` and `HEAD` only, no `Range`. Native and Java plugins only: a sandboxed plugin's folders are
  ignored.
- Call `refresh()` when a folder is added or removed. Changed, new and deleted files inside it
  need nothing.

## Without Soul2Web

Your plugin starts and works as usual, only without its web interface. The crate says so for you:

- **Once in the log**, a few seconds after the start, whatever the loading order:
  `[shop] the web interface is off because Soul2Web is not installed. Put Soul2Web 0.2.0 or newer
  into plugins/ and restart. Everything else works.` There are lines of their own for a Soul2Web
  that is switched off and for one that is too old (which, for a plugin with an address of its
  own, says that nothing is served there). A reload of your plugin looks again.
- **In the game**, `send_link` and `send_editor` answer `Ok(false)` and tell the player in their
  language that the server needs Soul2Web (the console reads it in English).
  `.text_without_soul2web(Label::from("...").de("..."))` replaces the sentence.

The oldest Soul2Web named is `0.2.0` when you use `address` or `folders`, else `0.1.0`; say
`.needs_soul2web("0.2.0")` when your plugin needs it for something else, such as `retain_event`.
Once Soul2Web is switched on, the web interface works without a restart.

A plugin whose **own config switches its web interface off** says so, and then neither the log nor
a player hears anything of Soul2Web: `.wanted(config.web_enabled)` on the builder in `load`, and
`soul2web_api::set_wanted(config.web_enabled)` after the config was read again. Switching it on
there looks again. `send_link` and `send_editor` then just answer `Ok(false)` without Soul2Web, so
say yourself that the web side is off.

## The look

`plugin.css` gives a page the same look as Soul2Web, light and dark, on desktop and phone, with
system fonts, 44 px touch targets on touch screens and no motion when the visitor asked for less.
Plain elements (headings, buttons, fields, `progress`, `dialog`) are styled without a class. On a
phone a `dialog` is a sheet from the bottom; put its buttons in `.buttons`, cancel first.

| Class | For |
|---|---|
| `bar`, `crumb` | The bar at the top; a link back with its arrow |
| `card` | A surface that holds anything |
| `group`, `group-title`, `group-note` | A list of rows with lines between them, its heading above and its explanation below; `trailing` moves a row's child to the right edge |
| `item`, `disclosure` | A whole row of a `group` as a `button` or `a`; `disclosure` adds the arrow |
| `quiet`, `plain`, `danger` | Buttons beside the one filled button of an area; `danger` for what cannot be undone, also together with the others |
| `switch` | `<input type="checkbox" class="switch" role="switch">` |
| `segmented` | One of a few views: buttons with `aria-pressed` |
| `chips`, `chip` | `<label class="chip"><input type="radio"><span>…</span></label>` |
| `pill` + `ok`, `warn`, `bad` | A short state next to a name |
| `note`, `toast` + `ok`, `warn`, `bad` | A message that stays, and one you remove again yourself |
| `empty`, `loading` | Nothing there, or not yet |
| `muted`, `small` | Secondary text |

Colours are variables, so that your own rules work in both themes: `--bg`, `--surface`, `--raised`,
`--sunken`, `--line`, `--field-line`, `--fill`, `--segment`, `--bar`, `--text`, `--muted`,
`--accent`, `--accent-text`, `--accent-fill`, `--tint`, `--ok`, `--warn`, `--bad`, `--bad-fill`,
`--ok-tint`, `--warn-tint`, `--bad-tint` and `--shadow`. White text is readable on `--accent-fill`
and `--bad-fill`; use `--accent` and `--bad` for coloured text. Classes and variables are kept in
later versions.

## Language and theme

Soul2Web's pages remember the visitor's choice in `localStorage`: `s2w-lang` (`en` or `de`) and
`s2w-theme` (`light` or `dark`; missing: as the system). Both names are kept in later versions.
Your page below `/p/<id>/` shares the origin and may follow them:

```js
const theme = localStorage.getItem("s2w-theme");
if (theme) document.documentElement.dataset.theme = theme;   // plugin.css honours it
```

An own address is another origin, so there the choice is your app's own.

## Trust

Pages of all plugins share one origin with the settings, so a page's script can do everything the
logged-in user can. An editor link limits what **its** login can do, not what the scripts of an
installed plugin can do in a browser that is also logged in with `/web` or has a second editor
open. Native plugins can do anything on the server anyway. A sandboxed WebAssembly
plugin gets settings forms only, unless the server's owner lists it in `plugins.trusted`; only
then may it also have an address of its own.
