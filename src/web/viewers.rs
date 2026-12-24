//! Live events: who listens to a map, and what they are told.

use super::*;

/// Events a slow viewer may be behind before it is dropped (its browser connects again).
pub(super) const BACKLOG: usize = 256;

/// How often a quiet stream says that it is still there.
pub(super) const KEEP_ALIVE: Duration = Duration::from_secs(20);

/// Somebody with live events.
#[derive(Debug)]
pub(super) struct Viewer {
    pub(super) events: SyncSender<Arc<str>>,
    /// Gone with their connection.
    pub(super) connection: Weak<()>,
}

impl SiteMap {
    pub(super) fn send(&self, event: &str, data: &str) {
        let mut viewers = lock(&self.viewers);
        if viewers.is_empty() {
            return;
        }
        let text: Arc<str> = format!("event: {event}\ndata: {data}\n\n").into();
        viewers.retain(|viewer| match viewer.events.try_send(Arc::clone(&text)) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        });
    }

    pub(super) fn set(&self, place: &Mutex<Shared>, event: &str, json: String) {
        let mut place = lock(place);
        if **place != json.as_bytes() {
            self.send(event, &json);
            *place = Arc::new(json.into_bytes());
        }
    }

    pub(super) fn stream(&self) -> Response {
        let (sender, receiver) = sync_channel(BACKLOG);
        let connection = Arc::new(());
        let viewer = Viewer {
            events: sender.clone(),
            connection: Arc::downgrade(&connection),
        };
        let mut viewers = lock(&self.viewers);
        viewers.retain(|viewer| viewer.connection.strong_count() > 0);
        viewers.push(viewer);
        drop(viewers);
        // What changed between the page's own request and this one. The viewer is listening
        // already, and `set` holds the same lock: nothing newer is told before what is older.
        for (event, place) in [("player", &self.players), ("marker", &self.markers)] {
            let json = lock(place);
            let text = format!(
                "event: {event}\ndata: {}\n\n",
                String::from_utf8_lossy(&json)
            );
            let _ = sender.try_send(text.into());
        }
        // The stream ends when the list drops its sender.
        drop(sender);
        Response::status(200)
            .with("Content-Type", "text/event-stream")
            .with("Cache-Control", "no-store")
            // Proxies must pass events on at once.
            .with("X-Accel-Buffering", "no")
            .body(Body::Stream(Box::new(move |out| {
                let _connection = connection;
                stream(out, &receiver, KEEP_ALIVE)
            })))
    }
}

/// Writes events until the viewer leaves or the site is replaced.
pub(super) fn stream(
    out: &mut dyn Write,
    events: &Receiver<Arc<str>>,
    quiet: Duration,
) -> io::Result<()> {
    out.write_all(b"retry: 3000\n\n")?;
    loop {
        match events.recv_timeout(quiet) {
            Ok(text) => out.write_all(text.as_bytes())?,
            Err(RecvTimeoutError::Timeout) => out.write_all(b":\n\n")?,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        out.flush()?;
    }
}
