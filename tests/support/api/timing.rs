//! How long each test took, for the run's report.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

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
