//! A world of the server as the renderer reads it.

use std::io;
use std::path::PathBuf;

use soulshale_plugin::abi::worlds::{environment, world_flag};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{ErrorCode, WorldHandle};

use crate::engine::map;
use crate::logic::grid::Cell;
use crate::map_config::Environment;
use crate::storage::tiles::list_regions;

/// What the server says about a world.
#[derive(Clone, Debug)]
pub struct Facts {
    /// The handle, valid until the world is unloaded.
    pub handle: WorldHandle,
    /// Its key, e.g. `minecraft:overworld`.
    pub key: String,
    /// The key of its dimension type.
    pub kind: String,
    /// What it is like.
    pub environment: Environment,
    pub folder: PathBuf,
}

/// Copies a string of a record the server lends for the time of a callback.
#[allow(unsafe_code, reason = "the only way to read a string of `WorldInfo`")]
fn text(s: soulshale_plugin::abi::Str) -> String {
    // SAFETY: called inside `World::info`'s callback, during which the server's strings live.
    unsafe { s.to_str() }.unwrap_or_default().to_owned()
}

/// The loaded worlds. The server's list also has those that were unloaded.
pub fn loaded() -> Result<Vec<Facts>> {
    let mut found = Vec::new();
    for world in World::all()? {
        world.info(|info| {
            if info.flags & world_flag::LOADED == 0 {
                return;
            }
            found.push(Facts {
                handle: world.0,
                key: text(info.dimension),
                kind: text(info.dimension_type),
                environment: match info.environment {
                    environment::NETHER => Environment::Nether,
                    environment::THE_END => Environment::End,
                    _ => Environment::Normal,
                },
                folder: PathBuf::from(text(info.dimension_dir)),
            });
        })?;
    }
    Ok(found)
}

/// The chunks of a world, for the render threads.
#[derive(Debug)]
pub struct ServerWorld {
    handle: WorldHandle,
    regions: PathBuf,
}

impl ServerWorld {
    /// The chunks of a loaded world.
    pub fn new(facts: &Facts) -> ServerWorld {
        ServerWorld {
            handle: facts.handle,
            regions: facts.folder.join("region"),
        }
    }
}

impl map::World for ServerWorld {
    fn chunks(&self, chunks: &[Cell]) -> std::result::Result<Vec<Option<Vec<u8>>>, String> {
        let places: Vec<(i32, i32)> = chunks.iter().map(|cell| (cell.x, cell.z)).collect();
        let captures = World(self.handle).capture_chunks(&places);
        let captures = captures.map_err(|e| format!("cannot read chunks: {e}"))?;
        captures
            .into_iter()
            .map(|capture| match capture.nbt() {
                Ok(nbt) => Ok(Some(nbt)),
                // Never generated.
                Err(error) if error.code() == ErrorCode::NotFound => Ok(None),
                Err(error) => Err(format!("cannot read a chunk: {error}")),
            })
            .collect()
    }

    fn regions(&self) -> io::Result<Vec<(Cell, u64)>> {
        if self
            .regions
            .parent()
            .is_none_or(|parent| parent.as_os_str().is_empty())
        {
            return Err(io::Error::other("the world has no folder yet"));
        }
        list_regions(&self.regions)
    }
}
