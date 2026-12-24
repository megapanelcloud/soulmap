//! `/soulmap`.

mod info;
mod render;
mod visibility;
use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Invocation, Sender};

use crate::engine::manager::Activity;
use crate::engine::map::Map;
use crate::logic::players::uuid_text;
use crate::logic::{grid, permissions as node};
use crate::placeholders::{duration, link, percent};
use crate::plugin::SoulMap;
use crate::plugin::messages::{Message, message, problem};
use crate::plugin::service::Running;

type Node = Command<SoulMap, Concurrent>;

/// The largest area of `/soulmap update here`, in blocks.
const MAX_RADIUS: i32 = 10_000;

/// Every subcommand: how it is typed, what it does and who may use it.
const HELP: [(&str, &str, &str); 15] = [
    ("link", "soulmap.help.link", node::USE),
    ("maps", "soulmap.help.maps", node::USE),
    ("hide", "soulmap.help.hide", node::HIDE),
    ("show", "soulmap.help.show", node::HIDE),
    (
        "hide|show <player>",
        "soulmap.help.hide-others",
        node::HIDE_OTHERS,
    ),
    ("status", "soulmap.help.status", node::STATUS),
    (
        "update [<map>|here <radius>]",
        "soulmap.help.update",
        node::UPDATE,
    ),
    (
        "force-update [<map>|here <radius>]",
        "soulmap.help.force-update",
        node::UPDATE,
    ),
    ("freeze <map>", "soulmap.help.freeze", node::FREEZE),
    ("unfreeze <map>", "soulmap.help.unfreeze", node::FREEZE),
    ("stop", "soulmap.help.stop", node::RENDER),
    ("start", "soulmap.help.start", node::RENDER),
    ("purge <map>", "soulmap.help.purge", node::PURGE),
    ("reload", "soulmap.help.reload", node::RELOAD),
    ("debug", "soulmap.help.debug", node::DEBUG),
];

/// A command that answers with a text; a problem is no result.
fn run(
    node: Node,
    f: impl Fn(&SoulMap, &Invocation<'_>) -> std::result::Result<Message, Message>
    + Send
    + Sync
    + 'static,
) -> Node {
    node.executes(move |this, _ctx, inv| match f(this, inv) {
        Ok(message) => message.send(inv.sender()).map(|()| 1),
        Err(message) => message.send(inv.sender()).map(|()| 0),
    })
}

fn literal(name: &str, permission: &str) -> Node {
    Command::literal(name).requires(permission)
}

/// The argument with a map's id.
fn map_argument() -> Node {
    Command::argument("map", ArgType::Word).suggests(|this: &SoulMap, _, _| {
        let running = this.core.running();
        Ok(running.map_or_else(Vec::new, |r| {
            r.manager.maps().iter().map(|map| map.id.clone()).collect()
        }))
    })
}

/// Registers the commands.
pub fn register(load: &mut Load<SoulMap, Concurrent>) -> Result<()> {
    for name in ["soulmap", "smap"] {
        load.command(tree(name))?;
    }
    Ok(())
}

fn tree(name: &str) -> Node {
    let around = |force: bool| {
        let radius = ArgType::Integer {
            min: Some(1),
            max: Some(MAX_RADIUS),
        };
        let radius = Command::argument("radius", radius);
        Command::literal("here").then(run(radius, move |this, inv| this.update_here(inv, force)))
    };
    let update = |name: &str, force: bool| {
        run(literal(name, node::UPDATE), move |this, inv| {
            this.update_all(inv, force)
        })
        .then(around(force))
        .then(run(map_argument(), move |this, inv| {
            this.update(inv, force)
        }))
    };
    let hide = |name: &str, hidden: bool| {
        run(literal(name, node::HIDE), move |this, inv| {
            this.hide_self(inv, hidden)
        })
        .then(run(
            Command::argument("player", ArgType::Player).requires(node::HIDE_OTHERS),
            move |this, inv| this.hide_other(inv, hidden),
        ))
    };
    literal(name, node::USE)
        .executes(|this, _, inv| this.help(inv))
        .then(literal("help", node::USE).executes(|this, _, inv| this.help(inv)))
        .then(run(literal("link", node::USE), SoulMap::link))
        .then(literal("maps", node::USE).executes(|this, _, inv| this.maps(inv)))
        .then(hide("hide", true))
        .then(hide("show", false))
        .then(literal("status", node::STATUS).executes(|this, _, inv| this.status(inv)))
        .then(update("update", false))
        .then(update("force-update", true))
        .then(
            literal("freeze", node::FREEZE)
                .then(run(map_argument(), |this, inv| this.freeze(inv, true))),
        )
        .then(
            literal("unfreeze", node::FREEZE)
                .then(run(map_argument(), |this, inv| this.freeze(inv, false))),
        )
        .then(run(literal("stop", node::RENDER), |this, inv| {
            this.pause(inv, true)
        }))
        .then(run(literal("start", node::RENDER), |this, inv| {
            this.pause(inv, false)
        }))
        .then(literal("purge", node::PURGE).then(run(map_argument(), SoulMap::purge)))
        .then(run(literal("reload", node::RELOAD), |this, inv| {
            this.core.reload(inv.sender());
            Ok(message("soulmap.reloading"))
        }))
        .then(literal("debug", node::DEBUG).executes(|this, _, inv| this.debug(inv)))
}

type Answer = std::result::Result<Message, Message>;

/// Whether somebody may read why the plugin is off.
fn may_see_why(to: Sender) -> bool {
    match to {
        Sender::Player(player) => Player::new(player)
            .has_permission(node::STATUS)
            .unwrap_or(false),
        _ => true,
    }
}

impl SoulMap {
    /// Why nothing runs, as much of it as the sender may read.
    fn trouble(&self, to: Sender) -> Message {
        let trouble = self.core.trouble(may_see_why(to));
        trouble.unwrap_or_else(|| message("soulmap.maps.none"))
    }

    fn running(&self, inv: &Invocation<'_>) -> std::result::Result<Arc<Running>, Message> {
        let running = self.core.running();
        running.ok_or_else(|| self.trouble(inv.sender()))
    }

    /// The map named by the argument `map`.
    fn map(&self, inv: &Invocation<'_>) -> std::result::Result<(Arc<Running>, Arc<Map>), Message> {
        let running = self.running(inv)?;
        let id = inv.string("map").unwrap_or_default();
        let maps = running.manager.maps();
        let map = maps
            .iter()
            .find(|map| map.id.eq_ignore_ascii_case(id))
            .cloned();
        match map {
            Some(map) => Ok((running, map)),
            None => {
                let ids: Vec<&str> = maps.iter().map(|map| map.id.as_str()).collect();
                Err(problem("soulmap.error.no-map").arg(id).arg(ids.join(", ")))
            }
        }
    }

    /// The map of the world the sender is in.
    fn map_here(
        &self,
        inv: &Invocation<'_>,
    ) -> std::result::Result<(Arc<Running>, Arc<Map>), Message> {
        let running = self.running(inv)?;
        let world = inv.world().and_then(|world| running.live.world(world));
        let map = running
            .manager
            .maps()
            .iter()
            .find(|map| Some(&map.config.world) == world.as_ref())
            .cloned();
        map.map(|map| (running, map))
            .ok_or_else(|| problem("soulmap.error.no-map-here"))
    }

    fn help(&self, inv: &Invocation<'_>) -> Result<i32> {
        let to = inv.sender();
        message("soulmap.help.title")
            .arg(env!("CARGO_PKG_VERSION"))
            .send(to)?;
        for (command, text, permission) in HELP {
            let may = match to {
                Sender::Player(player) => Player::new(player).has_permission(permission)?,
                _ => true,
            };
            if may {
                message(text)
                    .command(&format!("/soulmap {command}"))
                    .send(to)?;
            }
        }
        if let Some(trouble) = self.core.trouble(may_see_why(to)) {
            trouble.send(to)?;
        }
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_docs_name_every_subcommand_with_its_permission() {
        let docs = include_str!("../../docs/commands.md");
        for (command, _, permission) in HELP {
            // Tables need the bar escaped.
            let start = format!("| `/soulmap {}` |", command.replace('|', "\\|"));
            let row = docs.lines().find(|line| line.starts_with(&start));
            assert!(
                row.is_some_and(|row| row.contains(&format!("`{permission}`"))),
                "{command}: {row:?}"
            );
        }
    }

    #[test]
    fn every_permission_belongs_to_a_command_or_is_a_mark() {
        for (name, _) in node::ALL {
            let used = HELP.iter().any(|(_, _, permission)| *permission == name);
            assert_eq!(used, name != node::HIDDEN, "{name}");
        }
    }
}
