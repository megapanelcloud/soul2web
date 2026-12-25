//! The game's side: greeting players, `/demo` and what goes to the web page.

use soul2web_api::{Live, send_editor, send_link};
use soulshale_plugin::{
    Command, Component, Concurrent, Load, Owner, Player, Priority, Result, TextColor, Uuid, event,
    scheduler, services, warn,
};

use crate::Demo;

fn name(player: Uuid) -> String {
    Player::new(player).name().unwrap_or_default()
}

/// The players a web page may show: one that is hidden from anybody (vanished) is left out,
/// because the page cannot tell who is looking.
pub fn visible() -> Vec<Player> {
    let online = Player::online().unwrap_or_else(|e| {
        warn!("the players cannot be listed: {e}");
        Vec::new()
    });
    let hidden: Vec<u128> = online
        .iter()
        .flat_map(|viewer| viewer.hidden().unwrap_or_default())
        .map(Uuid::to_u128)
        .collect();
    online
        .into_iter()
        .filter(|p| !hidden.contains(&p.uuid().to_u128()))
        .collect()
}

fn is_visible(player: Uuid) -> bool {
    visible()
        .iter()
        .any(|p| p.uuid().to_u128() == player.to_u128())
}

fn announce(event: &str, player: Uuid) {
    if is_visible(player) {
        push("news", event, &serde_json::json!({ "name": name(player) }));
    }
}

/// Tells the status page how many are online, and every visitor who comes later.
fn count() {
    let data = serde_json::json!({ "online": visible().len() });
    let _ = Live::channel("public").retain_event("online", &data.to_string());
}

/// Sends to the open pages; without Soul2Web there are none.
fn push(channel: &str, event: &str, data: &serde_json::Value) {
    let live = Live::channel(channel);
    let _ = if event.is_empty() {
        live.text(&data.to_string())
    } else {
        live.event(event, &data.to_string())
    };
}

fn greet(demo: &Demo, player: Uuid) -> Result<()> {
    let options = demo.options().clone();
    if !options.greet {
        return Ok(());
    }
    let color = TextColor::parse(&options.color).unwrap_or(TextColor::WHITE);
    let text = options.greeting.replace("{player}", &name(player));
    // Placeholders of other plugins work when a placeholder API is installed.
    let text = services::resolve_placeholders(Some(player), &text).unwrap_or(text);
    let delay = u64::try_from(options.delay).unwrap_or(0) * 20;
    scheduler::run_on(Owner::of_entity(player), delay.max(1), move |_| {
        let line = Component::text(text).color(color);
        if options.style == "actionbar" {
            Player::new(player).action_bar(line)
        } else {
            Player::new(player).send(line)
        }
    })?;
    Ok(())
}

pub fn register(load: &mut Load<Demo, Concurrent>) -> Result<()> {
    // Soul2Web forgets what it kept when it stops: a new one is told the state again.
    load.on::<event::PluginApiAdded>().handle(|_, _, e| {
        if e.name() == "soul2web" {
            scheduler::run_on(Owner::Global, 1, |_| {
                count();
                Ok(())
            })?;
        }
        Ok(())
    })?;
    load.on::<event::PlayerJoin>().handle(|demo, _, e| {
        let player = e.player();
        // A second later, so that a vanish plugin had the time to hide the player.
        scheduler::run_on(Owner::of_entity(player), 20, move |_| {
            announce("join", player);
            count();
            Ok(())
        })?;
        greet(demo, player)
    })?;
    load.on::<event::PlayerLeave>().handle(|_, _, e| {
        announce("leave", e.player());
        // Once the player is gone.
        scheduler::run_on(Owner::Global, 1, |_| {
            count();
            Ok(())
        })?;
        Ok(())
    })?;
    // Late, and only what was not cancelled: a muted player is not heard on the web either.
    load.on::<event::PlayerChat>()
        .priority(Priority::HIGHEST)
        .ignore_cancelled()
        .handle(|_, _, e| {
            let line = serde_json::json!({ "from": e.name(), "text": e.text() });
            push("chat", "", &line);
            Ok(())
        })?;
    load.command(
        Command::<Demo, Concurrent>::literal("demo")
            .executes(|_, _, inv| {
                let player = inv.player()?;
                let sent = send_link(player.uuid(), "/")?;
                Ok(i32::from(sent))
            })
            // A link that opens this plugin only, also for the console.
            .then(
                Command::literal("editor")
                    .requires("soul2web-demo.web")
                    .executes(|_, _, inv| Ok(i32::from(send_editor(inv, "")?))),
            ),
    )
}
