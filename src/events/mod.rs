//! What the server tells: changed blocks and worlds that come and go.

use soulshale_plugin::Concurrent;
use soulshale_plugin::prelude::*;

use crate::logic::grid::Cell;
use crate::plugin::SoulMap;

/// A chunk as the server packs it into one number.
fn unpack(chunk: i64) -> Cell {
    Cell::new(chunk as i32, (chunk >> 32) as i32)
}

/// Registers the listeners.
pub fn register(load: &mut Load<SoulMap, Concurrent>) -> Result<()> {
    load.on::<event::ChunksSaved>().handle(|this, _, e| {
        let chunks: Vec<Cell> = e.chunks().iter().copied().map(unpack).collect();
        this.core.chunks_changed(e.world(), &chunks);
        Ok(())
    })?;
    // Building shows after the cooldown instead of with the next autosave.
    load.on::<event::BlockPlace>()
        .priority(Priority::MONITOR)
        .ignore_cancelled()
        .handle(|this, _, e| {
            block_changed(this, e.world(), e.pos());
            Ok(())
        })?;
    load.on::<event::BlockBreak>()
        .priority(Priority::MONITOR)
        .ignore_cancelled()
        .handle(|this, _, e| {
            block_changed(this, e.world(), e.pos());
            Ok(())
        })?;
    load.on::<event::WorldLoad>().handle(|this, _, _| {
        this.core.worlds_changed();
        Ok(())
    })?;
    load.on::<event::WorldUnload>()
        .priority(Priority::MONITOR)
        .ignore_cancelled()
        .handle(|this, _, _| {
            this.core.worlds_changed();
            Ok(())
        })?;
    Ok(())
}

fn block_changed(plugin: &SoulMap, world: WorldHandle, pos: BlockPos) {
    plugin
        .core
        .chunks_changed(world, &[Cell::new(pos.x >> 4, pos.z >> 4)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_chunks_are_read_as_the_server_packs_them() {
        for (x, z) in [(0, 0), (-1, 5), (7, -3), (-100, -200)] {
            let packed = (i64::from(x) & 0xFFFF_FFFF) | (i64::from(z) << 32);
            assert_eq!(unpack(packed), Cell::new(x, z));
        }
    }
}
