//! What the plugin offers on the web. This is the whole connection to Soul2Web.

use soul2web_api::prelude::*;
use soul2web_api::refresh;
use soulshale_plugin::{Concurrent, Error, Load, Result, server};

use crate::{Demo, files, game, settings};

pub fn register(load: &mut Load<Demo, Concurrent>) -> Result<()> {
    load.web("soul2web-demo", "Demo")
        .description(
            Label::from("Settings, live chat, uploads: what a plugin can do.")
                .de("Einstellungen, Live-Chat, Uploads: was ein Plugin kann."),
        )
        .permission("soul2web-demo.web")
        // Level 1: a form.
        .settings(
            |demo, _, _| demo.options().form(),
            |demo, _, _, values| {
                let saved = {
                    let mut options = demo.options();
                    let saved = options.apply(values);
                    if saved.errors.is_empty() {
                        settings::save(&demo.path, &options).map_err(|e| {
                            Error::msg(format!("the settings cannot be saved: {e}"))
                        })?;
                    }
                    saved
                };
                // The address may have changed: Soul2Web asks again.
                if values.bool("public_page").is_some() || values.int("port").is_some() {
                    refresh()?;
                }
                Ok(saved)
            },
        )
        // Level 2: a page.
        .file("index.html", include_bytes!("../web/index.html"))
        .file("demo.js", include_bytes!("../web/demo.js"))
        .file("demo.css", include_bytes!("../web/demo.css"))
        // Level 3: everything else.
        .http(route)
        .upload("/upload/", |demo, _, request, piece| {
            files::upload(&demo.uploads, request, piece)
        })
        .socket(|_, _, socket, event| {
            let name = socket.user.as_ref().map_or("?", |u| u.name.as_str());
            if let SocketEvent::Text(text) = event {
                let text: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
                server::broadcast(format!("[Web] {name}: {text}"))?;
                let line = serde_json::json!({ "from": name, "text": text, "web": true });
                Live::channel("chat").text(&line.to_string())?;
            }
            Ok(())
        })
        // Needs no login.
        .public("/public/")
        // The status page, also on a port of its own: only the public paths are served there.
        .address(|demo, _| {
            let options = demo.options();
            options
                .public_page
                .then(|| Address::new("127.0.0.1", options.port).only("/public/"))
        })
        // Served by Soul2Web itself: no call into this plugin.
        .folders(|demo, _| vec![Folder::new("/public/", &demo.public).missing(Missing::Plugin)])
        .max_body(64 * 1024)
        .register()
}

fn online() -> Vec<String> {
    game::visible()
        .iter()
        .filter_map(|p| p.name().ok())
        .collect()
}

fn route(demo: &Demo, _: &soulshale_plugin::Ctx<'_>, request: &Request) -> Result<Response> {
    let get = request.method() == "GET";
    Ok(match request.path() {
        // The latest `online` event comes first: see `game.rs`.
        "/public/live" if get => Response::events("public"),
        "/public/status" if get => {
            Response::json(serde_json::json!({ "online": online().len() }).to_string())
                .header("access-control-allow-origin", "*")
        }
        "/api/me" if get => {
            let user = request.user();
            let visits = request
                .cookie("demo_visits")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0)
                .saturating_add(1);
            let me = serde_json::json!({
                "name": user.map(|u| u.name.as_str()),
                "console": user.is_some_and(User::is_console),
                "visits": visits,
                "players": online(),
            });
            Response::json(me.to_string()).header(
                "set-cookie",
                format!("demo_visits={visits}; HttpOnly; SameSite=Strict"),
            )
        }
        // Server-sent events: joins and leaves.
        "/api/events" if get => Response::events("news"),
        // The chat.
        "/api/chat" if get => Response::websocket("chat"),
        "/api/files" if get => files::list(&demo.uploads),
        "/report" if get => files::report(request),
        path => match path.strip_prefix("/files/") {
            Some(name) if get => files::download(&demo.uploads, name),
            _ => Response::not_found(),
        },
    })
}
