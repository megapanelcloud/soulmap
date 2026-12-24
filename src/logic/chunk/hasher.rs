//! The hash that says whether a tile has to be drawn again.

/// A fast hash that stays the same between versions of the plugin (it is saved).
#[derive(Debug)]
pub struct Hasher(u64);

impl Default for Hasher {
    fn default() -> Hasher {
        Hasher(0x9E37_79B9_7F4A_7C15)
    }
}

impl Hasher {
    /// Adds a number.
    pub fn write(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(29) ^ value).wrapping_mul(0xF135_7AEA_2E62_A9C5);
    }

    /// Adds a text.
    pub fn write_str(&mut self, text: &str) {
        for part in text.as_bytes().chunks(8) {
            let mut bytes = [0; 8];
            bytes[..part.len()].copy_from_slice(part);
            self.write(u64::from_le_bytes(bytes));
        }
        self.write(text.len() as u64);
    }

    /// The hash, never 0.
    pub fn finish(&self) -> u64 {
        let mut h = self.0;
        h ^= h >> 32;
        h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
        h ^= h >> 32;
        h.max(1)
    }
}
