//! What commands and the functions for agents both change and ask.

use super::*;
use crate::logic::players::uuid_text;

impl Core {
    /// The phase in a word, and why nothing runs.
    pub fn state(&self) -> (&'static str, Option<String>) {
        let phase = self.phase.read().unwrap_or_else(PoisonError::into_inner);
        let word = match &*phase {
            Phase::Starting(_) => "starting",
            Phase::NeedsConsent => "needs-consent",
            Phase::Failed(_) => "off",
            Phase::Running => "running",
        };
        drop(phase);
        (word, self.trouble(true).map(|message| message.plain()))
    }

    /// Stops or continues the updates of a map, also over restarts. Returns what it was before;
    /// `None`, and nothing happens, when the saved state cannot be changed.
    pub fn freeze(&self, running: &Running, map: &str, frozen: bool) -> Option<bool> {
        let mut was = false;
        let changed = self.saved.change(|saved| {
            was = saved.frozen.contains(map);
            if frozen {
                saved.frozen.insert(map.to_owned());
            } else {
                saved.frozen.remove(map);
            }
            running.manager.freeze(map, frozen);
        });
        changed.then_some(was)
    }

    /// Hides a player from the maps or ends that. Returns whether they were hidden this way
    /// before; `None`, and nothing happens, when the saved state cannot be changed.
    pub fn hide(&self, player: Uuid, hidden: bool) -> Option<bool> {
        let uuid = uuid_text(player.to_u128());
        let mut was = false;
        let changed = self.saved.change(|saved| {
            was = saved.hidden.contains(&uuid);
            if hidden {
                saved.hidden.insert(uuid);
            } else {
                saved.hidden.remove(&uuid);
            }
        });
        changed.then_some(was)
    }
}
