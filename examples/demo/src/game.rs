//! The game's side: greeting players, `/demo` and what goes to the web page.

use soul2web_api::{Live, send_link};
use soulshale_plugin::{
    Command, Component, Concurrent, Load, Owner, Player, Result, TextColor, Uuid, event, scheduler,
    services,
};

use crate::Demo;

fn name(player: Uuid) -> String {
    Player::new(player).name().unwrap_or_default()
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
    load.on::<event::PlayerJoin>().handle(|demo, _, e| {
        let player = e.player();
        push("news", "join", &serde_json::json!({ "name": name(player) }));
        greet(demo, player)
    })?;
    load.on::<event::PlayerLeave>().handle(|_, _, e| {
        push(
            "news",
            "leave",
            &serde_json::json!({ "name": name(e.player()) }),
        );
        Ok(())
    })?;
    load.on::<event::PlayerChat>().handle(|_, _, e| {
        let line = serde_json::json!({ "from": e.name(), "text": e.text() });
        push("chat", "", &line);
        Ok(())
    })?;
    load.command(
        Command::<Demo, Concurrent>::literal("demo").executes(|_, _, inv| {
            let player = inv.player()?;
            let sent = send_link(player.uuid(), "/")?;
            Ok(i32::from(sent))
        }),
    )
}
