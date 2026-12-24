//! The render threads and the thread that keeps order.

use super::queue::plan;
use super::*;

impl State {
    pub(super) fn may_draw(&self) -> bool {
        let held = self.paused || self.stopping || self.crowded || self.unsaved;
        !held && self.drawing < self.allowed
    }

    /// The next job: changed parts of any map first.
    pub(super) fn next(&mut self) -> Option<(Arc<Map>, Cell, bool)> {
        if !self.may_draw() {
            return None;
        }
        let now = Instant::now();
        let mut found = None;
        for (i, queue) in self
            .queues
            .iter_mut()
            .enumerate()
            .filter(|(_, q)| q.is_open())
        {
            if let Some(job) = queue.next_dirty(now) {
                found = Some((i, job));
                break;
            }
        }
        if found.is_none() {
            // Maps in their order: the first one is complete first.
            for (i, queue) in self
                .queues
                .iter_mut()
                .enumerate()
                .filter(|(_, q)| q.is_open())
            {
                if let Some(job) = queue.next_scan() {
                    found = Some((i, job));
                    break;
                }
            }
        }
        let (map, job) = found?;
        let queue = &mut self.queues[map];
        queue.running.insert(job);
        self.drawing += 1;
        Some((Arc::clone(&queue.map), job, queue.force.remove(&job)))
    }
}

impl Shared {
    pub(super) fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub(super) fn wait<'a>(
        &self,
        state: MutexGuard<'a, State>,
        time: Duration,
    ) -> MutexGuard<'a, State> {
        self.wake
            .wait_timeout(state, time)
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    /// A render thread.
    pub(super) fn draw(&self) {
        loop {
            let mut state = self.lock();
            let (map, job, force) = loop {
                if state.stopping {
                    return;
                }
                match state.next() {
                    Some(next) => break next,
                    // Changed parts get ready with time, without a wake-up.
                    None => state = self.wait(state, Duration::from_millis(250)),
                }
            };
            drop(state);

            let result = catch_unwind(AssertUnwindSafe(|| map.render_job(job, force)))
                .unwrap_or_else(|_| Err("the renderer panicked".to_owned()));
            if let Ok(done) = &result {
                if done.too_complex {
                    self.host.warn(&format!(
                        "map {}: a tile near x {} z {} has too many faces, some are missing",
                        map.id,
                        job.x.saturating_mul(JOB),
                        job.z.saturating_mul(JOB),
                    ));
                }
                if map.config.enable_hires {
                    for &tile in &done.changed {
                        self.host.tile_changed(&map.id, (0, tile));
                    }
                }
            }

            let mut state = self.lock();
            state.drawing -= 1;
            let Some(queue) = state.queue_mut(&map) else {
                drop(state);
                self.wake.notify_all();
                continue;
            };
            queue.running.remove(&job);
            match result {
                Ok(_) => {
                    queue.failed.remove(&job);
                    queue.finish(job, true);
                }
                Err(error) => {
                    let tries = queue.failed.entry(job).or_insert(0);
                    *tries += 1;
                    let tries = *tries;
                    if tries < ATTEMPTS {
                        let pause = Duration::from_secs(1 << (2 * tries).min(8));
                        queue.dirty.insert(job, Instant::now() + pause);
                        if force {
                            queue.force.insert(job);
                        }
                    } else {
                        queue.failed.remove(&job);
                        queue.finish(job, false);
                    }
                    if tries == 1 || tries == ATTEMPTS {
                        let end = if tries == 1 {
                            "trying again"
                        } else {
                            "left out for now"
                        };
                        let id = queue.map.id.clone();
                        drop(state);
                        self.host.warn(&format!("map {id}: {error} ({end})"));
                        self.wake.notify_all();
                        continue;
                    }
                }
            }
            drop(state);
            self.wake.notify_all();
        }
    }

    /// The thread that keeps order: load, full updates, saving, deleting.
    pub(super) fn coordinate(&self) {
        let mut saved = Instant::now();
        let mut looked = Instant::now();
        loop {
            self.adapt();
            let task = {
                let mut state = self.lock();
                if state.stopping {
                    return;
                }
                match state.tasks.pop_front() {
                    Some(task) => {
                        state.working = true;
                        Some(task)
                    }
                    None => {
                        state = self.wait(state, Duration::from_millis(500));
                        drop(state);
                        None
                    }
                }
            };
            match task {
                Some(Task::Scan { map, force }) => self.scan(&map, force),
                Some(Task::Purge { map }) => self.purge(&map),
                None => {}
            }
            self.lock().working = false;
            let every = self.limits.full_update;
            if !every.is_zero() && looked.elapsed() >= every {
                looked = Instant::now();
                let mut state = self.lock();
                // One that is still busy with the last update goes on with it.
                let due: Vec<Task> = state
                    .queues
                    .iter()
                    .filter(|queue| queue.is_open() && queue.pass.is_none())
                    .map(|queue| Task::Scan {
                        map: Arc::clone(&queue.map),
                        force: false,
                    })
                    .collect();
                state.tasks.extend(due);
            }
            // A finished map is saved at once, so the far view shows all of it.
            let mut finished = Vec::new();
            for queue in &mut self.lock().queues {
                let now = queue.pass.is_none();
                if now && !queue.complete {
                    finished.push(Arc::clone(&queue.map));
                }
                queue.complete = now;
            }
            for map in &finished {
                self.host.info(&format!(
                    "map {} is up to date ({} tiles drawn since the start)",
                    map.id,
                    map.drawn.load(Ordering::Relaxed),
                ));
            }
            if !finished.is_empty() || saved.elapsed() >= self.limits.save {
                self.save();
                saved = Instant::now();
            }
        }
    }

    /// Fits the number of threads to the server's load.
    pub(super) fn adapt(&self) {
        let (mspt, players) = self.host.load();
        let most = self.limits.threads.max(1);
        let mut state = self.lock();
        let crowded = self.limits.max_players > 0 && players >= self.limits.max_players;
        let allowed = if self.limits.max_mspt <= 0.0 {
            most
        } else if mspt > self.limits.max_mspt {
            (state.allowed / 2).max(1)
        } else {
            (state.allowed + 1).min(most)
        };
        let more = allowed > state.allowed || (state.crowded && !crowded);
        state.crowded = crowded;
        state.allowed = allowed;
        drop(state);
        if more {
            self.wake.notify_all();
        }
    }

    pub(super) fn scan(&self, map: &Arc<Map>, force: bool) {
        match map.world.regions() {
            Ok(files) => {
                let found = plan(map, &files, force);
                let mut state = self.lock();
                let queue = state.queue_mut(map);
                let added = queue.map_or(0, |queue| queue.take(found, force));
                drop(state);
                if added > 0 {
                    let id = &map.id;
                    self.host
                        .info(&format!("map {id}: {} tiles to look at", added * 16));
                    self.wake.notify_all();
                }
            }
            Err(error) => {
                self.host.warn(&format!(
                    "map {}: cannot list the region files: {error}",
                    map.id
                ));
            }
        }
    }

    pub(super) fn purge(&self, map: &Arc<Map>) {
        let mut state = self.lock();
        let Some(queue) = state.queue_mut(map) else {
            return;
        };
        queue.closed = true;
        while state
            .queue_mut(map)
            .is_some_and(|queue| !queue.running.is_empty())
            && !state.stopping
        {
            state = self.wait(state, Duration::from_millis(250));
        }
        if state.stopping {
            return;
        }
        let Some(queue) = state.queue_mut(map) else {
            return;
        };
        queue.clear();
        drop(state);
        match map.purge() {
            Ok(()) => self
                .host
                .info(&format!("map {}: all tiles deleted", map.id)),
            Err(error) => {
                self.host
                    .warn(&format!("map {}: cannot delete its tiles: {error}", map.id));
            }
        }
        if let Some(queue) = self.lock().queue_mut(map) {
            queue.closed = false;
        }
        self.scan(map, false);
    }

    pub(super) fn save(&self) {
        let maps: Vec<Arc<Map>> = self
            .lock()
            .queues
            .iter()
            .map(|queue| Arc::clone(&queue.map))
            .collect();
        let mut failed = None;
        for map in maps {
            match map.flush() {
                Ok(written) => {
                    for update in written {
                        self.host.tile_changed(&map.id, update);
                    }
                }
                Err(error) => failed = Some(format!("map {}: cannot save: {error}", map.id)),
            }
        }
        let before = std::mem::replace(&mut self.lock().unsaved, failed.is_some());
        // Once: every save would say it again.
        match failed {
            Some(warning) if !before => self.host.warn(&format!(
                "{warning} (drawing waits until it can be saved again)"
            )),
            None if before => self.host.info("saving works again, drawing continues"),
            _ => {}
        }
    }
}
