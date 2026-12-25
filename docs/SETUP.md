# Making the web interface reachable

Out of the box Soul2Web listens on `127.0.0.1:7160`: only the server's own machine reaches it.
There are three ways to use it from elsewhere. **Use the first one.**

All settings are in `plugins/soul2web/config.toml`. Restart the server after a change.

## A reverse proxy with HTTPS (recommended)

Keep the port local and let a web server with a certificate stand in front.

```toml
[web]
bind = "127.0.0.1"
port = 7160
public-url = "https://panel.example.com"
trusted-proxies = ["127.0.0.1"]
```

`public-url` is what login links start with. `trusted-proxies` lets the proxy say who the visitor
is; without it, everybody behind the proxy shares one address and its limits, and the server log
names the address that is missing (once). **List only your own reverse proxy**, not a tunnel, NAT
or Docker gateway that visitors come through: whoever is listed can claim any address and is not
limited per address. With an HTTPS `public-url`, keep `bind` local
and `game-port` off, or the web interface also answers unencrypted (the server log warns).

**Caddy** (gets the certificate by itself):

```
panel.example.com {
    reverse_proxy 127.0.0.1:7160
}
```

**nginx:**

```nginx
map $http_upgrade $connection_upgrade { default upgrade; '' ''; }

server {
    listen 443 ssl;
    server_name panel.example.com;
    ssl_certificate     /etc/letsencrypt/live/panel.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/panel.example.com/privkey.pem;
    client_max_body_size 64m;                 # as limits.max-upload-mb

    location / {
        proxy_pass http://127.0.0.1:7160;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header Upgrade $http_upgrade;          # WebSockets
        proxy_set_header Connection $connection_upgrade;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_buffering off;                             # live events and downloads
        proxy_read_timeout 1h;
    }
}
```

### Below a sub-path

Name the whole address, and let the proxy pass the path **unchanged**:

```toml
public-url = "https://example.com/soul2web"
```

```nginx
location /soul2web {
    proxy_pass http://127.0.0.1:7160;     # no path after the port
    # ... the lines from above ...
}
```

A proxy on another machine needs `bind` set to an address it reaches, and its own address in
`trusted-proxies`. The way between the two is not encrypted; keep it inside a network you trust.

## The addresses of plugins' own

A plugin with a public web app, such as a map, may open a port of its own; the server log and the
overview name it. Which port and whether it is on is set in **that plugin's** config. In
Soul2Web's config you can overrule it:

```toml
[web]
trusted-proxies = ["127.0.0.1"]     # your proxy, also for these addresses

[address.example-plugin]
bind = "127.0.0.1"
port = 8100
public-url = "https://app.example.org"
```

and in the proxy, next to the site of the web interface:

```
app.example.org {
    reverse_proxy 127.0.0.1:8100
}
```

Give it its own host name. Under the same host and port as the web interface, the app's pages
could act as whoever is logged in ([SECURITY.md](SECURITY.md#addresses-of-plugins-own)). With
nginx, live updates need `proxy_buffering off` and `proxy_read_timeout` as above.

As for the main address, a `public-url` with a path needs a proxy that passes the path
**unchanged**. If the data of a plugin itself begins with that same path, requests with a
shortened path and direct requests to the port answer `404`.

## A port of its own without HTTPS

```toml
[web]
bind = "0.0.0.0"
```

Login links then use the address the player connected to. **Everybody on the way can read the
traffic**, including the login link and the session cookie, and can act as you. Only for a network
you trust, such as at home or through a VPN.

## The Minecraft port

```toml
[web]
game-port = true
```

The web interface is then also at `http://<server address>:<server port>/web/`, with no second port
to open. The same warning applies: **no HTTPS**. The server also allows only 8 connections per
address there, closes a connection after 30 seconds of silence, and takes only `GET`, `HEAD` or
`POST` as the first request of a connection.

## Who may log in

Operators, and players with `soul2web.use`. Give a plugin's own permission on top for what they may
manage. After a player left the game their access goes on for `login.away-minutes`
(see [SECURITY.md](SECURITY.md#players-who-left-the-game)). A lost phone or a shared computer: `/web logout` ends your sessions, `/web logout all` ends
every one.
