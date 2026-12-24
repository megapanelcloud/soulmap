//! How many requests per second are answered: token buckets, one for everybody and one for
//! each address of the internet.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A bucket holds the requests of this many seconds: opening a map asks for many tiles at once.
const BURST_SECONDS: f64 = 5.0;
/// Above this many addresses, those whose bucket is full again are forgotten.
const REMEMBERED: usize = 4096;
/// How often they are looked for at most.
const SWEEP: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Bucket {
    /// Requests that may be made now.
    left: f64,
    at: Instant,
}

impl Bucket {
    fn full(rate: u32, now: Instant) -> Bucket {
        Bucket {
            left: f64::from(rate) * BURST_SECONDS,
            at: now,
        }
    }

    fn refill(&mut self, rate: u32, now: Instant) {
        let rate = f64::from(rate);
        let passed = now.saturating_duration_since(self.at).as_secs_f64();
        self.left = (self.left + passed * rate).min(rate * BURST_SECONDS);
        self.at = self.at.max(now);
    }

    fn take(&mut self, rate: u32, now: Instant) -> bool {
        self.refill(rate, now);
        let fits = self.left >= 1.0;
        if fits {
            self.left -= 1.0;
        }
        fits
    }
}

struct Buckets {
    all: Bucket,
    clients: HashMap<IpAddr, Bucket>,
    swept: Instant,
}

/// The limits and what is left of them.
pub(super) struct Rates {
    all: u32,
    per_address: u32,
    buckets: Mutex<Buckets>,
}

impl Rates {
    /// Requests per second of everybody and of one address; 0: no limit.
    pub(super) fn new(all: u32, per_address: u32, now: Instant) -> Rates {
        let buckets = Buckets {
            all: Bucket::full(all, now),
            clients: HashMap::new(),
            swept: now,
        };
        Rates {
            all,
            per_address,
            buckets: Mutex::new(buckets),
        }
    }

    /// Whether a request is answered. `client`: the address it is counted for, `None` for
    /// this machine and local networks.
    pub(super) fn allow(&self, client: Option<IpAddr>, now: Instant) -> bool {
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(client) = client
            && self.per_address > 0
        {
            if buckets.clients.len() >= REMEMBERED
                && now.saturating_duration_since(buckets.swept) >= SWEEP
            {
                buckets.swept = now;
                let rate = self.per_address;
                buckets.clients.retain(|_, bucket| {
                    bucket.refill(rate, now);
                    bucket.left < f64::from(rate) * BURST_SECONDS
                });
            }
            let bucket = buckets.clients.entry(client);
            let bucket = bucket.or_insert_with(|| Bucket::full(self.per_address, now));
            // One that asks too much takes nothing from the others.
            if !bucket.take(self.per_address, now) {
                return false;
            }
        }
        self.all == 0 || buckets.all.take(self.all, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(last: u32) -> Option<IpAddr> {
        Some(IpAddr::from(last.to_be_bytes()))
    }

    fn answered(rates: &Rates, client: Option<IpAddr>, now: Instant, asked: usize) -> usize {
        (0..asked).filter(|_| rates.allow(client, now)).count()
    }

    #[test]
    fn a_burst_passes_and_then_the_rate_holds() {
        let start = Instant::now();
        let rates = Rates::new(0, 10, start);
        assert_eq!(answered(&rates, address(1), start, 100), 50);
        let later = start + Duration::from_secs(1);
        assert_eq!(answered(&rates, address(1), later, 100), 10);
        // Waiting longer does not give more than the burst.
        let much = start + Duration::from_secs(3600);
        assert_eq!(answered(&rates, address(1), much, 100), 50);
    }

    #[test]
    fn one_address_cannot_use_up_what_is_for_everybody() {
        let start = Instant::now();
        let rates = Rates::new(20, 10, start);
        assert_eq!(answered(&rates, address(1), start, 1000), 50);
        assert_eq!(answered(&rates, address(2), start, 1000), 50);
        assert_eq!(answered(&rates, address(3), start, 1000), 0);
    }

    #[test]
    fn local_addresses_only_count_for_everybody() {
        let start = Instant::now();
        let rates = Rates::new(100, 1, start);
        assert_eq!(answered(&rates, None, start, 1000), 500);
        let later = start + Duration::from_secs(1);
        assert_eq!(answered(&rates, None, later, 1000), 100);
    }

    #[test]
    fn zero_means_no_limit() {
        let start = Instant::now();
        let rates = Rates::new(0, 0, start);
        assert_eq!(answered(&rates, address(1), start, 100_000), 100_000);
        assert!(rates.buckets.lock().unwrap().clients.is_empty());
    }

    #[test]
    fn addresses_that_are_quiet_again_are_forgotten() {
        let start = Instant::now();
        let rates = Rates::new(0, 10, start);
        for i in 0..REMEMBERED as u32 {
            assert!(rates.allow(address(i), start));
        }
        assert!(rates.allow(address(u32::MAX), start + Duration::from_secs(10)));
        assert_eq!(rates.buckets.lock().unwrap().clients.len(), 1);
    }
}
