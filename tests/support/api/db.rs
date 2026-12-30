//! The test's own connection to the database.

use postgres::config::Host;
use postgres::{Client, Config, NoTls};

use crate::stack;

/// Opens a connection for a test's own SQL. Name the columns, and never read `connector`: it holds
/// a device's token.
pub fn db() -> Client {
  config("TEST_DATABASE_URL", &stack::variable("TEST_DATABASE_URL"))
    .connect(NoTls)
    .expect("the test database answers")
}

/// The Unix seconds of a time as the API writes it, read by Postgres.
pub fn unix_seconds(written: &str) -> i64 {
  let row = db()
    .query_one(
      "SELECT floor(extract(epoch FROM $1::text::timestamptz))::bigint",
      &[&written],
    )
    .unwrap_or_else(|_| panic!("{written} is not a time"));
  row.get(0)
}

/// Reads a database address with the parser that will connect, and refuses one off this machine.
///
/// A Postgres address can name more hosts in its query, so every one of them is checked.
pub fn config(name: &str, address: &str) -> Config {
  let config: Config = address
    .parse()
    .unwrap_or_else(|_| panic!("{name} is not a database address"));
  let hosts = config.get_hosts();
  let local = !hosts.is_empty()
    && hosts.iter().all(|host| match host {
      Host::Tcp(host) => stack::is_local(host),
      #[cfg(unix)]
      Host::Unix(_) => false,
    })
    && config.get_hostaddrs().iter().all(|ip| ip.is_loopback());
  assert!(
    local,
    "{name} is not on this machine; the tests call nothing else"
  );
  config
}
