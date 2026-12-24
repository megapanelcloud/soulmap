//! The files of `assets/`, put here by `build.rs`: [`EXTENSIONS`] (BlueMap's resource packs with
//! models of chests, signs and the like) by name, and [`WEB`] (the web app): name, hash,
//! whether it is gzipped, bytes; both sorted by name.

include!(concat!(env!("OUT_DIR"), "/assets.rs"));
