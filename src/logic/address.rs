//! The address of the map as Soul2Web takes and tells it, and which Soul2Web is needed.

use std::net::SocketAddr;

/// Soul2Web's version the web map needs at least.
pub const NEEDED: (u32, u32) = (0, 2);

/// Whether a version such as `0.2.0` is new enough.
pub fn is_new_enough(version: &str) -> bool {
    let mut parts = version.split(['.', '-', '+']).map(str::parse::<u32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= NEEDED,
        _ => false,
    }
}

/// Whether this public URL can be handed to Soul2Web: a host and maybe a port. Soul2Web would cut
/// a path off the start of every request, which the reverse proxy has done already, and with
/// `/maps` that hits the map's own `/maps/...`.
pub fn is_plain(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"));
    let Some(rest) = rest else {
        return false;
    };
    let host = rest.strip_suffix('/').unwrap_or(rest);
    let host_ok = |c: char| c.is_ascii_alphanumeric() || "-._:[]".contains(c);
    !host.is_empty() && host.chars().all(host_ok)
}

/// What the config says about the address.
#[derive(Clone, Debug)]
pub struct Configured {
    pub listen: SocketAddr,
    /// `public-url`; may be empty.
    pub public_url: String,
    /// The address players are given.
    pub url: String,
}

/// The address players are given: the config's, unless the server's owner moved the address in
/// Soul2Web's config. `listen` and `url`: what Soul2Web says.
pub fn link_base(configured: &Configured, listen: &str, url: &str) -> String {
    let port = listen.rsplit(':').next().unwrap_or_default();
    // What Soul2Web makes up without a public URL.
    let made_up = url == format!("http://localhost:{port}") || url == format!("http://{listen}");
    // Never given to Soul2Web: what it makes up says nothing about such a public URL.
    let withheld = !configured.public_url.is_empty() && !is_plain(&configured.public_url);
    let unchanged = (made_up && (withheld || listen == configured.listen.to_string()))
        || url.eq_ignore_ascii_case(&configured.url);
    if unchanged || url.is_empty() {
        configured.url.clone()
    } else {
        url.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_versions_are_not_enough() {
        for new in ["0.2.0", "0.3.1", "1.0.0", "0.2.0-beta.1"] {
            assert!(is_new_enough(new), "{new}");
        }
        for old in ["0.1.1", "0.1", "", "x"] {
            assert!(!is_new_enough(old), "{old}");
        }
    }

    #[test]
    fn only_plain_urls_are_handed_over() {
        for url in [
            "http://localhost:8100",
            "https://example.org/",
            "http://[::1]:80",
        ] {
            assert!(is_plain(url), "{url}");
        }
        for url in [
            "",
            "example.org",
            "https://",
            "https://u@example.org",
            "https://example.org/a?b",
            "https://example.org/my%20map",
            "https://example.org/map",
            "https://example.org/maps",
            "https://example.org/maps/overworld",
        ] {
            assert!(!is_plain(url), "{url}");
        }
    }

    fn configured(ip: &str, public_url: &str, url: &str) -> Configured {
        Configured {
            listen: format!("{ip}:8100").parse().unwrap(),
            public_url: public_url.to_owned(),
            url: url.to_owned(),
        }
    }

    #[test]
    fn links_stay_as_configured() {
        let usual = configured("0.0.0.0", "", "http://localhost:8100");
        let base = link_base(&usual, "0.0.0.0:8100", "http://localhost:8100");
        assert_eq!(base, "http://localhost:8100");
        // Soul2Web names a bound address, SoulMap did not.
        let bound = configured("192.168.1.5", "", "http://localhost:8100");
        let base = link_base(&bound, "192.168.1.5:8100", "http://192.168.1.5:8100");
        assert_eq!(base, "http://localhost:8100");
        let named = configured(
            "0.0.0.0",
            "https://Map.Example.org",
            "https://Map.Example.org",
        );
        let base = link_base(&named, "0.0.0.0:8100", "https://map.example.org");
        assert_eq!(base, "https://Map.Example.org");
        let odd = "https://example.org/my%20map";
        let odd = configured("0.0.0.0", odd, odd);
        let base = link_base(&odd, "0.0.0.0:8100", "http://localhost:8100");
        assert_eq!(base, "https://example.org/my%20map");
    }

    #[test]
    fn links_follow_an_address_the_owner_moved() {
        let usual = configured("0.0.0.0", "", "http://localhost:8100");
        let moved = link_base(&usual, "0.0.0.0:9000", "http://localhost:9000");
        assert_eq!(moved, "http://localhost:9000");
        let named = link_base(&usual, "0.0.0.0:8100", "https://map.example.org");
        assert_eq!(named, "https://map.example.org");
        assert_eq!(link_base(&usual, "", ""), "http://localhost:8100");
        // A public URL with a path never reaches Soul2Web: the owner's word there still counts.
        let path = "https://example.org/maps";
        let path = configured("0.0.0.0", path, path);
        let owner = link_base(&path, "0.0.0.0:8100", "https://map.example.org");
        assert_eq!(owner, "https://map.example.org");
        let moved = link_base(&path, "0.0.0.0:9000", "http://localhost:9000");
        assert_eq!(moved, "https://example.org/maps");
    }
}
