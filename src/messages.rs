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

/// A line with a button that opens `url`.
pub fn link(to: Uuid, key: &str, url: &str, minutes: u64) -> bool {
    let button = line(ACCENT, "link.button", &[])
        .bold()
        .click(ClickEvent::OpenUrl(url.to_owned()))
        .hover(HoverEvent::ShowText(Box::new(line(
            PLAIN,
            "link.hover",
            &[&minutes.to_string()],
        ))));
    deliver(
        to,
        line(PLAIN, key, &[])
            .append(Component::text(" "))
            .append(button),
    )
}
