//! Over-the-air updates: download from a configured HTTPS URL and install `KoboRoot.tgz`.

mod client;

pub use client::{OtaClient, OtaError, OtaProgress};
