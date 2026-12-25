//! What the plugin says: translated for players, in English for the console.

use soulshale_plugin::{
    ClickEvent, Component, HoverEvent, Player, TextColor, Uuid, info, translations, warn,
};

/// The plugin's colours.
pub const ACCENT: &str = "#5b9dff";
pub const PLAIN: &str = "gray";
pub const VALUE: &str = "white";
pub const ERROR: &str = "#ff6b6b";

fn colour(name: &str) -> TextColor {
    // The names above are all colours.
    TextColor::parse(name).unwrap_or(TextColor::WHITE)
}

/// A translated line in a colour, its values in white.
pub fn line(name: &str, key: &str, values: &[&str]) -> Component {
    let values = values
        .iter()
        .map(|v| Component::text(*v).color(colour(VALUE)));
    Component::translatable(format!("soul2web.{key}"))
        .color(colour(name))
        .args(values)
}

fn english(key: &str, values: &[&str]) -> String {
    let full = format!("soul2web.{key}");
    let mut text = translations::pattern(&full, "en_us").unwrap_or(full);
    for value in values {
        text = text.replacen("%s", value, 1);
    }
    text
}

fn deliver(to: Uuid, text: Component) -> bool {
    Player::new(to)
        .send(text)
        .inspect_err(|e| warn!("a message cannot be sent: {e}"))
        .is_ok()
}

/// Says a translated line to a player, or to the console (`None`).
pub fn say(to: Option<Uuid>, name: &str, key: &str, values: &[&str]) {
    match to {
        Some(to) => {
            deliver(to, line(name, key, values));
        }
        None => info!("{}", english(key, values)),
    }
}

/// A line followed by a button with its explanation on hover.
fn with_button(to: Uuid, text: Component, key: &str, click: ClickEvent, hover: Component) -> bool {
    let button = line(ACCENT, key, &[])
        .bold()
        .click(click)
        .hover(HoverEvent::ShowText(Box::new(hover)));
    deliver(to, text.append(Component::text(" ")).append(button))
}

/// A line with a button that opens `url`.
pub fn link(to: Uuid, key: &str, values: &[&str], url: &str, minutes: u64) -> bool {
    let open = ClickEvent::OpenUrl(url.to_owned());
    let hover = line(PLAIN, "link.hover", &[&minutes.to_string()]);
    with_button(to, line(PLAIN, key, values), "link.button", open, hover)
}

/// Says that an editor was opened, with a button that disconnects it; `late` when the player
/// could not be told at once.
pub fn connected(to: Uuid, title: &str, plugin: &str, late: bool) {
    let disconnect = ClickEvent::RunCommand(format!("/web disconnect {plugin}"));
    let hover = line(PLAIN, "editor.disconnect-hover", &[]);
    let key = if late {
        "editor.opened-before"
    } else {
        "editor.connected"
    };
    let text = line(PLAIN, key, &[title]);
    with_button(to, text, "editor.disconnect", disconnect, hover);
}

/// Says that a browser logged in to all of Soul2Web, with a button that ends the player's
/// sessions; `late` when the player could not be told at once.
pub fn signed_in(to: Uuid, late: bool) {
    let logout = ClickEvent::RunCommand("/web logout".to_owned());
    let hover = line(PLAIN, "login.disconnect-hover", &[]);
    let key = if late {
        "login.signed-in-before"
    } else {
        "login.signed-in"
    };
    let text = line(PLAIN, key, &[]);
    with_button(to, text, "editor.disconnect", logout, hover);
}
