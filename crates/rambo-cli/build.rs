//! Stamp Rambo with a release version in the X.YYMM.Z format.
//!
//! The Cargo package version is only a `0.0.0-dev` placeholder. `RAMBO_VERSION`
//! wins when the build script or CI sets it; otherwise the version is derived
//! from the current UTC time:
//!   X    = manual major (`MAJOR`, currently 0)
//!   YYMM = UTC year/month (e.g. 2026-12 -> 2612)
//!   Z    = UTC minutes since the start of the month

use chrono::{DateTime, Datelike, Timelike, Utc};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RAMBO_VERSION");
    println!("cargo:rerun-if-env-changed=MAJOR");

    let version = match env_value("RAMBO_VERSION") {
        Some(v) => v,
        None => {
            let major = env_value("MAJOR").unwrap_or_else(|| "0".to_string());
            generate_version(&major, Utc::now())
        }
    };
    if !valid_version(&version) {
        panic!("invalid RAMBO_VERSION {version:?}: expected digits in X.YYMM.Z form");
    }
    println!("cargo:rustc-env=RAMBO_VERSION={version}");
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn generate_version(major: &str, now: DateTime<Utc>) -> String {
    let yymm = (now.year() % 100) * 100 + now.month() as i32;
    let z = (now.day() as i32 - 1) * 1440 + now.hour() as i32 * 60 + now.minute() as i32;
    format!("{major}.{yymm}.{z}")
}

fn valid_version(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}
