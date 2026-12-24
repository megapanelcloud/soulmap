//! Who another plugin hides. The server only says who is hidden from which player, and the map is
//! public: whoever is hidden from anybody is left out.

use std::collections::{HashMap, HashSet};

/// A player's UUID.
type Id = u128;

/// What was seen at earlier updates.
#[derive(Debug, Default)]
pub struct Vanish {
    /// Who could not see a player, until one of them sees the player again.
    memory: HashMap<Id, HashSet<Id>>,
    /// Who was online at the last update.
    known: HashSet<Id>,
}

/// Whether a viewer sees none of the others: a plugin that hides everybody for one player. With
/// only one other it cannot be told apart from a vanish.
fn hides_everybody(
    viewer: Id,
    hidden: &HashSet<Id>,
    online: &HashMap<Id, HashSet<Id>>,
    by_default: &HashSet<Id>,
) -> bool {
    let others = online
        .keys()
        .filter(|&&other| other != viewer && !by_default.contains(&other));
    let mut count = 0;
    for other in others {
        if !hidden.contains(other) {
            return false;
        }
        count += 1;
    }
    count >= 2
}

impl Vanish {
    /// The players nobody hides.
    ///
    /// `hidden_from` has every online player with what is hidden from them, `by_default` the
    /// players hidden from everybody who is not told otherwise. With `ignore_hiders`, viewers
    /// who see nobody are not asked.
    pub fn update(
        &mut self,
        hidden_from: &HashMap<Id, HashSet<Id>>,
        by_default: &HashSet<Id>,
        ignore_hiders: bool,
    ) -> HashSet<Id> {
        self.memory
            .retain(|player, _| hidden_from.contains_key(player));
        // Somebody who did not see a player and now does: the player is back. A viewer who has
        // just joined is not believed, the plugin that hides may not have reached them yet.
        for (viewer, hidden) in hidden_from {
            if self.known.contains(viewer) {
                self.memory
                    .retain(|player, unable| !unable.contains(viewer) || hidden.contains(player));
            }
        }
        let mut now = HashSet::new();
        for (&viewer, hidden) in hidden_from {
            let hider = hides_everybody(viewer, hidden, hidden_from, by_default);
            if hider && ignore_hiders {
                continue;
            }
            for &player in hidden.iter().filter(|p| hidden_from.contains_key(p)) {
                now.insert(player);
                // Who hides everybody says nothing once gone, and the default is always known.
                if !hider && !by_default.contains(&player) {
                    self.memory.entry(player).or_default().insert(viewer);
                }
            }
        }
        let shown = hidden_from
            .keys()
            .filter(|player| {
                !now.contains(player)
                    && !by_default.contains(player)
                    && !self.memory.contains_key(player)
                    // For one update somebody new may not be hidden yet.
                    && self.known.contains(player)
            })
            .copied()
            .collect();
        self.known = hidden_from.keys().copied().collect();
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALEX: Id = 1;
    const BEA: Id = 2;
    const MOD: Id = 3;
    const ADMIN: Id = 4;

    /// Everybody online, with whom they cannot see.
    fn online(players: &[(Id, &[Id])]) -> HashMap<Id, HashSet<Id>> {
        let set = |hidden: &[Id]| hidden.iter().copied().collect();
        players.iter().map(|&(p, h)| (p, set(h))).collect()
    }

    fn set(players: &[Id]) -> HashSet<Id> {
        players.iter().copied().collect()
    }

    /// The second update with the same picture: nobody is new any more.
    fn settled(vanish: &mut Vanish, players: &[(Id, &[Id])], ignore: bool) -> HashSet<Id> {
        vanish.update(&online(players), &set(&[]), ignore);
        vanish.update(&online(players), &set(&[]), ignore)
    }

    #[test]
    fn everybody_shows_after_the_first_update() {
        let mut vanish = Vanish::default();
        let players = online(&[(ALEX, &[]), (BEA, &[])]);
        assert_eq!(vanish.update(&players, &set(&[]), false), set(&[]));
        assert_eq!(vanish.update(&players, &set(&[]), false), set(&[ALEX, BEA]));
    }

    #[test]
    fn hidden_from_anybody_or_by_default_is_left_out() {
        let mut vanish = Vanish::default();
        let shown = settled(
            &mut vanish,
            &[(ALEX, &[ADMIN]), (MOD, &[]), (ADMIN, &[])],
            false,
        );
        assert_eq!(shown, set(&[ALEX, MOD]));

        let players = online(&[(ALEX, &[]), (MOD, &[])]);
        vanish.update(&players, &set(&[MOD]), false);
        assert_eq!(vanish.update(&players, &set(&[MOD]), false), set(&[ALEX]));
        // The default is asked each time: nothing is remembered.
        assert_eq!(vanish.update(&players, &set(&[]), false), set(&[ALEX, MOD]));
    }

    #[test]
    fn shown_again_is_shown_again() {
        let mut vanish = Vanish::default();
        settled(&mut vanish, &[(ALEX, &[ADMIN]), (ADMIN, &[])], false);
        let players = online(&[(ALEX, &[]), (ADMIN, &[])]);
        assert_eq!(
            vanish.update(&players, &set(&[]), false),
            set(&[ALEX, ADMIN])
        );
    }

    #[test]
    fn stays_hidden_when_who_could_not_see_them_leaves() {
        let mut vanish = Vanish::default();
        settled(
            &mut vanish,
            &[(ALEX, &[ADMIN]), (MOD, &[]), (ADMIN, &[])],
            false,
        );
        let staff = online(&[(MOD, &[]), (ADMIN, &[])]);
        assert_eq!(vanish.update(&staff, &set(&[]), false), set(&[MOD]));
        // Back, and for a moment not yet told: still hidden. Then really shown.
        let back = online(&[(ALEX, &[]), (MOD, &[]), (ADMIN, &[])]);
        assert_eq!(vanish.update(&back, &set(&[]), false), set(&[MOD]));
        assert_eq!(
            vanish.update(&back, &set(&[]), false),
            set(&[ALEX, MOD, ADMIN])
        );
    }

    #[test]
    fn leaving_ends_what_is_remembered() {
        let mut vanish = Vanish::default();
        settled(&mut vanish, &[(ALEX, &[ADMIN]), (ADMIN, &[])], false);
        vanish.update(&online(&[]), &set(&[]), false);
        let alone = online(&[(ADMIN, &[])]);
        vanish.update(&alone, &set(&[]), false);
        assert_eq!(vanish.update(&alone, &set(&[]), false), set(&[ADMIN]));
    }

    #[test]
    fn one_player_who_hides_everybody() {
        let players: &[(Id, &[Id])] = &[(ALEX, &[BEA, MOD]), (BEA, &[]), (MOD, &[])];
        let mut strict = Vanish::default();
        assert_eq!(settled(&mut strict, players, false), set(&[ALEX]));
        // Once they leave, the others are back: nothing was remembered.
        let others = online(&[(BEA, &[]), (MOD, &[])]);
        assert_eq!(strict.update(&others, &set(&[]), false), set(&[BEA, MOD]));

        let mut ignoring = Vanish::default();
        assert_eq!(
            settled(&mut ignoring, players, true),
            set(&[ALEX, BEA, MOD])
        );
    }

    #[test]
    fn with_one_other_a_hider_cannot_be_told_from_a_vanish() {
        let mut vanish = Vanish::default();
        let players: &[(Id, &[Id])] = &[(ALEX, &[ADMIN]), (ADMIN, &[])];
        assert_eq!(settled(&mut vanish, players, true), set(&[ALEX]));
    }
}
