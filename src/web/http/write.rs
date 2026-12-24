//! Sends an answer, unless the client is too slow.

use super::*;

/// How long a client may block an answer.
pub(super) const WRITE_TIME: Duration = Duration::from_secs(30);

/// Bytes per second a client has to read at least, on top of [`WRITE_TIME`]: a client that reads
/// a byte now and then must not hold a connection for ever.
pub(super) const MIN_RATE: u64 = 16 << 10;

pub(super) fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        304 => "Not Modified",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

/// Writes all bytes, unless the client is too slow.
pub(super) fn send(stream: &mut impl Write, mut bytes: &[u8], end: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        if Instant::now() >= end {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match stream.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => bytes = &bytes[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Sends a file of which the head said `length` bytes.
pub(super) fn send_file(
    stream: &mut impl Write,
    file: File,
    length: u64,
    end: Instant,
) -> io::Result<()> {
    let mut file = file.take(length);
    let mut buffer = vec![0; 64 << 10];
    let mut left = length;
    while left > 0 {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            // Shorter than it was: the connection ends, the client sees that bytes are missing.
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        send(stream, &buffer[..count], end)?;
        left -= count as u64;
    }
    Ok(())
}

pub(super) fn head_of(response: &Response, length: Option<u64>, stays: bool) -> String {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\n",
        response.status,
        reason(response.status)
    );
    for (name, value) in &response.headers {
        // A line break in a value would start a new line of the head.
        if !value.contains(['\r', '\n']) {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    if let Some(length) = length
        && !matches!(response.status, 204 | 304)
    {
        head.push_str(&format!("Content-Length: {length}\r\n"));
    }
    head.push_str(if stays {
        "Connection: keep-alive\r\n"
    } else {
        "Connection: close\r\n"
    });
    head.push_str("X-Content-Type-Options: nosniff\r\n\r\n");
    head
}

pub(super) fn write_response(
    stream: &mut TcpStream,
    response: Response,
    head_only: bool,
    stays: bool,
) -> io::Result<()> {
    let length = match &response.body {
        Body::Bytes(bytes) => Some(bytes.len() as u64),
        Body::Static(bytes) => Some(bytes.len() as u64),
        Body::Shared(bytes) => Some(bytes.len() as u64),
        Body::File(_, length) => Some(*length),
        Body::Stream(_) => None,
    };
    let time = WRITE_TIME + Duration::from_secs(length.unwrap_or(0) / MIN_RATE);
    let end = Instant::now() + time;
    send(stream, head_of(&response, length, stays).as_bytes(), end)?;
    if head_only {
        return stream.flush();
    }
    match response.body {
        Body::Bytes(bytes) => send(stream, &bytes, end)?,
        Body::Static(bytes) => send(stream, bytes, end)?,
        Body::Shared(bytes) => send(stream, &bytes, end)?,
        Body::File(file, length) => send_file(stream, file, length, end)?,
        Body::Stream(run) => {
            stream.flush()?;
            return run(stream);
        }
    }
    stream.flush()
}
