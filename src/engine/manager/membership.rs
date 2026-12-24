//! Maps that come and go while the threads run.

use super::queue::Queue;
use super::*;

impl State {
    /// The queue of a map, unless it was taken out meanwhile.
    pub(super) fn queue_mut(&mut self, map: &Arc<Map>) -> Option<&mut Queue> {
        self.queues
            .iter_mut()
            .find(|queue| Arc::ptr_eq(&queue.map, map))
    }
}

impl Manager {
    /// Adds a map in its place and starts its first full update.
    pub fn add(&self, map: Arc<Map>) {
        let mut state = self.shared.lock();
        let sorting = map.config.sorting;
        let at = state
            .queues
            .iter()
            .position(|queue| queue.map.config.sorting > sorting)
            .unwrap_or(state.queues.len());
        state.queues.insert(at, Queue::new(Arc::clone(&map)));
        state.tasks.push_back(Task::Scan { map, force: false });
        drop(state);
        self.shared.wake.notify_all();
    }

    /// Takes a map out, waiting at most `patience` for its running jobs, and saves it.
    pub fn remove(&self, id: &str, patience: Duration) -> bool {
        let Some(map) = self.find(id) else {
            return false;
        };
        let mut state = self.shared.lock();
        if let Some(queue) = state.queue_mut(&map) {
            // No job of it starts any more.
            queue.closed = true;
        }
        let end = Instant::now() + patience;
        while state
            .queue_mut(&map)
            .is_some_and(|queue| !queue.running.is_empty())
            && Instant::now() < end
        {
            state = self.shared.wait(state, Duration::from_millis(50));
        }
        state.queues.retain(|queue| !Arc::ptr_eq(&queue.map, &map));
        state.tasks.retain(|task| !Arc::ptr_eq(task.map(), &map));
        drop(state);
        if let Err(error) = map.flush() {
            self.shared
                .host
                .warn(&format!("map {id}: cannot save: {error}"));
        }
        true
    }
}
