//! One-time login links and sessions.

use std::collections::HashMap;
use std::time::{Duration, Instant};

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
    expires: Instant,
}

#[derive(Clone, Debug)]
pub struct Session {
    /// Names the session in the list; it is not the secret.
    pub id: u64,
    pub who: Who,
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
}

impl Auth {
    /// A link that works once until `now + valid`, opening `path`.
    pub fn link(&mut self, who: Who, path: &str, now: Instant, valid: Duration) -> Option<String> {
        self.links.retain(|_, link| link.expires > now);
        let mut own: Vec<(Instant, String)> = self
            .links
            .iter()
            .filter(|(_, link)| link.who.uuid == who.uuid)
            .map(|(token, link)| (link.expires, token.clone()))
            .collect();
        own.sort();
        let surplus = (own.len() + 1).saturating_sub(LINKS_PER_USER);
        for (_, old) in own.into_iter().take(surplus) {
            self.links.remove(&old);
        }
        let token = token()?;
        let link = Link {
            who,
            path: path.to_owned(),
            expires: now + valid,
        };
        self.links.insert(token.clone(), link);
        Some(token)
    }

    /// Spends a link: the new session's secret, who it is and where the link leads.
    pub fn redeem(
        &mut self,
        link: &str,
        now: Instant,
        life: Lifetime,
        address: &str,
        agent: &str,
    ) -> Option<(String, Who, String)> {
        let link = self.links.remove(link).filter(|l| l.expires > now)?;
        self.sessions.retain(|_, s| s.alive(now, life));
        let user = link.who.uuid;
        self.drop_oldest(|s| s.who.uuid == user, SESSIONS_PER_USER);
        self.drop_oldest(|_| true, SESSIONS);
        let secret = token()?;
        self.last_id += 1;
        let session = Session {
            id: self.last_id,
            who: link.who.clone(),
            created: now,
            used: now,
            address: address.to_owned(),
            agent: agent.chars().take(200).collect(),
        };
        self.sessions.insert(secret.clone(), session);
        Some((secret, link.who, link.path))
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
        for (_, secret) in found.into_iter().take(surplus) {
            self.sessions.remove(&secret);
        }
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
            self.sessions.remove(secret);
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
        let before = self.sessions.len();
        self.sessions.retain(|_, s| !which(s));
        before - self.sessions.len()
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

    fn login(auth: &mut Auth, n: u128, now: Instant) -> String {
        let link = auth.link(who(n), "/", now, VALID).unwrap();
        auth.redeem(&link, now, LIFE, "a", "b").unwrap().0
    }

    fn after(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn a_link_works_once_and_not_too_late() {
        let (mut auth, now) = (Auth::default(), Instant::now());
        let link = auth.link(who(1), "/p/x/", now, VALID).unwrap();
        assert_eq!(link.len(), 64);
        let (_, user, path) = auth.redeem(&link, now, LIFE, "a", "b").unwrap();
        assert_eq!((user, path.as_str()), (who(1), "/p/x/"));
        assert!(auth.redeem(&link, now, LIFE, "a", "b").is_none());
        let late = auth.link(who(1), "/", now, VALID).unwrap();
        assert!(auth.redeem(&late, after(now, 60), LIFE, "a", "b").is_none());
        assert!(auth.redeem("made up", now, LIFE, "a", "b").is_none());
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
            .map(|i| auth.link(who(1), "/", after(now, i), VALID).unwrap())
            .collect();
        assert_eq!(auth.links.len(), LINKS_PER_USER);
        assert!(
            auth.redeem(&links[0], after(now, 5), LIFE, "a", "b")
                .is_none()
        );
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
        let link = auth.link(who(1), "/", now, VALID).unwrap();
        assert!(auth.has_access(1, now, LIFE));
        assert_eq!(auth.revoke_user(Some(1)), 1);
        assert!(!auth.has_access(1, now, LIFE));
        assert!(auth.session(&secret, now, LIFE, true).is_none());
        assert!(auth.redeem(&link, now, LIFE, "a", "b").is_none());
        assert_eq!(auth.revoke_all(), 1);
    }
}
