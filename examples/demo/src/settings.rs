//! Level 1: the settings form, and where its values are kept.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use soul2web_api::prelude::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub greet: bool,
    pub greeting: String,
    pub color: String,
    pub style: String,
    pub delay: i64,
    pub tips: Vec<String>,
    pub motto: String,
    /// Never leaves the server.
    pub api_key: String,
    pub database: String,
    /// A status page on a port of its own.
    pub public_page: bool,
    pub port: u16,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            greet: true,
            greeting: "Welcome back, {player}!".to_owned(),
            color: "#5b9dff".to_owned(),
            style: "chat".to_owned(),
            delay: 2,
            tips: vec![
                "Type /web to manage the server in your browser.".to_owned(),
                "Settings are saved at once.".to_owned(),
            ],
            motto: String::new(),
            api_key: String::new(),
            database: "file".to_owned(),
            public_page: false,
            port: 7180,
        }
    }
}

impl Options {
    pub fn form(&self) -> Settings {
        Settings::new()
            .section(Label::from("Welcome").de("Begrüßung"))
            .description(
                Label::from("What players see when they join.")
                    .de("Was Spieler beim Beitreten sehen."),
            )
            .field(
                Field::toggle("greet", Label::from("Greet players").de("Spieler begrüßen"))
                    .value(self.greet),
            )
            .field(
                Field::text("greeting", Label::from("Greeting").de("Begrüßung"))
                    .help(Label::from("{player} is the name.").de("{player} ist der Name."))
                    .max_length(100)
                    .required()
                    .value(self.greeting.as_str()),
            )
            .field(
                Field::color("color", Label::from("Colour").de("Farbe")).value(self.color.as_str()),
            )
            .field(
                Field::choice("style", Label::from("Shown as").de("Anzeige"))
                    .option("chat", Label::from("Chat message").de("Chatnachricht"))
                    .option("actionbar", Label::from("Action bar").de("Aktionsleiste"))
                    .value(self.style.as_str()),
            )
            .field(
                Field::integer(
                    "delay",
                    Label::from("Delay (seconds)").de("Wartezeit (Sekunden)"),
                )
                .range(0, 30)
                .value(self.delay),
            )
            .section(Label::from("Tips and texts").de("Tipps und Texte"))
            .field(
                Field::list("tips", Label::from("Tips").de("Tipps"))
                    .help(Label::from("One per line.").de("Eine pro Zeile."))
                    .value(self.tips.clone()),
            )
            .field(
                Field::multiline("motto", Label::from("Motto").de("Motto"))
                    .placeholder("…")
                    .value(self.motto.as_str()),
            )
            .section(Label::from("Status page").de("Statusseite"))
            .description(
                Label::from("For everybody, without a login, on a port of its own.")
                    .de("Für alle, ohne Anmeldung, auf einem eigenen Port."),
            )
            .field(
                Field::toggle(
                    "public_page",
                    Label::from("Status page on its own port").de("Statusseite auf eigenem Port"),
                )
                .value(self.public_page),
            )
            .field(
                Field::integer("port", Label::from("Port").de("Port"))
                    .range(1024, 65535)
                    .value(i64::from(self.port)),
            )
            .section(Label::from("Advanced").de("Erweitert"))
            .field(
                Field::secret("api_key", Label::from("API key").de("API-Schlüssel"))
                    .help(
                        Label::from("Stored on the server, never shown.")
                            .de("Bleibt auf dem Server und wird nie angezeigt."),
                    )
                    .is_set(!self.api_key.is_empty()),
            )
            .field(
                Field::choice("database", Label::from("Storage").de("Speicher"))
                    .option("file", Label::from("File").de("Datei"))
                    .option("memory", Label::from("Memory").de("Arbeitsspeicher"))
                    .restart()
                    .value(self.database.as_str()),
            )
    }

    /// Takes over what changed. Soul2Web has checked types and bounds already.
    pub fn apply(&mut self, values: &Values) -> Saved {
        if values
            .text("greeting")
            .is_some_and(|g| !g.contains("{player}"))
        {
            return Saved::invalid(
                "greeting",
                Label::from("Must name the player: {player}.")
                    .de("Muss den Spieler nennen: {player}."),
            );
        }
        let text = |key: &str, into: &mut String| {
            if let Some(value) = values.text(key) {
                value.clone_into(into);
            }
        };
        text("greeting", &mut self.greeting);
        text("color", &mut self.color);
        text("style", &mut self.style);
        text("motto", &mut self.motto);
        text("api_key", &mut self.api_key);
        text("database", &mut self.database);
        self.greet = values.bool("greet").unwrap_or(self.greet);
        self.delay = values.int("delay").unwrap_or(self.delay);
        self.public_page = values.bool("public_page").unwrap_or(self.public_page);
        let port = values.int("port").and_then(|p| u16::try_from(p).ok());
        self.port = port.unwrap_or(self.port);
        if let Some(tips) = values.list("tips") {
            self.tips = tips.to_vec();
        }
        Saved::done()
    }
}

pub fn load(path: &PathBuf) -> Options {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save(path: &PathBuf, options: &Options) -> std::io::Result<()> {
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, serde_json::to_vec_pretty(options)?)?;
    std::fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use soul2web_api::Value;

    #[test]
    fn a_greeting_has_to_name_the_player() {
        let mut options = Options::default();
        let mut values = Values::default();
        values
            .0
            .insert("greeting".into(), Value::Text("Hi!".into()));
        assert!(!options.apply(&values).errors.is_empty());
        values
            .0
            .insert("greeting".into(), Value::Text("Hi {player}".into()));
        values.0.insert("delay".into(), Value::Int(9));
        assert!(options.apply(&values).errors.is_empty());
        assert_eq!(
            (options.greeting.as_str(), options.delay),
            ("Hi {player}", 9)
        );
    }
}
