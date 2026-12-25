//! One-time login links and sessions.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use tokio::sync::watch;

/// Unused links one user may have at once; the oldest is given up.
const LINKS_PER_USER: usize = 3;
/// Sessions one user may have at once; the one unused longest is given up.
const SESSIONS_PER_USER: usize = 8;
/// Sessions of everybody.
const SESSIONS: usize = 512;

/// A random token that cannot be guessed, as 64 hex digits.
pub fn token() -> Option<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Who a link or a session belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Who {
    /// The player's UUID; `None` for the console.
    pub uuid: Option<u128>,
    pub name: String,
}

struct Link {
    who: Who,
    path: String,
    editor: Option<String>,
    command: String,
    expires: Instant,
}

#[derive(Clone, Debug)]
pub struct Session {
    /// Names the session in the list; it is not the secret.
    pub id: u64,
    pub who: Who,
    /// The only plugin this session opens; `None` for one of all of Soul2Web.
    pub editor: Option<String>,
    /// The command that handed out its editor link, without `/`; empty when unknown.
    pub command: String,
    pub created: Instant,
    pub used: Instant,
    pub address: String,
    pub agent: String,
}

/// How long sessions live: unused, and at all.
#[derive(Clone, Copy, Debug)]
pub struct Lifetime {
    pub idle: Duration,
    pub at_most: Duration,
}

impl Session {
    fn alive(&self, now: Instant, life: Lifetime) -> bool {
        now.saturating_duration_since(self.used) < life.idle
            && now.saturating_duration_since(self.created) < life.at_most
    }
}

#[derive(Default)]
pub struct Auth {
    links: HashMap<String, Link>,
    sessions: HashMap<String, Session>,
    last_id: u64,
    /// Told whenever sessions end.
    ends: watch::Sender<()>,
    /// The logins of a player that the player has not heard of: the plugin of an editor,
    /// `None` for one of all of Soul2Web.
    unheard: HashMap<u128, BTreeSet<Option<String>>>,
}

impl Auth {
    /// A link that works once until `now + valid`, opening `path`. With `editor` it logs in to
    /// that plugin only, and the user's earlier editor of it ends: link and session.
    pub fn link(
        &mut self,
        who: Who,
        path: &str,
        editor: Option<&str>,
        now: Instant,
        valid: Duration,
    ) -> Option<String> {
        self.links.retain(|_, link| link.expires > now);
        match editor {
            Some(plugin) => {
                self.revoke_editor(who.uuid, plugin);
            }
            None => self.drop_oldest_link(who.uuid),
        }
        let token = token()?;
        let link = Link {
            who,
            path: path.to_owned(),
            editor: editor.map(str::to_owned),
            command: String::new(),
            expires: now + valid,
        };
        self.links.insert(token.clone(), link);
        Some(token)
    }

    /// Notes the command that handed out a link.
    pub fn name_command(&mut self, link: &str, command: &str) {
        if let Some(link) = self.links.get_mut(link) {
            link.command = command.to_owned();
        }
    }

    /// Changes whenever sessions end: what stays open for one looks again then.
    pub fn ends(&self) -> watch::Receiver<()> {
        self.ends.subscribe()
    }

    /// Ends the sessions `keep` refuses; how many ended.
    fn retain(&mut self, keep: impl Fn(&str, &Session) -> bool) -> usize {
        let before = self.sessions.len();
        self.sessions.retain(|secret, s| keep(secret, s));
        let ended = before - self.sessions.len();
        if ended > 0 {
            self.ends.send_replace(());
        }
        ended
    }

    /// Makes room for one more link to all of Soul2Web.
    fn drop_oldest_link(&mut self, uuid: Option<u128>) {
        let mut own: Vec<(Instant, String)> = self
            .links
            .iter()
            .filter(|(_, link)| link.who.uuid == uuid && link.editor.is_none())
            .map(|(token, link)| (link.expires, token.clone()))
            .collect();
        own.sort();
        let surplus = (own.len() + 1).saturating_sub(LINKS_PER_USER);
        for (_, old) in own.into_iter().take(surplus) {
            self.links.remove(&old);
        }
    }

    /// Spends a link where it belongs (`editor`; elsewhere it stays unused): the new session's
    /// secret and the session, and where the link leads.
    pub fn redeem(
        &mut self,
        link: &str,
        editor: Option<&str>,
        now: Instant,
        life: Lifetime,
        address: &str,
        agent: &str,
    ) -> Option<(String, Session, String)> {
        if self.links.get(link)?.editor.as_deref() != editor {
            return None;
        }
        let link = self.links.remove(link).filter(|l| l.expires > now)?;
        self.retain(|_, s| s.alive(now, life));
        let user = link.who.uuid;
        // Editors are one per plugin and push no login out.
        if link.editor.is_none() {
            self.drop_oldest(
                |s| s.who.uuid == user && s.editor.is_none(),
                SESSIONS_PER_USER,
            );
        }
        self.drop_oldest(|_| true, SESSIONS);
        let secret = token()?;
        self.last_id += 1;
        if let Some(player) = link.who.uuid {
            let news = self.unheard.entry(player).or_default();
            news.insert(link.editor.clone());
        }
        let session = Session {
            id: self.last_id,
            who: link.who,
            editor: link.editor,
            command: link.command,
            created: now,
            used: now,
            address: address.to_owned(),
            agent: agent.chars().take(200).collect(),
        };
        self.sessions.insert(secret.clone(), session.clone());
        Some((secret, session, link.path))
    }

    /// Makes room for one more among those `which` names.
    fn drop_oldest(&mut self, which: impl Fn(&Session) -> bool, most: usize) {
        let mut found: Vec<(Instant, String)> = self
            .sessions
            .iter()
            .filter(|(_, s)| which(s))
            .map(|(secret, s)| (s.used, secret.clone()))
            .collect();
        found.sort();
        let surplus = (found.len() + 1).saturating_sub(most);
        let old: Vec<String> = found.into_iter().take(surplus).map(|(_, s)| s).collect();
        self.retain(|secret, _| !old.iter().any(|o| o == secret));
    }

    /// The session of a secret, if it is still valid; `touch` counts as use.
    pub fn session(
        &mut self,
        secret: &str,
        now: Instant,
        life: Lifetime,
        touch: bool,
    ) -> Option<Session> {
        let session = self.sessions.get_mut(secret)?;
        if !session.alive(now, life) {
            self.retain(|other, _| other != secret);
            return None;
        }
        if touch {
            session.used = now;
        }
        Some(session.clone())
    }

    /// The sessions of a user, or of everybody with `None`, newest first.
    pub fn sessions(&self, user: Option<&Who>, now: Instant, life: Lifetime) -> Vec<Session> {
        let mut list: Vec<Session> = self
            .sessions
            .values()
            .filter(|s| s.alive(now, life) && user.is_none_or(|u| s.who.uuid == u.uuid))
            .cloned()
            .collect();
        list.sort_by_key(|s| std::cmp::Reverse(s.id));
        list
    }

    /// Whether a player has a session or a link that still works.
    pub fn has_access(&self, uuid: u128, now: Instant, life: Lifetime) -> bool {
        let uuid = Some(uuid);
        self.sessions
            .values()
            .any(|s| s.who.uuid == uuid && s.alive(now, life))
            || self
                .links
                .values()
                .any(|l| l.who.uuid == uuid && l.expires > now)
    }

    /// Makes a user's unused links useless.
    pub fn drop_links(&mut self, uuid: Option<u128>) {
        self.links.retain(|_, l| l.who.uuid != uuid);
    }

    /// Ends the sessions `which` names; how many ended.
    pub fn revoke(&mut self, which: impl Fn(&Session) -> bool) -> usize {
        self.retain(|_, s| !which(s))
    }

    /// Ends a user's editor of a plugin, open or not yet; how many sessions ended.
    pub fn revoke_editor(&mut self, uuid: Option<u128>, plugin: &str) -> usize {
        self.links
            .retain(|_, l| l.who.uuid != uuid || l.editor.as_deref() != Some(plugin));
        self.revoke(|s| s.who.uuid == uuid && s.editor.as_deref() == Some(plugin))
    }

    /// The plugins a user has an editor session of.
    pub fn editors(&self, uuid: Option<u128>) -> Vec<String> {
        let own = self.sessions.values().filter(|s| s.who.uuid == uuid);
        let mut plugins: Vec<String> = own.filter_map(|s| s.editor.clone()).collect();
        plugins.sort();
        plugins
    }

    /// Whether a player has not heard yet of a login.
    pub fn has_unheard(&self, uuid: u128) -> bool {
        self.unheard.contains_key(&uuid)
    }

    /// The logins the player hears of now, also of one that ended since.
    pub fn take_unheard(&mut self, uuid: u128) -> BTreeSet<Option<String>> {
        self.unheard.remove(&uuid).unwrap_or_default()
    }

    /// Ends every session and link of a player.
    pub fn revoke_user(&mut self, uuid: Option<u128>) -> usize {
        self.drop_links(uuid);
        self.revoke(|s| s.who.uuid == uuid)
    }

    pub fn revoke_all(&mut self) -> usize {
        self.links.clear();
        self.revoke(|_| true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIFE: Lifetime = Lifetime {
        idle: Duration::from_secs(100),
        at_most: Duration::from_secs(250),
    };
    const VALID: Duration = Duration::from_secs(60);

    fn who(n: u128) -> Who {
        Who {
            uuid: Some(n),
            name: format!("p{n}"),
        }
    }

    fn link(auth: &mut Auth, n: u128, editor: Option<&str>, now: Instant) -> String {
        auth.link(who(n), "/", editor, now, VALID).unwrap()
    }

    fn spend(auth: &mut Auth, link: &str, editor: Option<&str>, now: Instant) -> Option<String> {
        let spent = auth.redeem(link, editor, now, LIFE, "a", "b");
        spent.map(|(secret, ..)| secret)
    }

    fn login(auth: &mut Auth, n: u128, now: Instant) -> String {
        let link = link(auth, n, None, now);
        spend(auth, &link, None, now).unwrap()
    }

    fn editor(auth: &mut Auth, n: u128, plugin: &str, now: Instant) -> String {
        let link = link(auth, n, Some(plugin), now);
        spend(auth, &link, Some(plugin), now).unwrap()
    }

    fn works(auth: &mut Auth, secret: &str, now: Instant) -> bool {
        auth.session(secret, now, LIFE, true).is_some()
    }

    fn after(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn a_link_works_once_and_not_too_late() {
        let (mut auth, now) = (Auth::default(), Instant::now());
        let made = auth.link(who(1), "/p/x/", None, now, VALID).unwrap();
        assert_eq!(made.len(), 64);
        let (_, session, path) = auth.redeem(&made, None, now, LIFE, "a", "b").unwrap();
        assert_eq!((session.who, path.as_str()), (who(1), "/p/x/"));
        assert!(spend(&mut auth, &made, None, now).is_none());
        let late = link(&mut auth, 1, None, now);
        assert!(spend(&mut auth, &late, None, after(now, 60)).is_none());
        assert!(spend(&mut auth, "made up", None, now).is_none());
    }

    #[test]
    fn an_editor_link_opens_its_plugin_only() {
        let (mut auth, now) = (Auth::default(), Instant::now());
        let made = link(&mut auth, 1, Some("shop"), now);
        // Not for the whole interface and not for another plugin; it is not spent by trying.
        assert!(spend(&mut auth, &made, None, now).is_none());
        assert!(spend(&mut auth, &made, Some("bans"), now).is_none());
        let secret = spend(&mut auth, &made, Some("shop"), now).unwrap();
        let session = auth.session(&secret, now, LIFE, true).unwrap();
        assert_eq!(session.editor.as_deref(), Some("shop"));
        assert!(spend(&mut auth, &made, Some("shop"), now).is_none());
        let full = link(&mut auth, 1, None, now);
        assert!(spend(&mut auth, &full, Some("shop"), now).is_none());
    }

    #[test]
    fn a_new_editor_ends_the_old_one_and_nothing_else() {
        let (mut auth, now) = (Auth::default(), Instant::now());
        let full = login(&mut auth, 1, now);
        let shop = editor(&mut auth, 1, "shop", now);
        let bans = editor(&mut auth, 1, "bans", now);
        let other = editor(&mut auth, 2, "shop", now);
        let waiting = link(&mut auth, 1, Some("shop"), now);
        assert!(!works(&mut auth, &shop, now));
        for kept in [&full, &bans, &other] {
            assert!(works(&mut auth, kept, now));
        }
        let next = link(&mut auth, 1, Some("shop"), now);
        assert!(spend(&mut auth, &waiting, Some("shop"), now).is_none());
        assert!(spend(&mut auth, &next, Some("shop"), now).is_some());
        // Editors take none of the places of logins, and no login links.
        let mine = link(&mut auth, 1, None, now);
        for plugin in ["a", "b", "c", "d", "e", "f", "g", "h", "i"] {
            editor(&mut auth, 1, plugin, after(now, 1));
        }
        assert!(works(&mut auth, &full, after(now, 2)));
        assert!(spend(&mut auth, &mine, None, after(now, 2)).is_some());
        assert_eq!(auth.editors(Some(2)), ["shop"]);
        assert_eq!(auth.revoke_editor(Some(2), "shop"), 1);
        assert!(!works(&mut auth, &other, now));
        assert!(auth.revoke_user(Some(1)) > 9);
        assert!(!works(&mut auth, &bans, now));
    }

    #[test]
    fn every_end_of_a_session_is_told() {
        let (mut auth, now) = (Auth::default(), Instant::now());
        let mut ends = auth.ends();
        let mut told = move || {
            let changed = ends.has_changed().unwrap();
            ends.mark_unchanged();
            changed
        };
        let secret = editor(&mut auth, 1, "shop", now);
        login(&mut auth, 2, now);
        assert!(!told());
        // A new editor of the same plugin, a logout, an expiry and too many sessions.
        link(&mut auth, 1, Some("shop"), now);
        assert!(told() && !works(&mut auth, &secret, now));
        assert_eq!(auth.revoke_user(Some(2)), 1);
        assert!(told());
        let old = login(&mut auth, 1, now);
        assert!(!works(&mut auth, &old, after(now, 100)));
        assert!(told());
        for i in 0..=SESSIONS_PER_USER as u64 {
            login(&mut auth, 3, after(now, 200 + i));
        }
        assert!(told());
        assert_eq!(auth.revoke_user(Some(9)), 0);
        assert!(!told());
    }

    #[test]
    fn a_player_hears_of_every_login_once_also_after_it_ended() {
        let (mut auth, now) = (Auth::default(), Instant::now());
        let made = link(&mut auth, 1, None, now);
        assert!(!auth.has_unheard(1));
        spend(&mut auth, &made, None, now).unwrap();
        assert_eq!(auth.take_unheard(1).into_iter().collect::<Vec<_>>(), [None]);
        let made = link(&mut auth, 1, Some("shop"), now);
        auth.name_command(&made, "shop editor");
        assert!(!auth.has_unheard(1));
        let (_, session, _) = auth
            .redeem(&made, Some("shop"), now, LIFE, "a", "b")
            .unwrap();
        assert_eq!(session.command, "shop editor");
        editor(&mut auth, 1, "bans", now);
        auth.revoke_all();
        assert!(auth.has_unheard(1));
        let heard: Vec<_> = auth.take_unheard(1).into_iter().flatten().collect();
        assert_eq!(heard, ["bans", "shop"]);
        assert!(!auth.has_unheard(1) && auth.take_unheard(1).is_empty());
    }

    #[test]
    fn sessions_end_when_unused_or_old() {
        let (mut auth, now) = (Auth::default(), Instant::now());
        let secret = login(&mut auth, 1, now);
        for s in [99, 190] {
            assert!(auth.session(&secret, after(now, s), LIFE, true).is_some());
        }
        assert!(auth.session(&secret, after(now, 250), LIFE, true).is_none());
        let idle = login(&mut auth, 1, now);
        assert!(auth.session(&idle, after(now, 100), LIFE, true).is_none());
    }

    #[test]
    fn a_user_has_few_links_and_sessions() {
        let (mut auth, now) = (Auth::default(), Instant::now());
        let links: Vec<String> = (0..5)
            .map(|i| link(&mut auth, 1, None, after(now, i)))
            .collect();
        assert_eq!(auth.links.len(), LINKS_PER_USER);
        assert!(spend(&mut auth, &links[0], None, after(now, 5)).is_none());
        let first = login(&mut auth, 2, now);
        for i in 1..=SESSIONS_PER_USER as u64 {
            login(&mut auth, 2, after(now, i));
        }
        assert!(auth.session(&first, after(now, 9), LIFE, true).is_none());
        assert_eq!(
            auth.sessions(Some(&who(2)), after(now, 9), LIFE).len(),
            SESSIONS_PER_USER
        );
    }

    #[test]
    fn revoking_a_player_takes_links_too() {
        let (mut auth, now) = (Auth::default(), Instant::now());
        let secret = login(&mut auth, 1, now);
        login(&mut auth, 2, now);
        let waiting = link(&mut auth, 1, None, now);
        assert!(auth.has_access(1, now, LIFE));
        assert_eq!(auth.revoke_user(Some(1)), 1);
        assert!(!auth.has_access(1, now, LIFE));
        assert!(auth.session(&secret, now, LIFE, true).is_none());
        assert!(spend(&mut auth, &waiting, None, now).is_none());
        assert_eq!(auth.revoke_all(), 1);
    }
}
