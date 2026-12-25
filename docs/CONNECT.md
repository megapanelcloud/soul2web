# Connecting a plugin

A plugin connects with the `soul2web-api` crate and one call in `load`:

```rust
load.web("shop", "Shop")      // the id from plugin.toml, and the title
    // ... what the plugin offers ...
    .register()?;
```

There are three levels. Use as many as you need; they go together.

| Level | You write | Soul2Web does |
|---|---|---|
| [1. Settings](#1-settings) | Which fields there are, and what to do with changes | The form, its checks, the buttons, both themes |
| [2. Pages](#2-pages-and-files) | HTML, CSS, JavaScript | Serves them below `/p/<id>/` to users who may see them |
| [3. Full control](#3-full-control) | Request handlers | Login, limits, streaming, WebSockets |

[`examples/demo`](../examples/demo) is a complete plugin with all three.

## Before you start

```toml
# Cargo.toml: the same Soulshale tag as Soul2Web
[dependencies]
soul2web-api = { git = "https://github.com/megapanelcloud/soul2web", tag = "v0.1.1" }
soulshale-plugin = { git = "https://github.com/hthoene/soulshale", tag = "v0.1.0-beta.39+mc26.4.1" }
```

```toml
# plugin.toml
soft-depends = ["soul2web"]
```

The plugin runs on servers without Soul2Web: then nobody calls its web functions, and `send_link`,
`server_url` and `Live` report that there is nothing to reach.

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
- Without a `Content-Security-Policy` of your own, scripts come from your files only: no inline
  `<script>`, no `onclick="..."`, nothing from other servers.
- Put text of players into the page with `textContent`, never `innerHTML`.

To send a player straight to your page, for example from a command:

```rust
soul2web_api::send_link(player.uuid(), "/")?;   // false: they may not use Soul2Web
```

The path is the one of a URL below your pages: percent-encode names that hold `?`, `#` or `%`. A
query and a fragment are kept.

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

**Never build a file path from what a client sent without checking it.** `Request::path` has no
`..`, but a name may still be `.hidden` or something your folder should not serve.

### Changing things

`GET` requests must only read. For `POST`, `PUT`, `PATCH`, `DELETE` and WebSockets Soul2Web checks
that a logged-in user's request comes from its own pages. It does **not** check what the user may
do beyond the plugin's permission: for finer rights use `request.user()` and `has_permission`.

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
will not be finished for another reason, also after your handler returned an error. It waits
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

## Trust

Pages of all plugins share one origin with the settings, so a page's script can do everything the
logged-in user can. Native plugins can do anything on the server anyway. A sandboxed WebAssembly
plugin gets settings forms only, unless the server's owner lists it in `plugins.trusted`.
