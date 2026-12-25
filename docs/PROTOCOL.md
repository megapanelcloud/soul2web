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
| `http` | `{ id, method, path, query, headers, user?, remote, base, body: bytes, more: bool }` | A reply, or `{ continue: true }` |
| `body` | `{ id, data: bytes, more: bool }` | A reply, or `{ continue: true }` |
| `read` | `{ stream }` | `{ data: bytes, more: bool }` |
| `closed` | `{ stream }` or `{ id }` | `{}` |
| `socket` | `{ socket, channel, user?, event, base, text? \| data? }` | `{}` |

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
| `send` | `{ channel }` or `{ socket }`, plus `{ data: bytes }` or `{ text, event? }` | `{ sent, full }` | open |
| `close` | `{ channel }` or `{ socket }` | `{ closed }` | open |
| `info` | `{}` | `{ url }` | open |
| `refresh` | `{}`: ask `describe` again | `{}` | open |
| `link` | `{ player: uuid, path }` | `{ sent: bool }` | restricted |

`send` and `close` only reach the caller's own connections, and a `link` always opens a page of the
calling plugin. Its `path` is a URL path below the plugin (percent-encoded where needed) with an
optional query and fragment. A sandboxed plugin needs the server's permission to call `link`.
