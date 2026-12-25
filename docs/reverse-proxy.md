# Reverse proxy

A web server such as nginx or Caddy in front of SoulMap adds what it leaves to others: HTTPS, a
password, a path of your website, compression of everything.

Let SoulMap listen on this machine only, and tell it the address players use:

```toml
[web-server]
enabled = true
ip = "127.0.0.1"
port = 8100
public-url = "https://map.example.org"
```

`127.0.0.1` also means that nobody can go around the proxy and its password.

A proxy on another machine with a public address, or a CDN, brings all viewers from a few
addresses: set `max-connections-per-address = 0` and `max-requests-per-second-per-address = 0`
then. Behind a proxy all viewers share `max-requests-per-second`
([request limits](configuration.md#request-limits)), unless the proxy is listed in
`trusted-proxies` of Soul2Web's `config.toml`: then each visitor is counted for themselves.

## Caddy

```caddyfile
map.example.org {
    reverse_proxy 127.0.0.1:8100
}
```

Caddy gets the certificate by itself and passes live events on at once.

## nginx

```nginx
server {
    listen 443 ssl;
    server_name map.example.org;
    # ssl_certificate ...; ssl_certificate_key ...;

    location / {
        proxy_pass http://127.0.0.1:8100;
        proxy_http_version 1.1;
        proxy_set_header Connection "";
        # Live events are an answer that does not end: pass them on at once and keep them open.
        proxy_buffering off;
        proxy_read_timeout 1h;
    }
}
```

## A path of your website

The web app only uses relative addresses, so it also works at `https://example.org/map/`. The proxy
has to take the path away (in nginx the `/` at the end of `proxy_pass` does it), and the address
needs its last slash:

```nginx
location = /map { return 301 /map/; }
location /map/ {
    proxy_pass http://127.0.0.1:8100/;
    proxy_http_version 1.1;
    proxy_set_header Connection "";
    proxy_buffering off;
    proxy_read_timeout 1h;
}
```

Set `public-url = "https://example.org/map"` in SoulMap's `config.toml`. SoulMap does not tell
Soul2Web about the path, so the proxy has to remove it, as above.

## A path set in Soul2Web's config

This is different if the address with the path is in **Soul2Web's** `config.toml`:

```toml
[address.soulmap]
public-url = "https://example.org/karte"
```

Then Soul2Web takes the path off itself, so the proxy passes it on **unchanged** (in nginx: nothing
after the port in `proxy_pass`):

```nginx
location = /karte { return 301 /karte/; }
location /karte/ {
    proxy_pass http://127.0.0.1:8100;
    proxy_http_version 1.1;
    proxy_set_header Connection "";
    proxy_buffering off;
    proxy_read_timeout 1h;
}
```

Do not choose `/maps` here: the map's own data is below `/maps/`. With it, a proxy that shortens the
path and requests straight to the port get `404` for the maps and the live data.

## A password

SoulMap has no login. In nginx:

```nginx
auth_basic "Map";
auth_basic_user_file /etc/nginx/map.htpasswd;
```

In Caddy: `basic_auth { name <hash of caddy hash-password> }`.

## Good to know

- Each open map holds one connection for its live events. Something is sent every 15
  seconds, so proxies do not close it. Behind HTTP/1.1 a browser opens at most six connections to
  one address; HTTP/2 at the proxy removes that limit.
- Tiles are saved compressed and sent with `Content-Encoding: gzip`; the proxy need not compress
  them again.
- Files have an `ETag` and `Cache-Control: no-cache`: browsers keep them and ask whether they
  changed. A CDN that ignores this shows old tiles.
- SoulMap cannot be replaced by a plain file server: settings, players and markers are answers of
  the plugin, not files.
