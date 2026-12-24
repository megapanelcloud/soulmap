//! What only the owner of a player's world can tell: asked there, read at the next update.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use soulshale_plugin::WorldHandle;
use soulshale_plugin::prelude::*;

use crate::engine::map::lock;
use crate::logic::players::Details;

/// The players of each world, with where their heads are.
pub type ByWorld = BTreeMap<u32, (WorldHandle, Vec<(Uuid, Vec3)>)>;

/// What is known about somebody's surroundings, and when it was asked.
#[derive(Default)]
pub struct Surroundings {
    asked: Arc<Mutex<HashMap<u128, (Details, Instant)>>>,
}

impl Surroundings {
    /// What was asked last, if that is not older than `limit`.
    pub fn last(&self, player: u128, limit: Duration) -> Option<Details> {
        lock(&self.asked)
            .get(&player)
            .filter(|(_, at)| at.elapsed() < limit)
            .map(|(details, _)| *details)
    }

    /// Asks the owner of each world about its players.
    pub fn ask(&self, worlds: ByWorld) {
        lock(&self.asked).retain(|_, (_, at)| at.elapsed() < Duration::from_secs(600));
        for (world, players) in worlds.into_values() {
            let asked = Arc::clone(&self.asked);
            let task = scheduler::run_on(Owner::World(world), 0, move |ctx| {
                for (player, eye) in players {
                    let entity = ctx.entity(player);
                    // Somebody who left or changed worlds in between.
                    let (Ok(sneaking), Ok(invisible)) = (entity.sneaking(), entity.invisible())
                    else {
                        continue;
                    };
                    let block = |v: f64| v.floor() as i32;
                    let place = BlockPos {
                        x: block(eye.x),
                        y: block(eye.y),
                        z: block(eye.z),
                    };
                    let light = ctx.world(world).light(place).ok();
                    let details = Details {
                        sneaking,
                        invisible,
                        sky_light: light.as_ref().map_or(15, |l| l.sky.min(15) as u8),
                        block_light: light.as_ref().map_or(15, |l| l.block.min(15) as u8),
                    };
                    lock(&asked).insert(player.to_u128(), (details, Instant::now()));
                }
                Ok(())
            });
            // The world is being unloaded.
            let _ = task;
        }
    }
}
