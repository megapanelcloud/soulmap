//! Sky light for chunks the server saved before it had computed their light.

use super::section::Section;

/// Raises the sky light of every column to at least what falls into it from straight above:
/// a chunk without `isLightOn` may hold sky light that is dark everywhere, which would draw
/// it black. Stored light that is brighter stays. `sections` from the bottom up.
pub(super) fn open(sections: &mut [Section]) {
    for column in 0..256 {
        open_column(sections, column);
    }
}

/// Air lets the light through, a full block stops it, everything else takes one level.
fn open_column(sections: &mut [Section], column: usize) {
    let mut level = 15;
    for section in sections.iter_mut().rev() {
        for y in (0..16).rev() {
            let cell = y << 8 | column;
            let Some(block) = section.blocks.get(cell) else {
                return;
            };
            if !block.is_air {
                if block.props.culling {
                    return;
                }
                level -= 1;
            }
            section.sky.raise(cell, level);
            if level == 0 {
                return;
            }
        }
    }
}
