//! Asks the server which players other plugins hide.

use std::collections::{HashMap, HashSet};

use soulshale_plugin::prelude::*;
use soulshale_plugin::{ErrorCode, raw};

use crate::logic::vanish::Vanish;

/// The online players nobody hides; see [`Vanish`].
pub fn unhidden(
    vanish: &mut Vanish,
    online: impl Iterator<Item = Uuid>,
    ignore_hiders: bool,
) -> Result<HashSet<u128>> {
    let by_default = raw::values(raw::players::hidden_by_default)?;
    let by_default = by_default.into_iter().map(Uuid::to_u128).collect();
    let mut hidden_from = HashMap::new();
    for viewer in online {
        match Player::new(viewer).hidden() {
            Ok(hidden) => {
                let hidden = hidden.into_iter().map(Uuid::to_u128).collect();
                hidden_from.insert(viewer.to_u128(), hidden);
            }
            // Somebody who left in between.
            Err(error) if error.code() == ErrorCode::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(vanish.update(&hidden_from, &by_default, ignore_hiders))
}
