//! The API as a browser reaches it: whole requests over a connection.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

use crate::config::Config;
use crate::core::Core;
use crate::logic::auth::Who;
use crate::logic::headers::cookie_name;
use crate::server::conn::serve;
use crate::server::router::Front;

/// What a form with `enctype="text/plain"` sends: its one field as `name=value`.
const FORM: &str = "{\"values\":{\"flag\":true},\"a\":\"=\"}\r\n";

/// The status of the answer to a `POST` from a page of the same origin, with the cookie.
async fn post(core: &Arc<Core>, cookie: &str, path: &str, kind: &str, body: &str) -> String {
    let (mut client, server) = tokio::io::duplex(64 << 10);
    let (_stop, stopped) = watch::channel(false);
    let peer = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let served = serve(Arc::clone(core), server, peer, Front::Web, None, stopped);
    let served = tokio::spawn(served);
    let request = format!(
        "POST /api/{path} HTTP/1.1\r\nHost: here\r\nOrigin: http://here\r\nCookie: {cookie}\r\n\
         {kind}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    client.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    client.read_to_string(&mut answer).await.unwrap();
    served.await.unwrap();
    answer.split(' ').nth(1).unwrap().to_owned()
}

/// The console's session, which needs no server to be asked.
fn login(core: &Core) -> String {
    let who = Who {
        uuid: None,
        name: "Console".to_owned(),
    };
    let now = Instant::now();
    let mut auth = core.auth();
    let link = auth
        .link(who, "/", None, now, Duration::from_secs(60))
        .unwrap();
    let (secret, ..) = auth
        .redeem(&link, None, now, core.life(), "127.0.0.1", "test")
        .unwrap();
    format!("{}={secret}", cookie_name(core.port(), false))
}

#[test]
fn a_change_is_only_taken_as_json() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let core = Arc::new(Core::new(Config::default()));
        let cookie = login(&core);
        let form = "Content-Type: text/plain\r\n";
        let urlencoded = "Content-Type: application/x-www-form-urlencoded\r\n";
        for path in ["plugins/shop", "sessions/end", "logout", "login"] {
            for kind in [form, urlencoded, ""] {
                let status = post(&core, &cookie, path, kind, FORM).await;
                assert_eq!(status, "415", "{path} {kind}");
            }
        }
        // The same body under the right type reaches the plugins: there is no `shop`.
        let json = "Content-Type: Application/JSON; charset=utf-8\r\n";
        assert_eq!(
            post(&core, &cookie, "plugins/shop", json, FORM).await,
            "404"
        );
        // The refused logouts left the session alone.
        assert_eq!(post(&core, &cookie, "logout", json, "{}").await, "200");
        assert_eq!(post(&core, &cookie, "logout", json, "{}").await, "401");
    });
}
