//! What Soul2Web is asked for, and what it says about the map's address.

use soul2web_api::OwnAddress;

use super::*;
use crate::config::WebServer;
use crate::logic::address;
use crate::plugin::web;

/// How long Soul2Web takes at most to open an address it was asked for.
const SETTLE: Duration = Duration::from_millis(1500);

/// What was seen of Soul2Web lately, for those who must not wait for it.
#[derive(Debug, Default)]
pub(super) struct Seen {
    /// Those who have a map open.
    pub viewers: u32,
    pub address: Option<OwnAddress>,
}

impl Core {
    /// The web server's settings Soul2Web is to follow; `None` while there is nothing to serve.
    pub fn served(&self) -> Option<WebServer> {
        lock(&self.served).clone()
    }

    /// Has Soul2Web follow these settings and the maps that run now.
    pub(super) fn serve(&self, served: Option<WebServer>) {
        *lock(&self.served) = served;
        *lock(&self.seen) = Seen::default();
        self.ask_again();
    }

    /// Has Soul2Web ask again for the address and the folders. Without Soul2Web nothing
    /// happens.
    pub(super) fn ask_again(&self) {
        let _ = soul2web_api::refresh();
    }

    /// Soul2Web came, or came again: it knows nothing of what was told before.
    pub fn soul2web_came(&self) {
        self.task(Task::Soul2Web);
    }

    pub(super) fn tell_soul2web(&self) {
        if let Some(running) = self.running() {
            running.web.forgotten();
        }
        self.ask_again();
    }

    /// How the web map is, as last seen: a word, the address for players and what keeps it
    /// from being there.
    pub fn web_state(&self, c: &WebServer) -> (&'static str, Option<String>, Option<String>) {
        if !c.enabled {
            return ("off", None, None);
        }
        if !web::has_soul2web() {
            return ("needs-soul2web", None, None);
        }
        let seen = lock(&self.seen).address.clone();
        let url = Some(self.url(c));
        match seen {
            Some(a) if a.open => ("open", url, None),
            Some(a) => ("failed", url, Some(a.problem)),
            None => ("starting", url, None),
        }
    }

    /// The address players are given.
    pub fn url(&self, c: &WebServer) -> String {
        let configured = web::configured(c);
        match &lock(&self.seen).address {
            Some(open) => address::link_base(&configured, &open.listen, &open.url),
            None => configured.url,
        }
    }

    /// Asks Soul2Web how the address is and logs what changed.
    pub(super) fn look_at_web(&self) {
        let Some(c) = self.served().filter(|c| c.enabled) else {
            *lock(&self.seen) = Seen::default();
            return;
        };
        let viewers = soul2web_api::live_connections().unwrap_or(0);
        let now = soul2web_api::own_address();
        let mut seen = lock(&self.seen);
        let state = |a: &OwnAddress| (a.open, a.listen.clone(), a.url.clone(), a.problem.clone());
        let changed = now.as_ref().map(state) != seen.address.as_ref().map(state);
        let address = now.clone();
        *seen = Seen { viewers, address };
        drop(seen);
        match now {
            Some(a) if changed && a.open => {
                soulshale_plugin::info!("web server on {}, for players: {}", a.listen, self.url(&c))
            }
            // The maps are still drawn; the port can be changed with a reload.
            Some(a) if changed => soulshale_plugin::error!("the web server: {}", a.problem),
            // It was there: a server without it is reported after the start.
            None if changed && !web::has_soul2web() => soulshale_plugin::warn!(
                "Soul2Web no longer answers: the web map is offline until it is back, the maps \
                 are still drawn"
            ),
            _ => {}
        }
    }

    /// After a start or reload: waits for Soul2Web and says what keeps the map offline.
    pub(super) fn check_web(&self) -> Option<Message> {
        self.served().filter(|c| c.enabled)?;
        // `soul2web-api` has logged it after the start; who reloads is told here.
        if !web::has_soul2web() {
            let (major, minor) = address::NEEDED;
            return Some(problem("soulmap.status.web-needs").arg(format!("{major}.{minor}.0")));
        }
        let end = Instant::now() + SETTLE;
        while Instant::now() < end && !self.stopping.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.look_at_web();
        let seen = lock(&self.seen);
        let address = seen.address.as_ref().filter(|a| !a.open)?;
        Some(problem("soulmap.status.web-failed").arg(&address.problem))
    }

    /// Those who have a map open.
    pub(crate) fn viewers(&self) -> u32 {
        lock(&self.seen).viewers
    }

    /// Whether the address is open.
    pub(super) fn is_online(&self) -> bool {
        lock(&self.seen).address.as_ref().is_some_and(|a| a.open)
    }
}
