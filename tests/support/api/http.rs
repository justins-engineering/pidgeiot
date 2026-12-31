//! Plain blocking HTTP that keeps a reply as the raw text it was.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::Value;
use ureq::http::{Request, Response};
use ureq::{Agent, Body};

use crate::stack;

/// Above the largest firmware image, because the client stops reading at 10 MB by itself.
const LARGEST_DOWNLOAD: u64 = 128 * 1024 * 1024;

static AGENT: LazyLock<Agent> = LazyLock::new(|| {
  Agent::config_builder()
    .http_status_as_error(false)
    .max_redirects(0)
    // The default takes a proxy from the environment, which would carry requests off the machine.
    .proxy(None)
    .timeout_global(Some(Duration::from_secs(30)))
    // Reusing a connection the server has closed meanwhile would fail a request that is fine.
    .max_idle_age(Duration::from_secs(1))
    .build()
    .into()
});

/// What came back, unread. It has no `Debug`, because a reply can hold a token.
pub struct Reply {
  /// The HTTP status.
  pub status: u16,
  /// The body as it arrived.
  pub text: String,
  /// The `Set-Cookie` headers.
  pub set_cookies: Vec<String>,
  /// The headers whose value is plain text, by name in lower case.
  headers: Vec<(String, String)>,
  /// The method and the path, for messages. A query can hold a secret and is left out.
  request: String,
}

impl Reply {
  /// The body as raw JSON.
  pub fn json(&self) -> Value {
    serde_json::from_str(&self.text).unwrap_or_else(|_| {
      panic!(
        "{} answered {} with a body that is not JSON",
        self.request, self.status
      )
    })
  }

  /// The value of a header, whose name is given in lower case. The first one, if it came twice.
  pub fn header(&self, name: &str) -> Option<&str> {
    let mut headers = self.headers.iter();
    headers
      .find(|(kept, _)| kept == name)
      .map(|(_, value)| value.as_str())
  }

  /// Stops a set-up step that was not answered with the status its documentation gives.
  pub fn expect_status(self, status: u16) -> Self {
    assert_eq!(self.status, status, "the status of {}", self.request);
    self
  }
}

/// Sends one request, and stops the test if its host is not this machine.
///
/// A `body` goes as JSON. Without one the request is sent empty.
pub fn send(method: &str, address: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Reply {
  let text = body.map(Value::to_string);
  send_text(method, address, headers, text.as_deref())
}

/// Sends one request as `send` does, with a body that need not be valid JSON.
pub fn send_text(
  method: &str,
  address: &str,
  headers: &[(&str, &str)],
  body: Option<&str>,
) -> Reply {
  let uri = stack::refuse_unless_local("the address of a request", address);
  let request = format!("{method} {}", uri.path());

  let mut builder = Request::builder().method(method).uri(uri);
  for (name, value) in headers {
    builder = builder.header(*name, *value);
  }
  let result = match body {
    Some(text) => {
      let built = builder
        .header("Content-Type", "application/json")
        .body(text.to_owned());
      AGENT.run(built.expect("the headers of a request are valid"))
    }
    None => AGENT.run(
      builder
        .body(())
        .expect("the headers of a request are valid"),
    ),
  };

  read_reply(result, request)
}

/// Sends one request as `send` does, with a body of raw bytes and no `Content-Type`.
pub fn send_bytes(method: &str, address: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
  let uri = stack::refuse_unless_local("the address of a request", address);
  let request = format!("{method} {}", uri.path());

  let mut builder = Request::builder().method(method).uri(uri);
  for (name, value) in headers {
    builder = builder.header(*name, *value);
  }
  let built = builder
    .body(body)
    .expect("the headers of a request are valid");
  read_reply(AGENT.run(built), request)
}

/// Reads an address whose answer need not be text, and returns the status and the raw bytes.
pub fn download(address: &str, headers: &[(&str, &str)]) -> (u16, Vec<u8>) {
  let uri = stack::refuse_unless_local("the address of a request", address);
  let request = format!("GET {}", uri.path());

  let mut builder = Request::builder().method("GET").uri(uri);
  for (name, value) in headers {
    builder = builder.header(*name, *value);
  }
  let built = builder
    .body(())
    .expect("the headers of a request are valid");
  let mut response = AGENT
    .run(built)
    .unwrap_or_else(|error| panic!("{request} got no answer: {error}"));
  let bytes = response
    .body_mut()
    .with_config()
    .limit(LARGEST_DOWNLOAD)
    .read_to_vec()
    .unwrap_or_else(|error| panic!("{request} broke off its answer: {error}"));
  (response.status().as_u16(), bytes)
}

/// A request written by hand, for what the functions above never send: a body with no declared
/// length, or one that stops partway. Dropping it breaks the connection off.
pub struct HandWritten {
  connection: TcpStream,
  /// The method and the path, for messages.
  request: String,
}

impl HandWritten {
  /// Connects and sends the head, with exactly these headers besides `Host` and `Connection`.
  pub fn start(method: &str, address: &str, headers: &[(&str, &str)]) -> Self {
    let uri = stack::refuse_unless_local("the address of a request", address);
    let host = uri.authority().expect("a local address has a host");
    let route = uri.path_and_query().expect("an address has a path");

    let mut head = format!("{method} {route} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (name, value) in headers {
      head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");

    let connection = TcpStream::connect(host.as_str()).expect("the backend takes a connection");
    connection
      .set_read_timeout(Some(Duration::from_secs(30)))
      .expect("a connection takes a time limit");
    let mut started = Self {
      connection,
      request: format!("{method} {}", uri.path()),
    };
    started.write(head.as_bytes());
    started
  }

  /// Sends these bytes as they are.
  pub fn write(&mut self, bytes: &[u8]) {
    let written = self.connection.write_all(bytes);
    written.unwrap_or_else(|error| panic!("{} was cut off: {error}", self.request));
  }

  /// Waits for the answer and returns its status.
  pub fn status(self) -> u16 {
    let mut line = String::new();
    BufReader::new(&self.connection)
      .read_line(&mut line)
      .unwrap_or_else(|error| panic!("{} got no answer: {error}", self.request));
    let status = line
      .split(' ')
      .nth(1)
      .and_then(|status| status.parse().ok());
    status.unwrap_or_else(|| panic!("{} got an answer with no status", self.request))
  }
}

fn read_reply(result: Result<Response<Body>, ureq::Error>, request: String) -> Reply {
  let mut response = result.unwrap_or_else(|error| panic!("{request} got no answer: {error}"));
  let set_cookies = response
    .headers()
    .get_all("Set-Cookie")
    .iter()
    .filter_map(|value| value.to_str().ok().map(str::to_owned))
    .collect();
  let headers = response
    .headers()
    .iter()
    .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
    .collect();
  let text = response
    .body_mut()
    .read_to_string()
    .unwrap_or_else(|error| panic!("{request} broke off its answer: {error}"));
  Reply {
    status: response.status().as_u16(),
    text,
    set_cookies,
    headers,
    request,
  }
}
