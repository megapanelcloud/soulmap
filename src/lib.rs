//! SoulMap: a 3D web map for Soulshale servers, a native port of
//! [BlueMap](https://github.com/BlueMap-Minecraft/BlueMap).
//!
//! From the world to the browser: [`engine::map::World`] gives chunks as NBT, [`logic::chunk`]
//! decodes them, [`logic::resources`] knows how blocks look, [`logic::render`] makes tiles of
//! them, [`engine::map`] saves the tiles, [`engine::manager`] decides what is drawn when, and
//! [`web`] serves it. [`plugin`], [`commands`] and [`events`] are the only parts that talk to
//! the server; everything else works and is tested without one.

pub mod assets;
pub mod commands;
pub mod config;
pub mod download;
pub mod engine;
pub mod events;
pub mod logic;
pub mod map_config;
pub mod placeholders;
pub mod plugin;
pub mod storage;
pub mod tools;
pub mod web;

soulshale_plugin::export_plugin!(concurrent plugin::SoulMap);
