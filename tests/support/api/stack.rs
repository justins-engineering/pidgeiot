//! Where the parts of the test stack are, and the check that they are on this machine.

use ureq::http::Uri;

/// Whether a host, already parsed out of its address, is this machine.
pub fn is_local(host: &str) -> bool {
  matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

/// Stops the test unless the address parses and its host is this machine.
///
/// `name` says which address it is. The address itself is not printed: it may hold a password.
pub fn refuse_unless_local(name: &str, address: &str) -> Uri {
  let uri: Uri = address
    .parse()
    .unwrap_or_else(|_| panic!("{name} is not an address"));
  assert!(
    uri.host().is_some_and(is_local),
    "{name} is not on this machine; the tests call nothing else"
  );
  uri
}

/// Reads one variable of the test stack.
pub fn variable(name: &str) -> String {
  match std::env::var(name) {
    Ok(value) if !value.is_empty() => value,
    _ => panic!("{name} is not set: run scripts/test up"),
  }
}

/// Reads the address of one part of the stack, without a slash at its end.
pub fn address(name: &str) -> String {
  let address = variable(name);
  refuse_unless_local(name, &address);
  address.trim_end_matches('/').to_owned()
}

/// The full address of a backend route, which starts with a slash.
pub fn api(route: &str) -> String {
  address("TEST_API_URL") + route
}
