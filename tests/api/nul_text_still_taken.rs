//! What the refusal of a NUL character must leave alone: text that only looks like one, bodies of
//! raw bytes, and the refusals that come first.

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use support::device::{base64, new_organization};
use support::firmware::{BOARD, id_of, new_pigeon_for};
use support::http::{send_bytes, send_text};
use support::internal::{new_identity, post_hook_with};
use support::nul::{IN_JSON, with};
use support::stack::api;
use support::timing::wait_until;
use support::{Customer, Image, Pigeon, Timed, new_customer, new_pigeon, timed};

/// Text as JSON writes it, and the characters it stands for. None of it holds a NUL.
#[rstest]
#[case::an_escaped_backslash_before_u0000(r"\\u0000", &['\\', 'u', '0', '0', '0', '0'])]
#[case::two_escaped_backslashes_before_u0000(
  r"\\\\u0000", &['\\', '\\', 'u', '0', '0', '0', '0']
)]
#[case::the_next_control_character(r"\u0001", &['\u{1}'])]
#[case::a_letter_whose_escape_ends_in_zeros(r"\u4e00", &['一'])]
#[case::the_picture_of_a_nul("␀", &['␀'])]
fn text_without_a_nul_is_taken_and_reads_back(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] written: &str,
  #[case] characters: &[char],
) {
  let customer = &new_customer;
  let expected: String = characters.iter().collect();
  let config = json!({ (expected.as_str()): [expected] });
  let config_text = format!(r#"{{"{written}":["{written}"]}}"#);
  let pigeon = new_pigeon(customer);
  let pigeon_route = format!("/pigeons/{}", pigeon.id);
  let bearer = pigeon.bearer();
  let headers = [("Authorization", bearer.as_str())];

  let report = format!(r#"{{"current_config":{config_text},"current_version":1}}"#);
  let reply = pigeon.send_as(&headers, "POST", "/shadow", Some(&report));
  assert_eq!(reply.status, 200, "the device's report");
  assert_eq!(held(&pigeon.shadow(), "current_config"), config);

  let body = format!(r#"{{"target_config":{config_text}}}"#);
  put(customer, &format!("{pigeon_route}/shadow"), &body);
  assert_eq!(pigeon.target(), config, "the owner's config");

  let body = format!(r#"{{"{written}":"{written}"}}"#);
  let reply = pigeon.send_as(&headers, "POST", "/telemetry", Some(&body));
  assert_eq!(reply.status, 202, "the device's telemetry");
  wait_until("the telemetry reads back as sent", || {
    let latest = read(customer, &format!("{pigeon_route}/telemetry"));
    latest[0]["key"] == json!(expected) && latest[0]["value"] == json!(expected)
  });

  put(
    customer,
    &pigeon_route,
    &format!(r#"{{"name":"a{written}b"}}"#),
  );
  assert_eq!(
    read(customer, &pigeon_route)["name"],
    json!(format!("a{expected}b")),
    "the pigeon's name"
  );

  let flock_route = format!("/flocks/{}/config", customer.new_flock("Porch lights"));
  let body = format!(r#"{{"target_config":{config_text},"config_version":0}}"#);
  put(customer, &flock_route, &body);
  assert_eq!(
    held(&read(customer, &flock_route), "target_config"),
    config,
    "the flock's config"
  );

  put(customer, "/dashboard-state/graphs.v1.porch", &config_text);
  let state = read(customer, "/dashboard-state/graphs.v1.porch");
  assert_eq!(held(&state, "value"), config, "the dashboard state");

  let body = format!(
    r#"{{"name":"Depot","layout":{{"v":1,"widgets":[
      {{"id":"w1","kind":"text","size":"half","text":"a{written}b"}}]}}}}"#
  );
  let made = customer.send_text("POST", "/dashboards", Some(&body));
  let made = made.expect_status(201).json();
  let dashboard = read(customer, &format!("/dashboards/{}", id_of(&made)));
  assert_eq!(
    dashboard["layout"]["widgets"][0]["text"],
    json!(format!("a{expected}b")),
    "the dashboard's note"
  );
}

/// In a query too: `%5Cu0000` is a backslash and u0000, and `%2500` is `%00` once read.
#[rstest]
#[case::a_backslash_before_u0000("1%5Cu0000", r"1\u0000")]
#[case::an_escaped_percent_sign("1%2500", "1%00")]
fn a_version_without_a_nul_is_taken_and_reads_back(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] written: &str,
  #[case] expected: &str,
) {
  let route = format!(
    "/flocks/{}/firmware",
    new_customer.new_flock("Porch lights")
  );

  let upload = format!("{route}?version={written}&board=porch_light");
  let reply = new_customer.send_bytes("POST", &upload, &Image::new().bytes);

  assert_eq!(reply.status, 200);
  assert_eq!(read(&new_customer, &route)[0]["version"], json!(expected));
}

/// Forms of a report the route has always taken, and which another JSON reader could refuse.
#[rstest]
#[case::a_version_written_as_a_decimal(1, "2.0")]
#[case::a_config_nested_200_deep(200, "2")]
fn an_odd_report_without_a_nul_is_still_taken(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] depth: usize,
  #[case] version: &str,
) {
  let pigeon = new_pigeon(&new_customer);
  let config = format!("{}40{}", r#"{"a":"#.repeat(depth), "}".repeat(depth));
  let report = format!(r#"{{"current_config":{config},"current_version":{version}}}"#);

  let bearer = pigeon.bearer();
  let headers = [("Authorization", bearer.as_str())];
  let reply = pigeon.send_as(&headers, "POST", "/shadow", Some(&report));

  assert_eq!(reply.status, 200);
  let shadow = pigeon.shadow();
  assert_eq!(shadow["current_version"], json!(2));
  assert_eq!(shadow["current_config"], json!(config));
}

#[rstest]
fn a_deeply_nested_config_without_a_nul_is_still_taken(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let pigeon = new_pigeon(&new_customer);
  let config = format!("{}40{}", r#"{"a":"#.repeat(200), "}".repeat(200));

  put(
    &new_customer,
    &format!("/pigeons/{}/shadow", pigeon.id),
    &format!(r#"{{"target_config":{config}}}"#),
  );

  assert_eq!(pigeon.shadow()["target_config"], json!(config));
}

/// A log is raw bytes, and the backend never looks inside it.
#[rstest]
#[case::zero_bytes(b"\x00\x01\x00\x00\xff\x00")]
#[case::nothing_but_a_zero_byte(b"\x00")]
#[case::the_escape_as_text(br#"{"note":"\u0000"}"#)]
fn a_log_chunk_is_taken_and_reads_back(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] chunk: &[u8],
) {
  let pigeon = new_pigeon(&new_customer);
  let address = api(&format!("/device/pigeons/{}/logs", pigeon.id));

  let reply = send_bytes(
    "POST",
    &address,
    &[("Authorization", &pigeon.bearer())],
    chunk,
  );

  assert_eq!((reply.status, reply.text.as_str()), (200, ""));
  let logs = read(&new_customer, &format!("/pigeons/{}/logs", pigeon.id));
  let logs: Vec<_> = logs.as_array().expect("a list").iter().collect();
  assert_eq!(logs.len(), 1);
  assert_eq!(logs[0]["data"], json!(base64(chunk)));
}

/// An image is raw bytes too. Random ones are added, because the same image may not be used twice.
#[rstest]
fn an_image_with_zero_bytes_is_taken_and_downloads_as_sent(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let mut bytes = b"\x00\x00{\"note\":\"\\u0000\"}\x00".to_vec();
  bytes.extend(Image::new().bytes);
  let image = Image::of(bytes);
  let flock = new_customer.new_flock("Porch lights");
  let pigeon = new_pigeon_for(&new_customer, &flock, "Alder", Some(BOARD));

  new_customer.uploaded(&flock, &image);
  let config = json!({ "firmware": image.target("1.0.0") });
  new_customer.configure(&pigeon, &config).expect_status(200);

  let (status, downloaded) = pigeon.download();
  assert_eq!(status, 200);
  assert!(
    downloaded == image.bytes,
    "the device gets other bytes than were uploaded"
  );
}

/// The text of a firmware build may hold a NUL, and the file is kept as it is.
#[rstest]
fn a_log_dictionary_with_a_nul_is_taken_and_reads_back(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
) {
  let route = format!("/pigeons/{}/log-dictionary", new_pigeon(&new_customer).id);
  let dictionary = r#"{"version":3,"build_id":"v1","string_mappings":{"16":"porch\u0000"}}"#;

  let reply = new_customer.send_bytes("PUT", &route, dictionary.as_bytes());

  assert_eq!(reply.status, 200);
  let kept = new_customer.send("GET", &route, None).expect_status(200);
  assert_eq!(kept.text, dictionary);
}

/// What one customer has, for the callers who may not touch it.
struct Home {
  alert: String,
  dashboard: String,
  flock: String,
  org: String,
  pigeon: Pigeon,
}

#[fixture]
#[once]
fn home() -> Home {
  let customer = Customer::sign_up();
  let (org, flock) = new_organization(&customer);
  let made = |route: &str, body: Value| {
    let reply = customer.send("POST", route, Some(&body));
    id_of(&reply.expect_status(201).json()).to_owned()
  };
  Home {
    alert: made(
      &format!("/flocks/{flock}/alerts"),
      json!({
        "name": "Silent",
        "condition": { "MissingReport": { "max_silence_secs": 600 } },
        "channel": { "Email": { "to": [] } },
      }),
    ),
    dashboard: made("/dashboards", json!({ "name": "Garage" })),
    flock,
    org,
    pigeon: new_pigeon(&customer),
  }
}

/// A caller with no session is a 401, and a customer who may not touch the thing is a 403, NUL or
/// not. `PIGEON`, `FLOCK`, `ORG` and `ALERT` stand for what another customer has.
#[rstest]
#[case::a_config("PUT", "/pigeons/PIGEON/shadow", r#"{"target_config":{"a":"␀"}}"#)]
#[case::a_pigeon("PUT", "/pigeons/PIGEON", r#"{"name":"␀"}"#)]
#[case::an_endpoint(
  "PUT",
  "/pigeons/PIGEON/telemetry-endpoint",
  r#"{"telemetry_endpoint":{"url":"http://127.0.0.1:9/␀"}}"#
)]
#[case::a_role(
  "POST",
  "/pigeons/PIGEON/acl",
  r#"{"entity_id":"00000000-0000-4000-8000-000000000000","role":"␀"}"#
)]
#[case::a_pigeons_alert(
  "POST",
  "/pigeons/PIGEON/alerts",
  r#"{"name":"␀","condition":{"MissingReport":{"max_silence_secs":600}},
    "channel":{"Email":{"to":[]}}}"#
)]
#[case::a_flocks_alert(
  "POST",
  "/flocks/FLOCK/alerts",
  r#"{"name":"␀","condition":{"MissingReport":{"max_silence_secs":600}},
    "channel":{"Email":{"to":[]}}}"#
)]
#[case::a_new_pigeon(
  "POST",
  "/flock/pigeons",
  r#"{"flock_id":"FLOCK","name":"␀","connector":{"Https":{"endpoint":"","token":""}}}"#
)]
#[case::a_flocks_config(
  "PUT",
  "/flocks/FLOCK/config",
  r#"{"target_config":{"a":"␀"},"config_version":0}"#
)]
#[case::an_image("POST", "/flocks/FLOCK/firmware?version=%00&board=%00", "␀")]
#[case::a_binding(
  "PUT",
  "/flocks/FLOCK/firmware/00000000-0000-4000-8000-000000000000/binding",
  r#"{"pigeon_id":"␀"}"#
)]
#[case::a_command("POST", "/pigeons/PIGEON/shell", r#"{"cmd":"␀"}"#)]
#[case::an_edit_of_an_alert("PUT", "/alerts/ALERT", r#"{"name":"␀"}"#)]
#[case::a_flocks_keys("GET", "/flocks/FLOCK/shadow/versions?keys=%00", "␀")]
#[case::a_flocks_history("GET", "/flocks/FLOCK/telemetry/history?key=%00", "␀")]
#[case::a_pigeons_history("GET", "/pigeons/PIGEON/telemetry/history?key=%00", "␀")]
#[case::an_organization("PUT", "/orgs/ORG", r#"{"name":"␀"}"#)]
#[case::business_details(
  "PUT",
  "/orgs/ORG/business-details",
  r#"{"business_name":"␀","tax_id_type":"none"}"#
)]
#[case::an_invite(
  "POST",
  "/orgs/ORG/invites",
  r#"{"email":"a␀@example.com","role":"member"}"#
)]
fn a_stranger_is_refused_as_before(
  #[from(timed)] _timed: Timed,
  home: &Home,
  new_customer: Customer,
  #[case] method: &str,
  #[case] route: &str,
  #[case] body: &str,
) {
  let route = route
    .replace("PIGEON", &home.pigeon.id)
    .replace("FLOCK", &home.flock)
    .replace("ORG", &home.org)
    .replace("ALERT", &home.alert);
  let body = with(body, IN_JSON).replace("FLOCK", &home.flock);
  let body = (method != "GET").then_some(body.as_str());

  let signed_out = send_text(method, &api(&route), &[], body).status;
  let another_customer = new_customer.send_text(method, &route, body).status;

  assert_eq!((signed_out, another_customer), (401, 403));
}

/// A dashboard the caller cannot see is a 404, so that nobody learns it exists.
#[rstest]
fn a_strangers_edit_of_a_dashboard_is_refused_as_before(
  #[from(timed)] _timed: Timed,
  home: &Home,
  new_customer: Customer,
) {
  let route = format!("/dashboards/{}", home.dashboard);
  let body = with(
    r#"{"name":"␀","layout":{"v":1,"widgets":[]},"revision":1}"#,
    IN_JSON,
  );

  let signed_out = send_text("PUT", &api(&route), &[], Some(&body)).status;
  let another_customer = new_customer.send_text("PUT", &route, Some(&body)).status;

  assert_eq!((signed_out, another_customer), (401, 404));
}

/// Routes about the caller's own things, where only a missing session can be refused.
#[rstest]
#[case::a_flock("POST", "/flocks", r#"{"name":"␀"}"#)]
#[case::an_organization("POST", "/orgs", r#"{"name":"␀"}"#)]
#[case::a_dashboard("POST", "/dashboards", r#"{"name":"␀"}"#)]
#[case::a_dashboard_state("PUT", "/dashboard-state/graphs.v1.porch", r#"{"a":"␀"}"#)]
#[case::keys_of_many_pigeons("POST", "/pigeons/batch/telemetry", r#"{"ids":[],"keys":["␀"]}"#)]
#[case::an_invite_token("POST", "/invites/accept", r#"{"token":"␀"}"#)]
fn a_signed_out_caller_is_refused_as_before(
  #[from(timed)] _timed: Timed,
  #[case] method: &str,
  #[case] route: &str,
  #[case] body: &str,
) {
  let reply = send_text(method, &api(route), &[], Some(&with(body, IN_JSON)));

  assert_eq!(reply.status, 401);
}

#[rstest]
#[case::a_shadow_report("/shadow", r#"{"current_config":{"a":"␀"},"current_version":1}"#)]
#[case::telemetry("/telemetry", r#"{"temp":"␀"}"#)]
#[case::batched_telemetry("/telemetry", r#"{"reports":[{"metrics":{"temp␀":"21"}}]}"#)]
fn a_device_with_a_wrong_token_is_refused_as_before(
  #[from(timed)] _timed: Timed,
  home: &Home,
  #[values("", "never-a-token")] token: &str,
  #[case] route: &str,
  #[case] body: &str,
) {
  let bearer = format!("Bearer {token}");
  let headers = [("Authorization", bearer.as_str())];
  let headers = if token.is_empty() { &[][..] } else { &headers };

  let reply = home
    .pigeon
    .send_as(headers, "POST", route, Some(&with(body, IN_JSON)));

  assert_eq!(reply.status, 401);
}

/// 403 and never 401, which would sign the dashboard out.
#[rstest]
#[case::a_choice_about_mail(
  "consent",
  r#"{"identity_id":"ID","granted":true,"source":"settings","ip":"␀"}"#
)]
#[case::a_new_account("signup", r#"{"identity_id":"ID","email":"␀"}"#)]
fn a_hook_with_a_wrong_secret_is_refused_as_before(
  #[from(timed)] _timed: Timed,
  #[case] hook: &str,
  #[case] body: &str,
) {
  let body = with(body, IN_JSON).replace("ID", &new_identity());

  let reply = post_hook_with(hook, Some("never-a-secret"), &body);

  assert_eq!(reply.status, 403);
}

/// Bodies past the size the documentation gives, whose NUL is not what they are refused for.
/// `LONG` stands for this many kibibytes of letters. Some limits are on one field of a body that is
/// itself small enough.
#[rstest]
#[case::a_batch_of_telemetry(
  "/device/pigeons/PIGEON/telemetry",
  16,
  r#"{"reports":[{"metrics":{"temp":"␀LONG"}}]}"#
)]
#[case::an_enquiry(
  "/contact",
  8,
  r#"{"name":"Ada","email":"ada@example.com","message":"␀LONG","elapsed_ms":9000}"#
)]
#[case::feedback("/feedback", 8, r#"{"message":"␀LONG"}"#)]
#[case::a_note_about_an_error("/errors", 16, r#"{"note":"␀LONG"}"#)]
#[case::the_message_of_an_enquiry(
  "/contact",
  5,
  r#"{"name":"Ada","email":"ada@example.com","message":"␀LONG","elapsed_ms":9000}"#
)]
#[case::the_message_of_feedback("/feedback", 5, r#"{"message":"␀LONG"}"#)]
#[case::the_note_about_an_error(
  "/errors",
  5,
  r#"{"note":"␀LONG","report":{"kind":"rust_panic","message":"porch","route":"/flocks",
    "session_kind":"anonymous","occurred_at_ms":1798600000000,"breadcrumbs":[]}}"#
)]
fn an_oversized_body_is_refused_as_before(
  #[from(timed)] _timed: Timed,
  home: &Home,
  #[case] route: &str,
  #[case] kibibytes: usize,
  #[case] body: &str,
) {
  let address = api(&route.replace("PIGEON", &home.pigeon.id));
  let body = with(body, IN_JSON).replace("LONG", &"a".repeat(kibibytes * 1024));

  let bearer = home.pigeon.bearer();
  let headers = [("Authorization", bearer.as_str())];
  let reply = send_text("POST", &address, &headers, Some(&body));

  assert_eq!(reply.status, 413);
}

#[rstest]
#[case::a_dashboard_state("PUT", "/dashboard-state/graphs.v1.porch", 16, r#"{"a":"␀LONG"}"#)]
#[case::a_dashboard(
  "POST",
  "/dashboards",
  33,
  r#"{"name":"Depot","layout":{"v":1,"widgets":[
    {"id":"w1","kind":"text","size":"half","text":"␀LONG"}]}}"#
)]
#[case::a_flocks_config(
  "PUT",
  "/flocks/FLOCK/config",
  5,
  r#"{"target_config":{"a":"␀LONG"},"config_version":0}"#
)]
fn an_owners_oversized_change_is_refused_as_before(
  #[from(timed)] _timed: Timed,
  new_customer: Customer,
  #[case] method: &str,
  #[case] route: &str,
  #[case] kibibytes: usize,
  #[case] body: &str,
) {
  let route = route.replace("FLOCK", &new_customer.new_flock("Porch lights"));
  let body = with(body, IN_JSON).replace("LONG", &"a".repeat(kibibytes * 1024));

  let reply = new_customer.send_text(method, &route, Some(&body));

  assert_eq!(reply.status, 413);
}

fn put(customer: &Customer, route: &str, body: &str) {
  let reply = customer.send_text("PUT", route, Some(body));
  assert_eq!(reply.status, 200, "PUT {route}");
}

fn read(customer: &Customer, route: &str) -> Value {
  customer.send("GET", route, None).expect_status(200).json()
}

/// The JSON a field holds as text.
fn held(answer: &Value, field: &str) -> Value {
  let text = answer[field].as_str().expect("the field is text");
  serde_json::from_str(text).expect("the text is JSON")
}
