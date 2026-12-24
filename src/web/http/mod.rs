//! A small HTTP/1.1 server for files: GET and HEAD, connections that stay open, limits on
//! everything a client can send.

mod clients;
mod parse;
mod rate;
mod server;
mod write;

use clients::{Counted, Open};
use parse::{Parsed, parse};
use rate::Rates;
pub use server::Server;
use write::{WRITE_TIME, write_response};

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The most a request's head may have.
const MAX_HEAD: usize = 16 << 10;
/// How long a client may take to send a request once it began one.
const HEAD_TIME: Duration = Duration::from_secs(10);
/// How long a connection stays open without a request.
const IDLE_TIME: Duration = Duration::from_secs(30);

/// How many connections and requests are answered.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// All of them.
    pub all: usize,
    /// Those of one address of the internet, so that it cannot take all; 0: no limit.
    pub per_address: usize,
    /// Requests per second of everybody; 0: no limit.
    pub requests: u32,
    /// Requests per second of one address of the internet; 0: no limit.
    pub requests_per_address: u32,
}

/// A request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// The decoded path without the query, starting with a slash.
    pub path: String,
    /// Whether only the head is wanted.
    pub head_only: bool,
    /// Whether the client reads gzip.
    pub gzip: bool,
    /// `If-None-Match`.
    pub known: Option<String>,
    /// Whether the connection stays open.
    pub keep_alive: bool,
}

/// An answer.
pub struct Response {
    /// Its number, e.g. 200.
    pub status: u16,
    /// Extra lines of the head.
    pub headers: Vec<(&'static str, String)>,
    /// What it is.
    pub body: Body,
}

/// Writes to a connection until it ends.
pub type Stream = Box<dyn FnOnce(&mut dyn Write) -> io::Result<()> + Send>;

/// What an answer has inside.
pub enum Body {
    /// All of it.
    Bytes(Vec<u8>),
    /// All of it, from the library itself.
    Static(&'static [u8]),
    /// All of it, kept once for every answer that sends it.
    Shared(Arc<Vec<u8>>),
    /// A file and its length, read while it is sent: memory does not grow with the connections.
    File(File, u64),
    /// Something that goes on until the client leaves; it gets the connection.
    Stream(Stream),
}

impl std::fmt::Debug for Response {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Response({}, {:?})", self.status, self.headers)
    }
}

impl Response {
    /// An answer without content.
    pub fn status(status: u16) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: Body::Static(&[]),
        }
    }

    /// Content of a type.
    pub fn ok(kind: &str, bytes: Vec<u8>) -> Response {
        Response::status(200)
            .with("Content-Type", kind)
            .body(Body::Bytes(bytes))
    }

    /// Adds a line to the head.
    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Response {
        self.headers.push((name, value.into()));
        self
    }

    /// Sets the content.
    pub fn body(mut self, body: Body) -> Response {
        self.body = body;
        self
    }

    /// The value of a line of the head.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Answers requests.
pub trait Handler: Send + Sync + 'static {
    /// The answer to a request.
    fn handle(&self, request: &Request) -> Response;
}

#[cfg(test)]
mod tests {
    use super::clients::client_of;
    use super::parse::accepts_gzip;
    use super::write::send;
    use super::*;

    fn request(text: &str) -> Request {
        match parse(text.as_bytes()) {
            Parsed::Request(request, length) => {
                assert_eq!(length, text.len());
                request
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn requests_are_read() {
        let r = request(
            "GET /maps/a%20b/x.png?123 HTTP/1.1\r\naccept-encoding: br, GZIP;q=0.5\r\n\
             If-None-Match: \"1\"\r\n\r\n",
        );
        assert_eq!(
            (r.path.as_str(), r.gzip, r.keep_alive),
            ("/maps/a b/x.png", true, true)
        );
        assert_eq!(r.known.as_deref(), Some("\"1\""));
        assert_eq!(request("GET http://host/x HTTP/1.1\r\n\r\n").path, "/x");
        assert!(!request("GET / HTTP/1.0\r\n\r\n").keep_alive);
        assert!(!request("GET / HTTP/1.1\r\nConnection: Close\r\n\r\n").keep_alive);
        assert!(request("HEAD / HTTP/1.1\r\n\r\n").head_only);
        assert_eq!(parse(b"GET / HTTP/1.1\r\nHos"), Parsed::Partial);
    }

    #[test]
    fn bad_requests_are_refused() {
        for (text, status) in [
            ("POST / HTTP/1.1\r\n\r\n", 405),
            ("GET /%zz HTTP/1.1\r\n\r\n", 400),
            ("GET /%ff HTTP/1.1\r\n\r\n", 400),
            ("GET x HTTP/1.1\r\n\r\n", 400),
            ("\u{1}\u{2}\r\n\r\n", 400),
            ("GET / HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello", 400),
            ("GET / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n", 400),
        ] {
            assert_eq!(parse(text.as_bytes()), Parsed::Refused(status), "{text}");
        }
        let long = format!("GET /{} HTTP/1.1\r\n", "a".repeat(MAX_HEAD));
        assert_eq!(parse(long.as_bytes()), Parsed::Refused(431));
        let many = format!("GET / HTTP/1.1\r\n{}\r\n", "a: b\r\n".repeat(65));
        assert_eq!(parse(many.as_bytes()), Parsed::Refused(431));
    }

    #[test]
    fn gzip_is_only_used_when_wanted() {
        for (value, wanted) in [
            ("gzip", true),
            ("deflate, gzip;q=1.0", true),
            ("*", true),
            ("gzip;q=0", false),
            ("*, gzip;q=0", false),
            ("br", false),
            ("", false),
        ] {
            assert_eq!(accepts_gzip(value), wanted, "{value}");
        }
    }

    struct Echo;

    impl Handler for Echo {
        fn handle(&self, request: &Request) -> Response {
            if request.path == "/stream" {
                let run = |out: &mut dyn Write| out.write_all(b"data: 1\n\n");
                return Response::status(200).body(Body::Stream(Box::new(run)));
            }
            Response::ok("text/plain", request.path.clone().into_bytes())
                .with("X-Bad", "a\r\nInjected: 1")
        }
    }

    fn start(max: usize) -> Server {
        let limits = Limits {
            all: max,
            per_address: 0,
            requests: 0,
            requests_per_address: 0,
        };
        Server::start(IpAddr::from([127, 0, 0, 1]), 0, limits, Arc::new(Echo)).unwrap()
    }

    fn talk(server: &Server, text: &str) -> String {
        let mut stream = TcpStream::connect(server.address()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream.write_all(text.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    #[test]
    fn a_connection_answers_several_requests() {
        let server = start(8);
        let answer = talk(
            &server,
            "GET /a HTTP/1.1\r\n\r\nHEAD /bcd HTTP/1.1\r\n\r\nGET /e HTTP/1.1\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(answer.matches("HTTP/1.1 200 OK").count(), 3);
        assert!(answer.contains("\r\n\r\n/aHTTP/1.1") && answer.ends_with("\r\n\r\n/e"));
        assert!(answer.contains("Content-Length: 4") && !answer.contains("/bcd"));
        assert!(!answer.contains("Injected"));
    }

    #[test]
    fn streams_end_with_the_connection() {
        let answer = talk(&start(8), "GET /stream HTTP/1.1\r\n\r\n");
        assert!(answer.ends_with("\r\n\r\ndata: 1\n\n") && !answer.contains("Content-Length"));
    }

    #[test]
    fn too_many_connections_are_turned_away() {
        let server = start(1);
        let mut first = TcpStream::connect(server.address()).unwrap();
        first.write_all(b"GET /a HTTP/1.1\r\n\r\n").unwrap();
        first.read_exact(&mut [0; 15]).unwrap();
        // The answer comes without a request.
        assert!(talk(&server, "").starts_with("HTTP/1.1 503"));
        assert_eq!(server.connections(), 1);
        drop(first);
        let end = Instant::now() + Duration::from_secs(10);
        while server.connections() > 0 {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn too_many_requests_get_429() {
        let limits = Limits {
            all: 8,
            per_address: 0,
            requests: 1,
            requests_per_address: 0,
        };
        let ip = IpAddr::from([127, 0, 0, 1]);
        let server = Server::start(ip, 0, limits, Arc::new(Echo)).unwrap();
        let mut text = "GET /a HTTP/1.1\r\n\r\n".repeat(6);
        text.push_str("GET /a HTTP/1.1\r\nConnection: close\r\n\r\n");
        let answer = talk(&server, &text);
        // A burst of five seconds of the rate, then none; the connection stays.
        assert_eq!(answer.matches("HTTP/1.1 200 OK").count(), 5);
        assert_eq!(answer.matches("HTTP/1.1 429 Too Many Requests").count(), 2);
        assert!(answer.contains("Retry-After: 1\r\n"));
    }

    #[test]
    fn the_page_of_a_busy_map_asks_again_by_itself() {
        let limits = Limits {
            all: 8,
            per_address: 0,
            requests: 1,
            requests_per_address: 0,
        };
        let ip = IpAddr::from([127, 0, 0, 1]);
        let server = Server::start(ip, 0, limits, Arc::new(Echo)).unwrap();
        let mut text = "GET /a HTTP/1.1\r\n\r\n".repeat(5);
        text.push_str("GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
        let answer = talk(&server, &text);
        assert!(answer.contains("Refresh: 3\r\n"), "{answer}");
        assert!(answer.contains("The map is busy"));
    }

    #[test]
    fn a_stopped_server_frees_its_port() {
        let server = start(8);
        let address = server.address();
        drop(server);
        assert!(TcpStream::connect(address).is_err());
    }

    #[test]
    fn one_address_of_the_internet_cannot_take_every_connection() {
        let open = Arc::new(Open::default());
        let limits = Limits {
            all: 1000,
            per_address: 3,
            requests: 0,
            requests_per_address: 0,
        };
        let count = |text: &str| Counted::new(&open, text.parse().ok(), limits);
        let held: Vec<_> = (0..3).map(|_| count("203.0.113.5")).collect();
        assert!(held.iter().all(|(_, fits)| *fits));
        assert!(!count("203.0.113.5").1);
        assert!(!count("::ffff:203.0.113.5").1);
        assert!(count("203.0.113.6").1);
        drop(held);
        assert!(count("203.0.113.5").1);
        assert!(open.clients.lock().unwrap().is_empty());
        // A reverse proxy on this machine or in the local network is one address for everybody.
        for proxy in ["127.0.0.1", "172.17.0.1", "::1", "fd00::5"] {
            assert_eq!(client_of(proxy.parse().unwrap()), None, "{proxy}");
        }
        assert_eq!(
            client_of("2001:db8::1".parse().unwrap()),
            client_of("2001:db8::ffff".parse().unwrap())
        );
    }

    #[test]
    fn a_client_that_reads_too_slowly_is_cut_off() {
        let mut out = Vec::new();
        send(&mut out, b"abc", Instant::now() + Duration::from_secs(5)).unwrap();
        assert_eq!(out, b"abc");
        let late = send(&mut out, b"def", Instant::now()).unwrap_err();
        assert_eq!(late.kind(), io::ErrorKind::TimedOut);
    }
}
