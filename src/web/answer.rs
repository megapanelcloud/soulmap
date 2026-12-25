//! What a request asks and what it gets back.

use std::fs::File;
use std::sync::Arc;

/// A request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// The decoded path without the query, starting with a slash.
    pub path: String,
    /// Whether the client reads gzip.
    pub gzip: bool,
    /// `If-None-Match`.
    pub known: Option<String>,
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
    /// The live events of a channel, until the viewer leaves.
    Events(String),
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

    /// The live events of a channel.
    pub fn events(channel: &str) -> Response {
        Response::status(200).body(Body::Events(channel.to_owned()))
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

/// Whether `Accept-Encoding` allows gzip.
pub fn accepts_gzip(value: &str) -> bool {
    let quality = |coding: &str| {
        let mut parts = coding.split(';').skip(1).map(str::trim);
        let q = parts.find_map(|part| part.strip_prefix("q=").or_else(|| part.strip_prefix("Q=")));
        q.is_none_or(|q| q.parse::<f32>().is_ok_and(|q| q > 0.0))
    };
    let named = |name: &str| {
        let mut codings = value.split(',');
        codings.find(|c| {
            c.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case(name)
        })
    };
    named("gzip").or_else(|| named("*")).is_some_and(quality)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
