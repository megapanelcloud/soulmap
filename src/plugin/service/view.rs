//! What placeholders, commands and events ask a running plugin.

use super::*;

impl Core {
    pub(super) fn look(&self) -> View {
        let Some(running) = self.running() else {
            let phase = self.phase.read().unwrap_or_else(PoisonError::into_inner);
            let starting = matches!(&*phase, Phase::Starting(_));
            return View {
                status: if starting { "starting" } else { "off" },
                ..View::default()
            };
        };
        let (players, by_world) = running.live.visible();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |t| t.as_secs());
        let shown = running.manager.maps();
        let maps = shown.iter().filter_map(|map| {
            let progress = running.manager.progress(&map.id)?;
            let updated = map.updated.load(Ordering::Relaxed);
            Some(MapView {
                id: map.id.clone(),
                name: map.config.name.clone(),
                world: map.config.world.clone(),
                jobs: progress.jobs,
                eta: progress.eta,
                queued: progress.queued,
                frozen: progress.frozen,
                drawn: map.drawn.load(Ordering::Relaxed),
                updated: (updated > 0).then(|| now.saturating_sub(updated)),
                players: by_world.get(&map.config.world).copied().unwrap_or(0),
                perspective: map.config.enable_perspective_view,
            })
        });
        View {
            url: running.config.web_server.url(),
            status: match running.manager.activity().0 {
                Activity::Paused | Activity::Crowded => "paused",
                Activity::Rendering => "rendering",
                Activity::Idle => "idle",
            },
            maps: maps.collect(),
            players,
            viewers: running.web.site().viewers(),
        }
    }

    /// Whether an empty server must not go to sleep now.
    pub(super) fn needs_server(&self) -> bool {
        let Some(running) = self.running() else {
            let phase = self.phase.read().unwrap_or_else(PoisonError::into_inner);
            return matches!(&*phase, Phase::Starting(_));
        };
        (matches!(running.server, Some(Ok(_))) && running.config.web_server.keep_server_awake)
            || running.manager.activity().0 == Activity::Rendering
    }
}
