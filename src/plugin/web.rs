//! The map's web server is Soul2Web: what SoulMap asks it for, answers it and sends to those
//! who watch.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};

use soul2web_api::prelude::*;
use soulshale_plugin::{Concurrent, ErrorCode, Load, Result};

use crate::config::WebServer;
use crate::logic::address::{self, Configured};
use crate::plugin::SoulMap;
use crate::plugin::service::Core;
use crate::web::{self, Audience, Body, accepts_gzip};

/// Viewers with live events, over all maps.
const MAX_VIEWERS: u32 = 4096;

/// Sent in place of players or markers that do not fit into a live event: the web app then
/// loads them over HTTP.
const RELOAD: &str = r#"{"reload":true}"#;

/// The viewers of the maps, on Soul2Web's live connections. Without Soul2Web there are none,
/// and sending to them fails without a word.
#[derive(Debug, Default)]
pub struct Viewers {
    /// A live event that did not fit has been logged.
    told: AtomicBool,
}

impl Audience for Viewers {
    fn tell(&self, channel: &str, event: &str, data: &str) {
        let _ = Live::channel(channel).event(event, data);
    }

    fn keep(&self, channel: &str, event: &str, data: &str) {
        let live = Live::channel(channel);
        let Err(error) = live.retain_event(event, data) else {
            return;
        };
        if matches!(error.code(), ErrorCode::NotFound | ErrorCode::Disabled) {
            return;
        }
        // A call between plugins takes 1 MiB, and Soul2Web keeps only so much. Nothing older may
        // stay behind for newcomers: an old player list could show somebody who hides since.
        if live.retain_event(event, RELOAD).is_err() {
            let _ = live.close();
        }
        if !self.told.swap(true, Ordering::Relaxed) {
            soulshale_plugin::warn!(
                "the {event} data of {channel} ({} KiB) does not fit into a live update: open \
                 pages load it over HTTP instead ({error})",
                data.len() / 1024
            );
        }
    }

    fn dismiss(&self, channel: &str) {
        let _ = Live::channel(channel).close();
    }
}

/// Whether the installed Soul2Web can serve the map. Soul2Web 0.1 does not tell its version.
pub fn has_soul2web() -> bool {
    soul2web_api::version().is_some_and(|version| address::is_new_enough(&version))
}

/// The config's words about the address.
pub fn configured(c: &WebServer) -> Configured {
    Configured {
        listen: SocketAddr::new(c.ip, c.port),
        public_url: c.public_url().to_owned(),
        url: c.url(),
    }
}

/// What Soul2Web is asked to open.
fn own_address(c: &WebServer) -> Address {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let public = Some(c.public_url()).filter(|url| address::is_plain(url));
    Address::new(c.ip.to_string(), c.port)
        .public_url(public.unwrap_or_default())
        .busy_page(include_str!("../web/busy.html"))
        .limits(AddressLimits {
            connections: count(c.max_connections),
            connections_per_address: count(c.max_connections_per_address),
            requests_per_second: c.max_requests_per_second,
            requests_per_second_per_address: c.max_requests_per_second_per_address,
            live_connections: MAX_VIEWERS,
            limit_local: false,
        })
}

/// Answers a request no folder answered.
fn route(core: &Core, request: &Request) -> Response {
    if !matches!(request.method(), "GET" | "HEAD") {
        return Response::new(405);
    }
    let Some(running) = core.running() else {
        return Response::new(503);
    };
    // Off means off, also below Soul2Web's own pages.
    if !running.config.web_server.enabled {
        return Response::not_found();
    }
    let asked = web::Request {
        path: request.path().to_owned(),
        gzip: request.header("accept-encoding").is_some_and(accepts_gzip),
        known: request.header("if-none-match").map(str::to_owned),
    };
    answer(running.web.site().respond(&asked))
}

/// SoulMap's answer as Soul2Web takes it.
fn answer(answer: web::Response) -> Response {
    let kind = answer.header("Content-Type").map(str::to_owned);
    let kind = kind.as_deref().unwrap_or("text/plain; charset=utf-8");
    let response = match answer.body {
        Body::Events(channel) => return Response::events(&channel),
        Body::Bytes(bytes) => Response::bytes(kind, bytes),
        Body::Static(bytes) => Response::bytes(kind, bytes),
        Body::Shared(bytes) => Response::bytes(kind, bytes.to_vec()),
        Body::File(file, length) => Response::reader(kind, std::io::Read::take(file, length)),
    };
    let headers = answer.headers.into_iter();
    headers
        .filter(|(name, _)| *name != "Content-Type")
        .fold(response.status(answer.status), |response, (name, value)| {
            response.header(name, value)
        })
}

/// Offers the map to Soul2Web.
pub fn register(load: &mut Load<SoulMap, Concurrent>) -> Result<()> {
    load.web("soulmap", "SoulMap")
        .description(Label::from("3D web map").de("3D-Weltkarte"))
        .concurrency(16)
        .address(|plugin, _| {
            let served = plugin.core.served().filter(|c| c.enabled);
            served.map(|c| own_address(&c))
        })
        .folders(|plugin, _| {
            let running = plugin.core.running();
            let running = running.filter(|r| r.config.web_server.enabled);
            running.map_or_else(Vec::new, |r| r.web.site().folders())
        })
        .http(|plugin, _, request| Ok(route(&plugin.core, request)))
        .register()
}
