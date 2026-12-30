//! How long each test took, for the run's report.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rstest::fixture;

/// Writes the time since it was made when it is dropped, at the end of its test.
pub struct Timed(Instant);

/// The first argument of every test, so that the set-up after it is timed too.
#[fixture]
pub fn timed() -> Timed {
  Timed(Instant::now())
}

impl Drop for Timed {
  fn drop(&mut self) {
    let Ok(folder) = std::env::var("TEST_RUN_DIR") else {
      return;
    };
    let line = format!(
      "{}\t{}\n",
      std::thread::current().name().unwrap_or("unnamed"),
      self.0.elapsed().as_millis()
    );
    // One write per line keeps the lines of tests that end together apart.
    let written = OpenOptions::new()
      .create(true)
      .append(true)
      .open(Path::new(&folder).join("api-times.tsv"))
      .and_then(|mut file| file.write_all(line.as_bytes()));
    // A second panic while a failed test unwinds would end the whole run, so this only prints.
    if let Err(error) = written {
      eprintln!("the time of this test was not written: {error}");
    }
  }
}

/// This machine's clock, in whole Unix seconds.
pub fn now() -> i64 {
  let since = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .expect("the clock is past 1970");
  since
    .as_secs()
    .try_into()
    .expect("the clock is before 2262")
}

/// Asks again every quarter of a second until the answer holds, for what the backend does after it
/// has answered. Stops the test after 30 seconds.
pub fn wait_until(what: &str, holds: impl Fn() -> bool) {
  let deadline = Instant::now() + Duration::from_secs(30);
  while !holds() {
    assert!(
      Instant::now() < deadline,
      "after 30 seconds, still not: {what}"
    );
    sleep(Duration::from_millis(250));
  }
}
