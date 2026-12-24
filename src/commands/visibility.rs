//! Hiding from the map and showing again.

use super::*;

impl SoulMap {
    /// Hides or shows a player and says whether they still are hidden by permission.
    pub(super) fn hide(
        &self,
        to: Sender,
        player: Uuid,
        hidden: bool,
    ) -> std::result::Result<bool, Message> {
        let uuid = uuid_text(player.to_u128());
        let changed = self.core.saved.change(|saved| {
            if hidden {
                saved.hidden.insert(uuid);
            } else {
                saved.hidden.remove(&uuid);
            }
        });
        if !changed {
            return Err(self.trouble(to));
        }
        Ok(Player::new(player)
            .has_permission(node::HIDDEN)
            .unwrap_or(false))
    }

    pub(super) fn hide_self(&self, inv: &Invocation<'_>, hidden: bool) -> Answer {
        let Sender::Player(player) = inv.sender() else {
            return Err(problem("soulmap.error.players-only"));
        };
        let still = self.hide(inv.sender(), player, hidden)?;
        Ok(match (hidden, still) {
            (true, _) => message("soulmap.hide.self").types("/soulmap show"),
            (_, true) => problem("soulmap.show.still-hidden"),
            _ => message("soulmap.show.self"),
        })
    }

    pub(super) fn hide_other(&self, inv: &Invocation<'_>, hidden: bool) -> Answer {
        let Some(&player) = inv.players("player").first() else {
            return Err(problem("soulmap.error.players-only"));
        };
        self.hide(inv.sender(), player, hidden)?;
        let name = Player::new(player).name().unwrap_or_default();
        Ok(message(if hidden {
            "soulmap.hide.other"
        } else {
            "soulmap.show.other"
        })
        .arg(name))
    }
}
