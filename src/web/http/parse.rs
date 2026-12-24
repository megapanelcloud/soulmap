//! Reads a request's head.

use super::*;

/// Decodes `%20` and the like; `None` for what is no text.
pub(super) fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let digit = |b: Option<u8>| char::from(b?).to_digit(16);
            let value = digit(bytes.next())? * 16 + digit(bytes.next())?;
            out.push(value as u8);
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).ok()
}

/// Whether `Accept-Encoding` allows gzip.
pub(super) fn accepts_gzip(value: &str) -> bool {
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

/// What a request's head says.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Parsed {
    /// The request, and how long its head was.
    Request(Request, usize),
    /// Not all of it is there yet.
    Partial,
    /// The status to answer with before closing.
    Refused(u16),
}

pub(super) fn parse(bytes: &[u8]) -> Parsed {
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut head = httparse::Request::new(&mut headers);
    let length = match head.parse(bytes) {
        Ok(httparse::Status::Complete(length)) => length,
        Ok(httparse::Status::Partial) if bytes.len() >= MAX_HEAD => return Parsed::Refused(431),
        Ok(httparse::Status::Partial) => return Parsed::Partial,
        Err(httparse::Error::TooManyHeaders) => return Parsed::Refused(431),
        Err(_) => return Parsed::Refused(400),
    };
    let head_only = match head.method {
        Some("GET") => false,
        Some("HEAD") => true,
        _ => return Parsed::Refused(405),
    };
    let target = head.path.unwrap_or("/");
    // Some clients send the whole address.
    let target = target
        .strip_prefix("http://")
        .or_else(|| target.strip_prefix("https://"))
        .map_or(target, |rest| rest.find('/').map_or("/", |at| &rest[at..]));
    let path = target.split(['?', '#']).next().unwrap_or("/");
    let Some(path) = percent_decode(path).filter(|p| p.starts_with('/')) else {
        return Parsed::Refused(400);
    };
    let mut request = Request {
        path,
        head_only,
        keep_alive: head.version == Some(1),
        ..Request::default()
    };
    for header in head.headers.iter() {
        let Ok(value) = std::str::from_utf8(header.value) else {
            continue;
        };
        let is = |name: &str| header.name.eq_ignore_ascii_case(name);
        if is("Accept-Encoding") {
            request.gzip = accepts_gzip(value);
        } else if is("If-None-Match") {
            request.known = Some(value.to_owned());
        } else if is("Connection") {
            request.keep_alive = !value.to_ascii_lowercase().contains("close");
        } else if is("Transfer-Encoding") || (is("Content-Length") && value.trim() != "0") {
            // GET has no content; reading it as the next request would be dangerous.
            return Parsed::Refused(400);
        }
    }
    Parsed::Request(request, length)
}
