# Protocol 1.0

For plugins that do not use the `soul2web-api` crate (WebAssembly, Java, C). Soul2Web and plugins
talk over `soulshale.interop`
([Functions other plugins call](https://github.com/hthoene/soulshale/blob/dev/docs/plugins-calls.md)).
Requests and answers are its data values; a call holds at most 1 MiB.

**Versions.** Both sides offer version 1.x. Within a major version, functions and fields are only
added. Both sides ignore fields they do not know and use defaults for missing ones, so older
plugins run with a newer Soul2Web and the other way round. An unknown field type is shown
read-only.

## What the plugin offers

The API `<plugin id>:web`, version 1.0. Soul2Web only takes it from the plugin with that id.
**Every function must be restricted and must refuse callers other than `soul2web`**: the requests
name the logged-in user, and another plugin must not be able to invent one.

A *label* is a text, or fields by language code with `en` (`{ "en": "Radius", "de": "Umkreis" }`).
A *user* is `{ uuid, name }`; without `uuid` it is the console.

| Function | Gets | Answers |
|---|---|---|
| `describe` | `{}` | The manifest |
| `settings` | `{ user }` | The form |
| `save` | `{ user, values }` | `{ errors: {key: label}, message: label, restart: bool }` |
| `http` | `{ id, method, path, query, headers, user?, remote, base, own_address, body: bytes, more: bool }` | A reply, or `{ continue: true }` |
| `body` | `{ id, data: bytes, more: bool }` | A reply, or `{ continue: true }` |
| `read` | `{ stream }` | `{ data: bytes, more: bool }` |
| `closed` | `{ stream }` or `{ id }` | `{}` |
| `socket` | `{ socket, channel, user?, event, base, text? \| data? }` | `{}` |

`own_address` is `true` for a request on the plugin's [own address](#own-address-and-folders);
there is never a `user` then, and `base` is the path of the public URL, usually empty.
`headers` is a list of `[name, value]` pairs with lower-case names. `event` is `open`, `message`
or `close`.

**Manifest** (all optional):

| Field | Meaning |
|---|---|
| `title`, `description` | Labels |
| `permission` | The node a user needs; empty: `soul2web.admin` |
| `settings` | It has a form |
| `page` | Show an "Open page" button for `/p/<id>/` |
| `web` | It answers `http`; also needed for a plugin that only takes uploads |
| `public` | Paths that need no login; a trailing `/` covers what is below |
| `uploads` | Path prefixes whose bodies may be as large as `limits.max-upload-mb` |
| `max_body` | The most bytes of other bodies; 0: 1 MiB |
| `concurrency` | Calls at once; 0: 4, at most 32 |
| `address` | An address of its own, or missing for none (Soul2Web 0.2) |
| `folders` | A list of folders and files Soul2Web serves itself (Soul2Web 0.2) |

### Own address and folders

`address` has `bind` (an IP address or `localhost`), `port`, and optionally `public_url`, `only`
(list of paths), `interactive`, `uploads` (list of prefixes), `busy_page` (HTML, at most 64 KiB),
`connections`, `connections_per_address`, `requests_per_second`,
`requests_per_second_per_address`, `live_connections` (at most three quarters of `connections`
count) and `limit_local`. A missing number takes
the default of [CONNECT.md](CONNECT.md#limits-of-the-address).

A folder is `{ at, path, missing, precompressed, cache }`: `at` is the path below the plugin
(ending in `/` a folder, else one file), `path` the place on disk, `missing` is `not-found`,
`empty` (`204`) or `plugin` (ask `http`). A relative `path` starts at the server's folder.
Folders of sandboxed plugins are ignored.

**Form:** `{ sections: [ { title, description, fields: [ field ] } ] }`. A field is
`{ key, type, label, help, value, min, max, step, options: [ { value, label } ], max_length,
placeholder, restart, readonly, required, set }` with `type` one of `toggle`, `integer`, `number`,
`text`, `multiline`, `list`, `choice`, `color`, `secret`. The value of a `secret` is never read;
`set` says whether there is one. `values` in `save` holds only the changed keys, checked against
the form.

**Reply:** `{ status, headers, body: bytes, stream?, channel? }`.

- Bodies are pieces of at most 512 KiB. With `stream` (a number of the plugin's choice) the rest is
  fetched with `read` until `more` is false; `closed` says that nobody will read on.
- A request body that does not fit one call has `more: true`; answer `{ continue: true }` to get the
  next piece with `body`, or a reply to end it. `closed` with the request's `id` says that the
  upload will not be finished; it also follows an `http` or `body` call of an upload that failed or
  was not answered in time, then possibly while that call is still running. It waits for room in
  the plugin's calls, but is not sent when Soul2Web stops, and is dropped when more than 256
  already wait. Remove what was stored.
- With `channel: { kind, name }` the connection stays open and gets what is sent to `name`. `kind`
  is `events`, `websocket` or `chunks`. For `websocket` the request must be an upgrade; Soul2Web
  does the handshake.

## What Soul2Web offers

The API `soul2web`, version 1.0.

| Function | Gets | Answers | Access |
|---|---|---|---|
| `send` | `{ channel }` or `{ socket }`, plus `{ data: bytes }` or `{ text, event? }`; to a channel also `retain: bool` | `{ sent, full }` | open |
| `count` | `{ channel }`, `{ socket }` or `{}` for all | `{ open }` | open |
| `close` | `{ channel }` or `{ socket }` | `{ closed }` | open |
| `info` | `{}` | `{ url, version, address? }` with `address` = `{ url, open, problem, listen, connections }` | open |
| `refresh` | `{}`: ask `describe` again | `{}` | open |
| `link` | `{ player: uuid, path }` | `{ sent: bool }` | restricted |
| `editor` | `{ player: uuid, path, command? }` or `{ console: true, path, command? }` | `{ sent: bool }`, for the console also `lines` | restricted |

With `retain: true` the message is kept, one per channel and `event` name, and sent first to
connections that join the channel later; `close` of the channel forgets them. Above 1,024
messages or 8 MiB per plugin, or 3 MiB per channel, the call fails and nothing is sent. What is
kept is lost when Soul2Web stops. `count`, `retain`, `version` and `address` came with
Soul2Web 0.2.

`send`, `count` and `close` only reach the caller's own connections, and a `link` always opens a page of the
calling plugin. Its `path` is a URL path below the plugin (percent-encoded where needed) with an
optional query and fragment. A sandboxed plugin needs the server's permission to call `link`.

`editor` makes a link whose login opens the calling plugin only ([what it does](CONNECT.md#an-editor-command));
an empty `path` leads to the settings form. To a player Soul2Web sends it itself. With
`console: true` the answer holds the `lines` to print as the reply to the command; **send that only
when the console itself ran the command** (sender kind console), never for a player, an entity or
a command block. `command` is the line that was run, without `/`: a browser that had the editor open
names it when it asks to open it again. It came with Soul2Web 0.2.
