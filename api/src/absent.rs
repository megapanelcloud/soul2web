//! A server without a fitting Soul2Web: the log says it once, and whoever asks for the web page
//! is told. The rest of the plugin runs as usual. Nothing is said while the plugin's web
//! interface is switched off in its own config.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use soulshale_plugin::calls::{Data, PluginApi};
use soulshale_plugin::prelude::Result;
use soulshale_plugin::{
    Component, Invocation, Owner, Player, Sender, Text, TextColor, Uuid, data_dir, plugins,
    scheduler, translations, warn,
};

use crate::label::Label;
use crate::protocol::{HOST_API, VERSION, host_function};

/// Ticks after loading until it is looked: by then every plugin is loaded and enabled, whatever
/// the order.
const AFTER: u64 = 100;
const SOURCE: &str = "https://github.com/megapanelcloud/soul2web";

/// What `send_link` tells a player, when the plugin brings no words of its own.
pub(crate) fn usual_text() -> Label {
    Label::from("The web page is off: this server needs a current Soul2Web for it.")
        .de("Die Weboberfläche ist aus: Dafür braucht der Server ein aktuelles Soul2Web.")
}

/// What is known of this plugin's web interface.
static STATE: Mutex<State> = Mutex::new(State::new());

struct State {
    /// The plugin's own config switches its web interface off.
    off: bool,
    /// The look after the start is over.
    looked: bool,
    /// Set by [`watch`].
    watched: Option<Watched>,
}

#[derive(Clone)]
struct Watched {
    /// The translation key of this plugin's text.
    key: String,
    /// The text in English, for the console.
    english: String,
    needs: String,
    /// Soul2Web's files were there at the start.
    there: bool,
    /// The plugin has an address of its own.
    address: bool,
}

impl State {
    const fn new() -> State {
        State {
            off: false,
            looked: false,
            watched: None,
        }
    }

    /// Whether to look again: it is switched on after the look that passed over it.
    fn switch(&mut self, wanted: bool) -> bool {
        let again = wanted && self.off && self.looked;
        self.off = !wanted;
        again
    }

    /// What the look after the start goes by: nothing while it is off.
    fn look(&mut self) -> Option<Watched> {
        self.looked = true;
        self.watched.clone().filter(|_| !self.off)
    }
}

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why the web interface is not as the plugin needs it.
#[derive(Debug, PartialEq, Eq)]
enum Problem {
    Missing,
    /// Installed, but it offers nothing: disabled, or it did not start.
    Off,
    TooOld(String),
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let plain = version.split(['-', '+']).next()?;
    let mut parts = plain.split('.').map(|part| part.parse().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

/// A release package, such as `soul2web-0.2.0.soul`, and not one of a plugin named after it.
fn is_package(file: &str) -> bool {
    let rest = file
        .strip_prefix(HOST_API)
        .and_then(|rest| rest.strip_suffix(".soul"));
    rest.is_some_and(|rest| {
        rest.is_empty()
            || rest
                .strip_prefix('-')
                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
    })
}

/// Whether Soul2Web lies in the server's `plugins` folder. A disabled plugin is not listed by
/// the server, so this is how it differs from a missing one.
fn lies_in(plugins: &Path) -> bool {
    let package = |entry: std::io::Result<std::fs::DirEntry>| {
        entry.is_ok_and(|e| e.file_name().to_str().is_some_and(is_package))
    };
    plugins.join(HOST_API).join("plugin.toml").is_file()
        || std::fs::read_dir(plugins).is_ok_and(|mut entries| entries.any(package))
}

/// `reachable`: it answers. `installed`: the version the server lists, if it does. `there`: its
/// files are.
fn judge(reachable: bool, installed: Option<&str>, there: bool, needs: &str) -> Option<Problem> {
    match installed {
        None if !reachable && !there => Some(Problem::Missing),
        _ if !reachable => Some(Problem::Off),
        Some(version) if numbers(version)? < numbers(needs)? => {
            Some(Problem::TooOld(version.to_owned()))
        }
        _ => None,
    }
}

fn line(problem: &Problem, needs: &str, address: bool) -> String {
    let (why, what) = match problem {
        Problem::Missing => (
            "is off because Soul2Web is not installed".to_owned(),
            format!("Put Soul2Web {needs} or newer into plugins/ and restart"),
        ),
        Problem::Off => (
            "is off because Soul2Web is switched off or did not start".to_owned(),
            "Switch it on (soulshale plugins enable soul2web), or see what it logged".to_owned(),
        ),
        Problem::TooOld(version) if address => (
            format!(
                "is off on its own address and not complete below /web because Soul2Web \
                 {version} is too old"
            ),
            format!("Put Soul2Web {needs} or newer into plugins/ and restart"),
        ),
        Problem::TooOld(version) => (
            format!("is not complete because Soul2Web {version} is too old"),
            format!("Put Soul2Web {needs} or newer into plugins/ and restart"),
        ),
    };
    format!("the web interface {why}. {what}. Everything else works. {SOURCE}")
}

fn look() {
    let Some(watched) = state().look() else {
        return;
    };
    let host = PluginApi::new(HOST_API, VERSION);
    let none = Data::Fields(Default::default());
    let reachable = host.try_call_from_thread(host_function::INFO, none).is_ok();
    let listed = plugins().unwrap_or_default();
    let installed = listed.iter().find(|(id, _)| id == HOST_API);
    let installed = installed.map(|(_, version)| version.as_str());
    let needs = &watched.needs;
    if let Some(problem) = judge(reachable, installed, watched.there, needs) {
        warn!("{}", line(&problem, needs, watched.address));
    }
}

fn look_in(ticks: u64) -> Result<()> {
    scheduler::run_on(Owner::Global, ticks, |_| {
        look();
        Ok(())
    })?;
    Ok(())
}

/// Says whether the plugin's own config has its web interface switched on; on by default. While
/// it is off, neither the log nor a player hears that Soul2Web is missing, switched off or too
/// old. Call it again after the config was read again, from any thread. In `load`,
/// [`Web::wanted`](crate::Web::wanted) does the same.
pub fn set_wanted(wanted: bool) {
    let again = state().switch(wanted);
    if again && let Err(e) = look_in(1) {
        warn!("a missing Soul2Web will not be reported: {e}");
    }
}

/// Registers the plugin's text and looks once, after the start, whether Soul2Web is there.
pub(crate) fn watch(
    id: &str,
    text: &Label,
    needs: String,
    wanted: bool,
    address: bool,
) -> Result<()> {
    let key = format!("{id}.soul2web-off");
    let others = text.other.iter().map(|(code, t)| (code.as_str(), t));
    for (code, words) in [("en_us", &text.text)].into_iter().chain(others) {
        translations::register(code, &json_of(&key, &words.replace('%', "%%")))?;
    }
    // Read now: files are not read on the server's ticks.
    let there = data_dir().is_ok_and(|own| own.parent().is_some_and(lies_in));
    let mut state = state();
    state.off = !wanted;
    state.looked = false;
    state.watched = Some(Watched {
        key,
        english: text.text.clone(),
        needs,
        there,
        address,
    });
    drop(state);
    look_in(AFTER)
}

/// `{"<key>": "<text>"}`, escaped.
fn json_of(key: &str, text: &str) -> String {
    let quoted = |s: &str| {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' | '\\' => out.extend(['\\', c]),
                c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    };
    format!("{{{}: {}}}", quoted(key), quoted(text))
}

/// Tells a player, in their language, that there is no web page; nothing while the plugin's
/// web interface is off.
pub(crate) fn tell(player: Uuid) -> Result<()> {
    let state = state();
    if state.off {
        return Ok(());
    }
    let key = state.watched.as_ref().map(|w| w.key.clone());
    drop(state);
    let line = match key {
        Some(key) => Component::translatable(key),
        None => Component::text(usual_text().text),
    };
    Player::new(player).send(line.color(TextColor::RED))
}

/// [`tell`] for whoever ran a command: the console reads it in English.
pub(crate) fn answer(inv: &Invocation<'_>) -> Result<()> {
    if let Sender::Player(player) = inv.sender() {
        return tell(player);
    }
    let state = state();
    if state.off {
        return Ok(());
    }
    let english = state.watched.as_ref().map(|w| w.english.clone());
    drop(state);
    inv.reply(&Text::from(english.unwrap_or_else(|| usual_text().text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_wrong_with_the_server() {
        let ask = |reachable, installed| judge(reachable, installed, false, "0.2.0");
        assert_eq!(ask(false, None), Some(Problem::Missing));
        assert_eq!(judge(false, None, true, "0.2.0"), Some(Problem::Off));
        assert_eq!(ask(false, Some("0.2.0")), Some(Problem::Off));
        assert_eq!(
            ask(true, Some("0.1.1")),
            Some(Problem::TooOld("0.1.1".to_owned()))
        );
        assert_eq!(ask(true, Some("0.2.0")), None);
        assert_eq!(ask(true, Some("0.10.0-rc.1")), None);
        // Offered by something the list does not name, or with a version nobody can read.
        assert_eq!(ask(true, None), None);
        assert_eq!(ask(true, Some("dev")), None);
    }

    #[test]
    fn its_package_is_known_by_name() {
        assert!(is_package("soul2web-0.2.0.soul") && is_package("soul2web.soul"));
        for other in [
            "soul2web-demo-0.2.0.soul",
            "soul2web-0.2.0.zip",
            "soul2web2.soul",
        ] {
            assert!(!is_package(other), "{other}");
        }
    }

    #[test]
    fn the_line_says_what_to_do() {
        let missing = line(&Problem::Missing, "0.2.0", false);
        assert!(missing.contains("not installed. Put Soul2Web 0.2.0 or newer into plugins/"));
        assert!(missing.contains("Everything else works."));
        assert!(line(&Problem::Off, "0.2.0", false).contains("switched off"));
        let old = Problem::TooOld("0.1.1".to_owned());
        assert!(line(&old, "0.2.0", false).contains("0.1.1 is too old"));
        let own = line(&old, "0.2.0", true);
        assert!(own.contains("off on its own address") && own.contains("0.1.1 is too old"));
    }

    #[test]
    fn a_web_interface_switched_off_is_not_reported() {
        let mut state = State::new();
        state.watched = Some(Watched {
            key: "k".to_owned(),
            english: "e".to_owned(),
            needs: "0.2.0".to_owned(),
            there: false,
            address: false,
        });
        // Off before the look after the start: it passes over it, and switching on looks.
        assert!(!state.switch(false));
        assert!(state.look().is_none());
        assert!(!state.switch(false));
        assert!(state.switch(true));
        assert!(state.look().is_some());
        // On already, or off again: nothing to look for.
        assert!(!state.switch(true));
        assert!(!state.switch(false));
        // Switched on before the look: that one is still to come.
        let mut early = State::new();
        assert!(!early.switch(false) && !early.switch(true));
    }

    #[test]
    fn a_text_stays_a_json_string() {
        let json = json_of("k", "a \"b\" \\ c\n");
        assert_eq!(json, r#"{"k": "a \"b\" \\ c\u000a"}"#);
    }
}
