//! The permission nodes. Operators have all of them except [`HIDDEN`], which is meant to be
//! given on purpose.

/// Who has a node unless a permissions plugin decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Default {
    /// Everybody.
    True,
    /// Operators.
    Op,
    /// Nobody.
    False,
}

/// `/soulmap` itself, `help`, `link` and `maps`.
pub const USE: &str = "soulmap.use";
/// `/soulmap hide` and `show` for oneself.
pub const HIDE: &str = "soulmap.hide";
/// `/soulmap hide` and `show` for others.
pub const HIDE_OTHERS: &str = "soulmap.hide.others";
/// Never shown on the map.
pub const HIDDEN: &str = "soulmap.hidden";
/// `/soulmap status`.
pub const STATUS: &str = "soulmap.admin.status";
/// `/soulmap update` and `force-update`.
pub const UPDATE: &str = "soulmap.admin.update";
/// `/soulmap freeze` and `unfreeze`.
pub const FREEZE: &str = "soulmap.admin.freeze";
/// `/soulmap stop` and `start`.
pub const RENDER: &str = "soulmap.admin.render";
/// `/soulmap purge`.
pub const PURGE: &str = "soulmap.admin.purge";
/// `/soulmap reload`.
pub const RELOAD: &str = "soulmap.admin.reload";
/// `/soulmap debug`.
pub const DEBUG: &str = "soulmap.admin.debug";

/// Every node with who has it.
pub const ALL: [(&str, Default); 11] = [
    (USE, Default::True),
    (HIDE, Default::True),
    (HIDE_OTHERS, Default::Op),
    (HIDDEN, Default::False),
    (STATUS, Default::Op),
    (UPDATE, Default::Op),
    (FREEZE, Default::Op),
    (RENDER, Default::Op),
    (PURGE, Default::Op),
    (RELOAD, Default::Op),
    (DEBUG, Default::Op),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_docs_name_every_node_with_its_default() {
        let docs = include_str!("../../docs/permissions.md");
        for (node, default) in ALL {
            let who = match default {
                Default::True => "everybody",
                Default::Op => "operators",
                Default::False => "nobody",
            };
            let row = docs
                .lines()
                .find(|line| line.starts_with(&format!("| `{node}` |")));
            assert!(row.is_some_and(|row| row.contains(who)), "{node}: {row:?}");
        }
        let rows = docs
            .lines()
            .filter(|line| line.starts_with("| `soulmap."))
            .count();
        assert_eq!(rows, ALL.len());
    }

    #[test]
    fn what_changes_the_map_is_for_operators() {
        for (node, default) in ALL {
            assert_eq!(node.starts_with("soulmap.admin."), node.contains("admin"));
            if node.contains("admin") || node.contains("others") {
                assert_eq!(default, Default::Op, "{node}");
            }
        }
    }
}
