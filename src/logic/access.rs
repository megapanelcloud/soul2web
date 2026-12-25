//! Permissions of players who are not online. A permission plugin may only know players who are
//! online, so its "no" is remembered while the player is away.

use std::collections::HashSet;

#[derive(Default)]
pub struct Memory {
    denied: HashSet<(u128, String)>,
}

impl Memory {
    /// What holds for a player: `answer` is what the server says now.
    pub fn decide(&mut self, player: u128, node: &str, online: bool, answer: bool) -> bool {
        let key = (player, node.to_owned());
        if !online {
            return answer && !self.denied.contains(&key);
        }
        if answer {
            self.denied.remove(&key);
        } else {
            self.denied.insert(key);
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_no_from_while_online_holds_while_away() {
        let mut memory = Memory::default();
        assert!(!memory.decide(1, "a", true, false));
        assert!(!memory.decide(1, "a", false, true));
        assert!(memory.decide(1, "b", false, true));
        assert!(memory.decide(1, "a", true, true));
        assert!(memory.decide(1, "a", false, true));
        assert!(!memory.decide(1, "a", false, false));
    }
}
