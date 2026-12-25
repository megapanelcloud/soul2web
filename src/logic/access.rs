//! Rights of players who left the game. A permission plugin may only know players who are
//! online, so what holds for somebody away is what was answered with yes when they left, and
//! only for a while.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// What the server says about a player now.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    pub online: bool,
    /// Whether it has the permission asked for.
    pub permitted: bool,
    pub operator: bool,
    /// Whether it would be refused if it joined again, for the whitelist or a ban of the
    /// address it had. Only asked for somebody who left.
    pub refused: bool,
}

/// What held for a player on leaving.
#[derive(Debug)]
pub struct Left {
    pub at: Instant,
    pub operator: bool,
    /// The permissions that were answered with yes.
    pub granted: HashSet<String>,
    /// The address it played from, when the server told it.
    pub address: Option<IpAddr>,
}

#[derive(Default)]
pub struct Memory {
    left: HashMap<u128, Left>,
}

impl Memory {
    /// A player leaves. Those whose time is up are forgotten.
    pub fn leave(&mut self, player: u128, left: Left, away: Duration) {
        let now = left.at;
        self.left
            .retain(|_, other| now.saturating_duration_since(other.at) < away);
        self.left.insert(player, left);
    }

    /// A player is in the game again: the server's answers count.
    pub fn join(&mut self, player: u128) {
        self.left.remove(&player);
    }

    /// The address a player who left had played from; `None` without a note of its leaving.
    pub fn address(&self, player: u128) -> Option<Option<IpAddr>> {
        self.left.get(&player).map(|left| left.address)
    }

    /// Whether the time after leaving is up. A player without a note was forgotten for that
    /// reason: whoever has a session is noted on leaving.
    pub fn lapsed(&self, player: u128, now: Instant, away: Duration) -> bool {
        self.left
            .get(&player)
            .is_none_or(|left| now.saturating_duration_since(left.at) >= away)
    }

    /// Whether a player has the permission `node`. `away` is how long access lasts after leaving.
    /// What was noted on leaving counts until [`Memory::join`], also while the server still lists
    /// the player.
    pub fn decide(
        &self,
        player: u128,
        node: &str,
        server: Now,
        now: Instant,
        away: Duration,
    ) -> bool {
        let Some(left) = self.left.get(&player) else {
            // Never seen leaving: only somebody in the game has rights.
            return server.online && server.permitted;
        };
        // Losing operator, a "no" to an operator and a closed door are certain also while away.
        !server.refused
            && !self.lapsed(player, now, away)
            && left.granted.contains(node)
            && !(left.operator && !server.operator)
            && !(server.operator && !server.permitted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AWAY: Duration = Duration::from_secs(60);

    fn server(online: bool, permitted: bool, operator: bool) -> Now {
        Now {
            online,
            permitted,
            operator,
            refused: false,
        }
    }

    fn left(at: Instant, operator: bool, granted: &[&str]) -> Left {
        Left {
            at,
            operator,
            granted: granted.iter().map(|n| (*n).to_owned()).collect(),
            address: None,
        }
    }

    #[test]
    fn what_was_not_answered_with_yes_is_no_while_away() {
        let (mut memory, now) = (Memory::default(), Instant::now());
        // An operator nobody saw leaving: the server's default "yes" does not count.
        assert!(!memory.decide(1, "a", server(false, true, true), now, AWAY));
        assert!(memory.decide(1, "a", server(true, true, true), now, AWAY));
        memory.leave(1, left(now, true, &["a"]), AWAY);
        assert!(memory.decide(1, "a", server(false, true, true), now, AWAY));
        assert!(!memory.decide(1, "b", server(false, true, true), now, AWAY));
        // Still listed while leaving: the note counts already.
        assert!(!memory.decide(1, "b", server(true, true, true), now, AWAY));
        // Rights from a group last like an operator's, though the server says no offline.
        memory.leave(2, left(now, false, &["a"]), AWAY);
        assert!(memory.decide(2, "a", server(false, false, false), now, AWAY));
    }

    #[test]
    fn who_could_not_join_again_has_no_access_after_leaving() {
        let (mut memory, now) = (Memory::default(), Instant::now());
        let refused = Now {
            refused: true,
            ..server(false, true, false)
        };
        assert_eq!(memory.address(1), None);
        memory.leave(1, left(now, false, &["a"]), AWAY);
        assert_eq!(memory.address(1), Some(None));
        assert!(memory.decide(1, "a", server(false, true, false), now, AWAY));
        assert!(!memory.decide(1, "a", refused, now, AWAY));
        // Who is in the game stays in it, whitelisted or not.
        let inside = Now {
            refused: true,
            ..server(true, true, false)
        };
        assert!(memory.decide(2, "a", inside, now, AWAY));
    }

    #[test]
    fn access_ends_after_a_while_or_with_the_operator() {
        let (mut memory, now) = (Memory::default(), Instant::now());
        memory.leave(1, left(now, true, &["a"]), AWAY);
        let away = server(false, true, true);
        assert!(memory.decide(1, "a", away, now + Duration::from_secs(59), AWAY));
        assert!(!memory.decide(1, "a", away, now + AWAY, AWAY));
        assert!(!memory.decide(1, "a", away, now, Duration::ZERO));
        assert!(!memory.decide(1, "a", server(false, true, false), now, AWAY));
        assert!(!memory.decide(1, "a", server(false, false, true), now, AWAY));
        // Only the time running out lets a session rest, not the operator taken away.
        assert!(!memory.lapsed(1, now, AWAY));
        assert!(memory.lapsed(1, now + AWAY, AWAY));
        assert!(memory.lapsed(2, now, AWAY));
        memory.join(1);
        assert!(memory.decide(1, "a", server(true, true, true), now + AWAY, AWAY));
    }
}
