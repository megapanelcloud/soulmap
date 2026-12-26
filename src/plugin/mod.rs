//! The plugin itself: what it registers with the server.

mod faces;
mod live;
pub(crate) mod messages;
pub(crate) mod service;
mod sight;
mod surroundings;
pub(crate) mod web;
mod world;

use std::sync::{Arc, Mutex};

use soulshale_plugin::prelude::*;
use soulshale_plugin::services::{self, ServicePriority};
use soulshale_plugin::{Concurrent, ConcurrentPlugin};

use crate::logic::permissions;
use crate::logic::tools::Cooldowns;
use crate::{commands, events, tools};
use service::Core;

/// The plugin.
#[derive(Debug)]
pub struct SoulMap {
    pub(crate) core: Arc<Core>,
    /// When agents last asked maps to update.
    pub(crate) asked: Mutex<Cooldowns>,
}

impl ConcurrentPlugin for SoulMap {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        for (node, default) in permissions::ALL {
            let default = match default {
                permissions::Default::True => PermissionDefault::True,
                permissions::Default::Op => PermissionDefault::Op,
                permissions::Default::False => PermissionDefault::False,
            };
            load.permission(node, default)?;
        }
        commands::register(load)?;
        events::register(load)?;
        web::register(load)?;
        tools::register(load)?;

        let core = Arc::new(Core::new(soulshale_plugin::data_dir()?));
        let asked = Arc::downgrade(&core);
        services::register_placeholders(
            "soulmap",
            ServicePriority::Normal,
            move |player, params| {
                let core = asked.upgrade()?;
                let player = player.and_then(|player| core.running()?.live.player(player));
                core.view().resolve(params, player.as_ref())
            },
        )?;
        Ok(SoulMap {
            core,
            asked: Mutex::default(),
        })
    }

    fn enable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        // The worlds exist now. Everything slow happens on a thread of its own.
        self.core
            .start()
            .map_err(|e| Error::msg(format!("cannot start a thread: {e}")))
    }

    fn disable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        self.core.stop();
        Ok(())
    }
}
