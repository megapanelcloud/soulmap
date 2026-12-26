//! Hiding players from the maps.

use soulshale_plugin::{ErrorCode, OfflinePlayer, data};

use super::{Done, No, Request, off};
use crate::plugin::SoulMap;

/// Hides a player or ends that. Whether they are online makes no difference to the answer, so
/// that nobody learns of a vanished player here.
pub(super) fn hide(
    this: &SoulMap,
    request: &Request<'_>,
    hidden: bool,
    before: &mut Option<String>,
) -> Done {
    let typed = request.text("player")?.unwrap_or_default();
    let (player, name) = match OfflinePlayer::find(&typed) {
        Ok(found) => found,
        Err(e) if e.code() == ErrorCode::NotFound => {
            let why = "The server knows no player of that name.".to_owned();
            return Err(No::Refused("not-found", why));
        }
        Err(e) => return Err(e.into()),
    };
    let Some(was) = this.core.hide(player.uuid, hidden) else {
        return Err(off(this));
    };
    *before = Some(format!("hidden={was}"));
    let note = if hidden {
        "Hidden until shown again, also over restarts."
    } else {
        "Players with the permission soulmap.hidden, and players another plugin hides, stay \
         off the map."
    };
    Ok(data!({ "player": name, "hidden": hidden, "was_hidden": was, "note": note }))
}
