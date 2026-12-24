//! What one map still has to draw.

use super::*;

/// A full update of a map that is running.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pass {
    pub(super) total: usize,
    pub(super) done: usize,
    pub(super) started: Instant,
}

/// A region file whose jobs are not all done.
pub(super) struct OpenRegion {
    /// The file's modification time; none when the file is gone.
    pub(super) time: Option<u64>,
    pub(super) left: HashSet<Cell>,
}

pub(super) struct Queue {
    pub(super) map: Arc<Map>,
    /// Jobs of a full update, sorted from the middle outwards.
    pub(super) scan: VecDeque<Cell>,
    /// The same as a set.
    pub(super) scanned: HashSet<Cell>,
    /// Changed jobs and when they may be drawn.
    pub(super) dirty: HashMap<Cell, Instant>,
    /// Jobs whose tiles are all drawn again.
    pub(super) force: HashSet<Cell>,
    pub(super) running: HashSet<Cell>,
    pub(super) failed: HashMap<Cell, u32>,
    pub(super) open: HashMap<Cell, OpenRegion>,
    pub(super) pass: Option<Pass>,
    /// Set while the map is deleted or taken out.
    pub(super) closed: bool,
    /// Whether no full update was running when last looked.
    pub(super) complete: bool,
}

impl Queue {
    pub(super) fn new(map: Arc<Map>) -> Queue {
        Queue {
            map,
            scan: VecDeque::new(),
            scanned: HashSet::new(),
            dirty: HashMap::new(),
            force: HashSet::new(),
            running: HashSet::new(),
            failed: HashMap::new(),
            open: HashMap::new(),
            pass: None,
            closed: false,
            complete: true,
        }
    }

    pub(super) fn is_open(&self) -> bool {
        !self.closed && !self.map.frozen.load(Ordering::Relaxed)
    }

    pub(super) fn mark(&mut self, job: Cell, ready: Instant) {
        if !self.map.hides_job(job) {
            // The first change counts: steady building is drawn once per cooldown.
            self.dirty.entry(job).or_insert(ready);
        }
    }

    /// The changed job that waits longest, if its time has come.
    pub(super) fn next_dirty(&mut self, now: Instant) -> Option<Cell> {
        let ready = self
            .dirty
            .iter()
            .filter(|(job, at)| **at <= now && !self.running.contains(job));
        let job = ready
            .min_by_key(|(job, at)| (**at, **job))
            .map(|(&job, _)| job)?;
        self.dirty.remove(&job);
        Some(job)
    }

    pub(super) fn next_scan(&mut self) -> Option<Cell> {
        // What was drawn because of a change in the meantime is done.
        while self
            .scan
            .front()
            .is_some_and(|job| !self.scanned.contains(job))
        {
            self.scan.pop_front();
        }
        // A job that runs because of a change is checked again after it.
        let at = self
            .scan
            .iter()
            .take(64)
            .position(|job| !self.running.contains(job))?;
        self.scan.remove(at)
    }

    /// Adds jobs to the full update.
    pub(super) fn enqueue(&mut self, jobs: impl IntoIterator<Item = Cell>, force: bool) {
        let mut added = 0;
        for job in jobs {
            if force {
                self.force.insert(job);
            }
            if self.scanned.insert(job) {
                self.scan.push_back(job);
                added += 1;
            }
        }
        if added == 0 {
            return;
        }
        let middle = middle(&self.map);
        self.scan
            .make_contiguous()
            .sort_unstable_by_key(|job| (job.ring(middle), *job));
        match &mut self.pass {
            Some(pass) => pass.total += added,
            None => {
                self.pass = Some(Pass {
                    total: added,
                    done: 0,
                    started: Instant::now(),
                })
            }
        }
    }

    /// Queues what [`plan`] found. Returns the jobs added.
    pub(super) fn take(&mut self, plan: Plan, force: bool) -> usize {
        self.open.extend(plan.open);
        let before = self.scan.len();
        self.enqueue(plan.jobs, force);
        self.scan.len() - before
    }

    /// A job was drawn (or given up): its regions may be done.
    pub(super) fn finish(&mut self, job: Cell, success: bool) {
        for region in regions_of_job(job) {
            let Some(open) = self.open.get_mut(&region) else {
                continue;
            };
            if !open.left.contains(&job) {
                continue;
            }
            if !success {
                // Not done: the next full update looks at this region again.
                self.open.remove(&region);
                continue;
            }
            open.left.remove(&job);
            if open.left.is_empty() {
                let time = open.time;
                self.open.remove(&region);
                close_region(&mut lock(&self.map.regions), region, time);
            }
        }
        if self.scanned.remove(&job)
            && let Some(pass) = &mut self.pass
        {
            pass.done += 1;
        }
        if self.scanned.is_empty() {
            self.pass = None;
        }
    }

    pub(super) fn progress(&self) -> Progress {
        // Counted, not collected: placeholders ask this in the tick.
        let changed = self.dirty.keys().filter(|job| !self.scanned.contains(job));
        let queued = self.scanned.len() + changed.count();
        let eta = self.pass.filter(|pass| pass.done >= 4).map(|pass| {
            let left = pass.total.saturating_sub(pass.done);
            pass.started
                .elapsed()
                .mul_f64(left as f64 / pass.done as f64)
        });
        let jobs = self.pass.map(|pass| (pass.done, pass.total));
        let frozen = self.map.frozen.load(Ordering::Relaxed);
        Progress {
            queued,
            jobs,
            eta,
            frozen,
        }
    }

    pub(super) fn clear(&mut self) {
        self.scan.clear();
        self.scanned.clear();
        self.dirty.clear();
        self.force.clear();
        self.failed.clear();
        self.open.clear();
        self.pass = None;
    }
}

/// The job where a map opens: the middle of its full updates.
fn middle(map: &Map) -> Cell {
    let [x, z] = map.start;
    Cell::new(
        x.saturating_sub(TILE_OFFSET).div_euclid(JOB),
        z.saturating_sub(TILE_OFFSET).div_euclid(JOB),
    )
}

/// What comparing the region files with a map found.
pub(super) struct Plan {
    open: Vec<(Cell, OpenRegion)>,
    jobs: Vec<Cell>,
}

/// Compares the region files with a map. This takes long for a big world, so it needs no lock
/// of the queues, which every changed block waits for.
pub(super) fn plan(map: &Map, files: &[(Cell, u64)], force: bool) -> Plan {
    let new: Vec<(Cell, Option<u64>)> = {
        let regions = lock(&map.regions);
        let changed = files
            .iter()
            .filter(|&&(region, time)| force || regions.is_new(region, time));
        let changed = changed.map(|&(region, time)| (region, Some(time)));
        let gone = regions.gone(files).into_iter().map(|region| (region, None));
        changed.chain(gone).collect()
    };
    let mut jobs = BTreeSet::new();
    let (mut open, mut done) = (Vec::new(), Vec::new());
    for (region, time) in new {
        let left: HashSet<Cell> = jobs_of_region(region)
            .filter(|&job| !map.hides_job(job))
            .collect();
        jobs.extend(left.iter().copied());
        if left.is_empty() {
            done.push((region, time));
        } else {
            open.push((region, OpenRegion { time, left }));
        }
    }
    if !done.is_empty() {
        let mut regions = lock(&map.regions);
        for (region, time) in done {
            close_region(&mut regions, region, time);
        }
    }
    // In the order of the queue, which then has little left to sort.
    let middle = middle(map);
    let mut jobs: Vec<Cell> = jobs.into_iter().collect();
    jobs.sort_unstable_by_key(|job| (job.ring(middle), *job));
    Plan { open, jobs }
}

pub(super) fn close_region(regions: &mut Regions, region: Cell, time: Option<u64>) {
    match time {
        Some(time) => regions.done(region, time),
        None => regions.remove(region),
    }
}
