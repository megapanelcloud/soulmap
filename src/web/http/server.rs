//! Accepts connections and answers their requests.

use super::*;

/// A running server.
pub struct Server {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    open: Arc<Open>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Server({})", self.address)
    }
}

impl Server {
    /// Listens and answers with `handler`.
    pub fn start(
        ip: IpAddr,
        port: u16,
        limits: Limits,
        handler: Arc<dyn Handler>,
    ) -> io::Result<Server> {
        let listener = TcpListener::bind((ip, port))?;
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let open = Arc::new(Open::default());
        let shared = (Arc::clone(&stop), Arc::clone(&open));
        let rates = Rates::new(limits.requests, limits.requests_per_address, Instant::now());
        let rates = Arc::new(rates);
        let thread = std::thread::Builder::new()
            .name("soulmap-web".to_owned())
            .spawn(move || accept(&listener, &shared.0, &shared.1, limits, &rates, &handler))?;
        Ok(Server {
            address,
            stop,
            open,
            thread: Some(thread),
        })
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Open connections.
    pub fn connections(&self) -> usize {
        self.open.all.load(Ordering::Acquire)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wakes the thread that accepts.
        let ip = match self.address.ip() {
            ip if !ip.is_unspecified() => ip,
            IpAddr::V4(_) => IpAddr::from([127, 0, 0, 1]),
            IpAddr::V6(_) => IpAddr::from([0, 0, 0, 0, 0, 0, 0, 1]),
        };
        let woken =
            TcpStream::connect_timeout(&(ip, self.address.port()).into(), Duration::from_secs(1));
        if woken.is_ok()
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

pub(super) fn accept(
    listener: &TcpListener,
    stop: &Arc<AtomicBool>,
    open: &Arc<Open>,
    limits: Limits,
    rates: &Arc<Rates>,
    handler: &Arc<dyn Handler>,
) {
    for stream in listener.incoming() {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let Ok(mut stream) = stream else {
            // Out of file handles, for example: do not spin.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let _ = stream.set_write_timeout(Some(WRITE_TIME));
        let _ = stream.set_nodelay(true);
        let ip = stream.peer_addr().ok().map(|peer| peer.ip());
        let (counted, fits) = Counted::new(open, ip, limits);
        if !fits {
            // Reads what is there already: closing with unread data would drop the answer too.
            let _ = stream
                .set_nonblocking(true)
                .and_then(|()| stream.read(&mut [0; 4096]));
            let _ = write_response(&mut stream, Response::status(503), false, false);
            continue;
        }
        let (handler, stop) = (Arc::clone(handler), Arc::clone(stop));
        let rates = Arc::clone(rates);
        let thread = std::thread::Builder::new()
            .name("soulmap-web-client".to_owned())
            .stack_size(256 << 10)
            .spawn(move || {
                let counted = counted;
                let allowed = || rates.allow(counted.client, Instant::now());
                let _ = serve(&mut stream, &stop, &allowed, handler.as_ref());
            });
        // Without a thread the connection just closes.
        drop(thread);
    }
}

/// Answers the requests of one connection; `allowed` counts each against the limits.
pub(super) fn serve(
    stream: &mut TcpStream,
    stop: &AtomicBool,
    allowed: &dyn Fn() -> bool,
    handler: &dyn Handler,
) -> io::Result<()> {
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        let mut started = Instant::now();
        let request = loop {
            match parse(&bytes) {
                Parsed::Request(request, length) => {
                    bytes.drain(..length);
                    break request;
                }
                Parsed::Refused(status) => {
                    return write_response(stream, Response::status(status), false, false);
                }
                Parsed::Partial => {}
            }
            let limit = if bytes.is_empty() {
                IDLE_TIME
            } else {
                HEAD_TIME
            };
            let left = limit.saturating_sub(started.elapsed());
            if left.is_zero() || stop.load(Ordering::Acquire) {
                return Ok(());
            }
            // Short waits, so that a stopping server closes idle connections soon.
            stream.set_read_timeout(Some(left.min(Duration::from_secs(1))))?;
            let mut buffer = [0; 4096];
            match stream.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(count) => {
                    // The time for a head begins with its first byte.
                    if bytes.is_empty() {
                        started = Instant::now();
                    }
                    bytes.extend_from_slice(&buffer[..count]);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        };
        let response = if allowed() {
            handler.handle(&request)
        } else {
            too_many(&request)
        };
        let stays = request.keep_alive
            && !matches!(response.body, Body::Stream(_))
            && !stop.load(Ordering::Acquire);
        write_response(stream, response, request.head_only, stays)?;
        if !stays {
            return Ok(());
        }
    }
}

/// The answer to a request above the limit. The map's page says so and asks again by itself; for
/// everything else the web app shows its own notice.
fn too_many(request: &Request) -> Response {
    let response = Response::status(429).with("Retry-After", "1");
    if !matches!(request.path.as_str(), "/" | "/index.html") {
        return response;
    }
    response
        .with("Content-Type", "text/html; charset=utf-8")
        .with("Refresh", "3")
        .body(Body::Static(include_bytes!("../busy.html")))
}
