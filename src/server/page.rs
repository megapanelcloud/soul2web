//! What a browser sees instead of a plugin's page: in the look of the web interface, light or
//! dark, in English or German. The pages stand on their own, as an address of a plugin's own
//! serves nothing of Soul2Web, and they name no plugin.

use hyper::{Response, StatusCode};

use super::body::{Body, header, own, text};

/// Why there is no page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Gone,
    Busy,
    Timeout,
    Failed,
    Closed,
    Login,
    NotFound,
    Forbidden,
    Untrusted,
    OtherSite,
    OtherPlugin,
    BadPath,
    NotAllowed,
}

impl Notice {
    fn status(self) -> StatusCode {
        match self {
            Notice::Gone | Notice::NotFound => StatusCode::NOT_FOUND,
            Notice::Busy | Notice::Closed => StatusCode::SERVICE_UNAVAILABLE,
            Notice::Timeout => StatusCode::GATEWAY_TIMEOUT,
            Notice::Failed => StatusCode::BAD_GATEWAY,
            Notice::Login => StatusCode::UNAUTHORIZED,
            Notice::Forbidden | Notice::Untrusted | Notice::OtherSite | Notice::OtherPlugin => {
                StatusCode::FORBIDDEN
            }
            Notice::BadPath => StatusCode::BAD_REQUEST,
            Notice::NotAllowed => StatusCode::METHOD_NOT_ALLOWED,
        }
    }

    /// The heading and what to do, in English or German.
    fn words(self, german: bool) -> (&'static str, &'static str) {
        let (en, de) = match self {
            Notice::Gone => (
                ("Not available", "This page is not there any more."),
                ("Nicht verfügbar", "Diese Seite gibt es nicht mehr."),
            ),
            Notice::Busy => (
                ("Busy", "Too much at once. Try again in a moment."),
                (
                    "Beschäftigt",
                    "Gerade ist zu viel los. Versuche es gleich noch einmal.",
                ),
            ),
            Notice::Timeout => (
                (
                    "No answer",
                    "The page did not answer in time. Try again in a moment.",
                ),
                (
                    "Keine Antwort",
                    "Die Seite hat nicht rechtzeitig geantwortet. Versuche es gleich noch einmal.",
                ),
            ),
            Notice::Failed => (
                ("Something went wrong", "The server log says why."),
                ("Etwas ist schiefgegangen", "Das Serverlog nennt den Grund."),
            ),
            Notice::Closed => (
                ("Not there right now", "Try again in a moment."),
                ("Gerade nicht erreichbar", "Versuche es gleich noch einmal."),
            ),
            Notice::Login => (
                ("Log in first", "Type /web in the game and open the link."),
                (
                    "Bitte erst anmelden",
                    "Gib im Spiel /web ein und öffne den Link.",
                ),
            ),
            Notice::NotFound => (
                ("Not found", "There is nothing at this address."),
                ("Nicht gefunden", "Unter dieser Adresse gibt es nichts."),
            ),
            Notice::Forbidden => (
                ("No access", "You may not use this page."),
                ("Kein Zugriff", "Du darfst diese Seite nicht benutzen."),
            ),
            Notice::Untrusted => (
                (
                    "Page not trusted",
                    "List this sandboxed plugin under “trusted” in config.toml.",
                ),
                (
                    "Seite nicht vertraut",
                    "Trage dieses Sandbox-Plugin in config.toml unter „trusted“ ein.",
                ),
            ),
            Notice::OtherSite => (
                ("Refused", "The request came from another site."),
                ("Abgelehnt", "Die Anfrage kam von einer anderen Seite."),
            ),
            Notice::OtherPlugin => (
                (
                    "Not part of this editor",
                    "This editor opens one plugin only.",
                ),
                (
                    "Gehört nicht zu diesem Editor",
                    "Dieser Editor öffnet nur ein Plugin.",
                ),
            ),
            Notice::BadPath => (
                ("Bad address", "This address cannot be read."),
                ("Ungültige Adresse", "Diese Adresse lässt sich nicht lesen."),
            ),
            Notice::NotAllowed => (
                ("Not allowed", "This page cannot be changed that way."),
                ("Nicht erlaubt", "So lässt sich diese Seite nicht ändern."),
            ),
        };
        if german { de } else { en }
    }
}

/// The answer as scripts and other programs read it: a line of English. [`dress`] makes a
/// page of it for a browser that shows it to somebody.
pub fn notice(notice: Notice) -> Response<Body> {
    let mut response = text(notice.status(), notice.words(false).1);
    response.extensions_mut().insert(notice);
    response
}

/// Whether the reader prefers German, by the first language of `Accept-Language`.
fn german(language: Option<&str>) -> bool {
    language.is_some_and(|all| {
        let first = all.split([',', ';']).next().unwrap_or("").trim();
        let primary = first.split('-').next().unwrap_or("");
        primary.eq_ignore_ascii_case("de")
    })
}

/// The colours and shapes of `web/plugin.css`, as far as such a page needs them.
const STYLE: &str = "\
:root{color-scheme:light dark;--bg:#f2f2f7;--surface:#fff;--text:#1c1c1e;--muted:#55555b}\
@media(prefers-color-scheme:dark){:root{--bg:#000;--surface:#1c1c1e;--text:#f5f5f7;\
--muted:#aeaeb4}}\
body{margin:0;min-height:100vh;display:grid;place-items:center;padding:1rem;box-sizing:border-box;\
background:var(--bg);color:var(--text);\
font:.9375rem/1.45 -apple-system,BlinkMacSystemFont,system-ui,\"Segoe UI\",Roboto,sans-serif}\
main{background:var(--surface);border-radius:.875rem;padding:2rem 1.5rem;max-width:24rem;\
width:100%;text-align:center;box-sizing:border-box}\
h1{font-size:1.375rem;line-height:1.3;margin:0 0 .5rem}p{margin:0;color:var(--muted)}";

fn page(notice: Notice, german: bool) -> String {
    let (title, words) = notice.words(german);
    let lang = if german { "de" } else { "en" };
    format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title}</title><style>{STYLE}</style></head>\
         <body><main><h1>{title}</h1><p>{words}</p></main></body></html>"
    )
}

/// Turns a [`notice`] into a page for a browser that asked for one (`Accept`), in the language
/// it prefers. Every other answer stays as it is.
pub fn dress(
    response: Response<Body>,
    accept: Option<&str>,
    language: Option<&str>,
) -> Response<Body> {
    let Some(&notice) = response.extensions().get::<Notice>() else {
        return response;
    };
    if !accept.is_some_and(|a| a.contains("text/html")) {
        return response;
    }
    let body = page(notice, german(language));
    let mut dressed = own(notice.status(), "text/html; charset=utf-8", body);
    dressed.headers_mut().remove("content-security-policy");
    header(
        &mut dressed,
        "content-security-policy",
        "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'",
    );
    // Such as what the answer had of its own.
    for name in ["allow", "retry-after"] {
        if let Some(value) = response.headers().get(name) {
            dressed.headers_mut().insert(name, value.clone());
        }
    }
    dressed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_language_counts() {
        assert!(german(Some("de-DE,de;q=0.9,en;q=0.8")));
        assert!(german(Some("de")));
        assert!(!german(Some("en-US,de;q=0.9")));
        assert!(!german(Some("den")) && !german(None));
    }

    #[test]
    fn a_browser_gets_a_page_and_a_script_a_line() {
        let html = Some("text/html,application/xhtml+xml");
        let shown = dress(notice(Notice::Busy), html, Some("de"));
        assert_eq!(shown.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(shown.headers()["content-type"], "text/html; charset=utf-8");
        let plain = dress(notice(Notice::Busy), Some("*/*"), Some("de"));
        assert_eq!(plain.headers()["content-type"], "text/plain; charset=utf-8");
        let other = dress(text(StatusCode::OK, "x"), html, None);
        assert_eq!(other.headers()["content-type"], "text/plain; charset=utf-8");
        assert!(page(Notice::Busy, true).contains("<h1>Beschäftigt</h1>"));
    }
}
