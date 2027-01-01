//! Each organization's activity record: who changed what, kept 12 months.
//!
//! `main` opens an entry before the router runs and closes it with the answer's status, so one
//! place covers every route [`change_of`] names. A sensitive change that cannot be recorded is
//! refused; any other goes on. An entry outlives the invited address it names, which goes after 7
//! days.

use std::sync::atomic::{AtomicBool, Ordering};

use capsules::{ActivityEntry, ActivityPage, PigeonShadowView, effective_config, parse_layer};
use serde_json::{Value, json};
use tokio_postgres::{Client, types::Type};
use uuid::Uuid;
use worker::{Context, Env, Error, Method, Request, Response, Result, Url, console_error};

use crate::helpers::flock_config::returning_flock_image;
use crate::helpers::schema::missing_schema_objects;
use crate::helpers::{get_db_client, may_take_image, sha256_hex};
use crate::require_auth_session;

/// Entries on one page of the record.
const PAGE: usize = 50;

/// The changes whose subject is the address of someone who may have no account. An invitation is
/// kept 7 days, and its address in the record no longer.
const INVITED: &[&str] = &["invite_created", "invite_revoked", "invite_accepted"];

/// Entries removed or changed per sweep, so a backlog cannot hold up the cron it rides on.
const SWEEP_LIMIT: i64 = 5_000;

/// The longest subject or detail kept, in characters.
const MAX_TEXT_CHARS: usize = 200;

static TABLE_READY: AtomicBool = AtomicBool::new(false);

/// Ensures `organization_activity` once per isolate, logging it if missing:
/// `infra/migrations/2026-12-30-org-activity.sql` should already have created it.
async fn ensure_activity_table(client: &Client) -> Result<()> {
  if TABLE_READY.load(Ordering::Relaxed) {
    return Ok(());
  }
  let missing = missing_schema_objects(
    client,
    &[
      "organization_activity",
      "idx_organization_activity_org",
      "idx_organization_activity_at",
      "idx_organization_activity_address",
    ],
    &[],
  )
  .await?;
  if !missing.is_empty() {
    console_error!("ensure_activity_table: creating {}", missing.join(", "));
    client
      .batch_execute(
        "CREATE TABLE IF NOT EXISTS organization_activity (
          id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
          org_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
          at TIMESTAMPTZ NOT NULL DEFAULT now(),
          user_id UUID NOT NULL,
          email TEXT,
          action TEXT NOT NULL,
          subject_id TEXT,
          subject TEXT,
          detail TEXT,
          went_through BOOLEAN
        );
        CREATE INDEX IF NOT EXISTS idx_organization_activity_org
          ON organization_activity(org_id, at DESC, id DESC);
        CREATE INDEX IF NOT EXISTS idx_organization_activity_at ON organization_activity(at);
        CREATE INDEX IF NOT EXISTS idx_organization_activity_address
          ON organization_activity(at) WHERE subject LIKE '%@%';",
      )
      .await
      .map_err(db_error("Activity table creation"))?;
  }
  TABLE_READY.store(true, Ordering::Relaxed);
  Ok(())
}

fn db_error(what: &'static str) -> impl Fn(tokio_postgres::Error) -> Error {
  move |e| {
    console_error!("{what} failed: {e}");
    Error::RustError("Internal Server Error".into())
  }
}

/// What a change is made to, by the ids in its path.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Target<'a> {
  Pigeon(&'a str),
  /// A pigeon going to the flock its body names.
  Move(&'a str),
  Flock(&'a str),
  /// The flock its body names.
  BodyFlock,
  /// A flock going to the organization its body names.
  Transfer(&'a str),
  Firmware(&'a str),
  Alert(&'a str),
  Rule(&'a str),
  Dashboard(&'a str),
  Org(&'a str),
  /// The organization its body names.
  BodyOrg,
  Member(&'a str, &'a str),
  Invite(&'a str, &'a str),
  /// The invitation whose token its body carries.
  Token,
}

/// A change the record keeps.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Change<'a> {
  /// The name `capsules::activity_label` puts into words.
  action: &'static str,
  target: Target<'a>,
  /// Refused when it cannot be recorded.
  sensitive: bool,
}

/// The change a request asks for, or `None` for one the record leaves out: reads, a person's own
/// things, and an organization's making, which its `created_at` holds.
///
/// Both settings routes are sensitive because their body can name a firmware image.
fn change_of<'a>(method: &Method, path: &'a str) -> Option<Change<'a>> {
  use Method::{Delete, Post, Put};

  let segments: Vec<&str> = path.strip_prefix('/')?.split('/').collect();
  let (action, target, sensitive) = match (method, segments.as_slice()) {
    (Post, ["flock", "pigeons"]) => ("pigeon_registered", Target::BodyFlock, true),
    (Put, ["pigeons", id]) => ("pigeon_updated", Target::Pigeon(id), false),
    (Delete, ["pigeons", id]) => ("pigeon_deleted", Target::Pigeon(id), true),
    (Put, ["pigeons", id, "flock"]) => ("pigeon_moved", Target::Move(id), true),
    (Put, ["pigeons", id, "suspension"]) => ("pigeon_suspension", Target::Pigeon(id), false),
    (Put, ["pigeons", id, "shadow"]) => ("pigeon_config", Target::Pigeon(id), true),
    (Post, ["pigeons", id, "acl"]) => ("pigeon_shared", Target::Pigeon(id), true),
    (Put, ["pigeons", id, "telemetry-endpoint"]) => ("pigeon_forwarding", Target::Pigeon(id), true),
    (Post, ["pigeons", id, "shell"]) => ("pigeon_shell", Target::Pigeon(id), true),
    (Post, ["pigeons", id, "token", "refresh"]) => ("pigeon_credentials", Target::Pigeon(id), true),
    (Put | Delete, ["pigeons", id, "log-dictionary"]) => {
      ("log_dictionary", Target::Pigeon(id), false)
    }
    (Post, ["pigeons", id, "alerts"]) => ("alert_created", Target::Pigeon(id), false),
    (Post, ["flocks", id, "alerts"]) => ("alert_created", Target::Flock(id), false),
    (Put, ["alerts", id]) => ("alert_updated", Target::Alert(id), false),
    (Delete, ["alerts", id]) => ("alert_deleted", Target::Alert(id), false),
    (Delete, ["flocks", id]) => ("flock_deleted", Target::Flock(id), true),
    (Post, ["flocks", id, "transfer"]) => ("flock_transferred", Target::Transfer(id), true),
    (Put, ["flocks", id, "config"]) => ("flock_config", Target::Flock(id), true),
    (Post, ["flocks", id, "firmware"]) => ("firmware_uploaded", Target::Flock(id), true),
    (Delete, ["flocks", _, "firmware", id]) => ("firmware_deleted", Target::Firmware(id), true),
    (Put, ["flocks", _, "firmware", id, "binding"]) => {
      ("firmware_bound", Target::Firmware(id), true)
    }
    (Put, ["flocks", _, "firmware", id, "release"]) => {
      ("firmware_released", Target::Firmware(id), true)
    }
    (Post, ["flocks", id, "rules"]) => ("rule_created", Target::Flock(id), false),
    (Put, ["flocks", _, "rules", id]) => ("rule_updated", Target::Rule(id), false),
    (Delete, ["flocks", _, "rules", id]) => ("rule_deleted", Target::Rule(id), false),
    (Post, ["flocks", _, "rules", id, "versions"]) => ("rule_saved", Target::Rule(id), false),
    (Post, ["flocks", _, "rules", id, "versions", _, "deploy"]) => {
      ("rule_deployed", Target::Rule(id), false)
    }
    (Post, ["dashboards"]) => ("dashboard_created", Target::BodyOrg, false),
    (Put, ["dashboards", id]) => ("dashboard_updated", Target::Dashboard(id), false),
    (Delete, ["dashboards", id]) => ("dashboard_deleted", Target::Dashboard(id), false),
    (Put, ["orgs", id]) => ("organization_updated", Target::Org(id), false),
    (Delete, ["orgs", id]) => ("organization_deleted", Target::Org(id), true),
    (Put, ["orgs", org, "members", id]) => ("member_role", Target::Member(org, id), true),
    (Delete, ["orgs", org, "members", id]) => ("member_removed", Target::Member(org, id), true),
    (Post, ["orgs", id, "invites"]) => ("invite_created", Target::Org(id), true),
    (Delete, ["orgs", org, "invites", id]) => ("invite_revoked", Target::Invite(org, id), true),
    (Post, ["invites", "accept"]) => ("invite_accepted", Target::Token, true),
    (Put, ["orgs", id, "business-details"]) => ("billing_details", Target::Org(id), false),
    (Post, ["orgs", id, "billing", "checkout"]) => ("billing_checkout", Target::Org(id), false),
    (Put, ["orgs", id, "billing", "plan"]) => ("billing_plan", Target::Org(id), false),
    _ => return None,
  };
  Some(Change {
    action,
    target,
    sensitive,
  })
}

/// Whether the entry takes anything from the request's body, which can be a whole image.
fn reads_body(method: &Method, action: &str) -> bool {
  *method != Method::Delete
    && !matches!(
      action,
      "alert_updated"
        | "billing_details"
        | "dashboard_updated"
        | "firmware_bound"
        | "firmware_uploaded"
        | "log_dictionary"
        | "organization_updated"
        | "pigeon_credentials"
        | "rule_deployed"
        | "rule_saved"
        | "rule_updated"
    )
}

/// What the store knows of a change's target.
struct Found {
  org_id: Uuid,
  subject: Option<String>,
  /// What `detail_of` compares the body with.
  before: Option<String>,
  /// The caller belongs to the organization, or carries an invitation to it.
  belongs: bool,
}

/// The statement that finds a target's organization, name and current value, and the two ids it
/// takes after the caller's. `None` when an id is missing or malformed, which the route answers.
fn lookup(target: Target, body: &Value) -> Option<(&'static str, String, Option<String>)> {
  let uuid = |id: &str| Uuid::parse_str(id).ok().map(|id| id.to_string());
  let named = |key: &str| body[key].as_str().and_then(uuid);
  let found = match target {
    Target::Pigeon(id) => (
      "SELECT f.org_id, COALESCE(NULLIF(p.name, ''), p.serial) AS subject, NULL AS before
       FROM pigeons p
       JOIN flocks f ON f.id = p.flock_id
       WHERE p.id = $2",
      id.to_ascii_lowercase(),
      None,
    ),
    Target::Move(id) => (
      "SELECT f.org_id, COALESCE(NULLIF(p.name, ''), p.serial) AS subject, d.name AS before
       FROM pigeons p
       JOIN flocks f ON f.id = p.flock_id
       LEFT JOIN flocks d ON d.id = $3::text::uuid AND d.org_id = f.org_id
       WHERE p.id = $2",
      id.to_ascii_lowercase(),
      named("flock_id"),
    ),
    Target::Flock(id) => (FLOCK_LOOKUP, uuid(id)?, None),
    Target::BodyFlock => (FLOCK_LOOKUP, named("flock_id")?, None),
    // Someone else's flock keeps its name to itself.
    Target::Transfer(id) => (
      "SELECT o.id AS org_id, f.name AS subject, NULL AS before
       FROM organizations o
       LEFT JOIN flocks f ON f.id = $3::text::uuid AND f.user_id = $1
       WHERE o.id = $2::text::uuid",
      named("org_id")?,
      Some(uuid(id)?),
    ),
    Target::Firmware(id) => (
      "SELECT org_id, version AS subject, NULL AS before
       FROM flock_firmware WHERE id = $2::text::uuid",
      uuid(id)?,
      None,
    ),
    Target::Alert(id) => (
      "SELECT f.org_id, a.name AS subject, NULL AS before
       FROM alert_definitions a
       LEFT JOIN pigeons p ON p.id = a.pigeon_id
       JOIN flocks f ON f.id = COALESCE(a.flock_id, p.flock_id)
       WHERE a.id = $2::text::uuid",
      uuid(id)?,
      None,
    ),
    Target::Rule(id) => (
      "SELECT f.org_id, r.name AS subject, NULL AS before
       FROM rules r JOIN flocks f ON f.id = r.flock_id
       WHERE r.id = $2::text::uuid",
      uuid(id)?,
      None,
    ),
    Target::Dashboard(id) => (
      "SELECT org_id, name AS subject, NULL AS before
       FROM dashboards WHERE id = $2::text::uuid",
      uuid(id)?,
      None,
    ),
    Target::Org(id) => (ORG_LOOKUP, uuid(id)?, None),
    Target::BodyOrg => (ORG_LOOKUP, named("org_id")?, None),
    Target::Member(org, id) => (
      "SELECT o.id AS org_id, m.email AS subject, m.role AS before
       FROM organizations o
       LEFT JOIN organization_members m ON m.org_id = o.id AND m.user_id = $3::text::uuid
       WHERE o.id = $2::text::uuid",
      uuid(org)?,
      Some(uuid(id)?),
    ),
    Target::Invite(org, id) => (
      "SELECT o.id AS org_id, i.email AS subject, i.role AS before
       FROM organizations o
       LEFT JOIN organization_invites i ON i.org_id = o.id AND i.id = $3::text::uuid
       WHERE o.id = $2::text::uuid",
      uuid(org)?,
      Some(uuid(id)?),
    ),
    Target::Token => (
      "SELECT org_id, email AS subject, role AS before
       FROM organization_invites
       WHERE token_hash = $2
         AND accepted_at IS NULL AND expires_at > now()",
      sha256_hex(body["token"].as_str()?.trim().as_bytes()),
      None,
    ),
  };
  Some(found)
}

const FLOCK_LOOKUP: &str = "SELECT org_id, name AS subject, target_config::text AS before
  FROM flocks WHERE id = $2::text::uuid";

const ORG_LOOKUP: &str = "SELECT id AS org_id, name AS subject, NULL AS before
  FROM organizations WHERE id = $2::text::uuid";

/// Finds the organization a change belongs to, or `None` where there is none: a personal flock's
/// things have no record.
async fn find(
  client: &Client,
  user: &Uuid,
  target: Target<'_>,
  body: &Value,
) -> Result<Option<Found>> {
  let Some((statement, id, other)) = lookup(target, body) else {
    return Ok(None);
  };
  let mut sql = String::with_capacity(statement.len() + 280);
  // now() keeps Hyperdrive from answering out of its cache, whose rows can be a minute old.
  sql.push_str(
    "SELECT t.org_id, t.subject, t.before, m.user_id IS NOT NULL AS member, now() FROM (",
  );
  sql.push_str(statement);
  sql.push_str(
    ") t LEFT JOIN organization_members m ON m.org_id = t.org_id AND m.user_id = $1
     WHERE t.org_id IS NOT NULL",
  );
  let rows = client
    .query_typed(
      &sql,
      &[(user, Type::UUID), (&id, Type::TEXT), (&other, Type::TEXT)],
    )
    .await
    .map_err(db_error("Activity lookup"))?;
  Ok(rows.first().map(|row| Found {
    org_id: row.get("org_id"),
    subject: row.get("subject"),
    before: row.get("before"),
    belongs: row.get::<_, bool>("member") || target == Target::Token,
  }))
}

/// The name of a thing the request makes, which the store cannot know yet.
fn made_subject(action: &str, body: &Value, url: &Url) -> Option<String> {
  let text = |key: &str| body[key].as_str().filter(|text| !text.is_empty());
  match action {
    "pigeon_registered" => text("name").or(text("serial")).map(str::to_string),
    "alert_created" | "rule_created" | "dashboard_created" => text("name").map(str::to_string),
    "invite_created" => text("email").map(str::to_string),
    "firmware_uploaded" => url
      .query_pairs()
      .find(|(key, _)| key == "version")
      .map(|(_, version)| version.into_owned()),
    _ => None,
  }
}

/// Says in a few words what the change was. A config is named by its keys, a forwarding address
/// by its host and a command by its first word, since the rest of each can be a secret.
fn detail_of(action: &str, body: &Value, before: Option<&str>) -> Option<String> {
  let text = |key: &str| body[key].as_str().map(str::to_string);
  let either = |key: &str, yes: &str, no: &str| {
    let words = if body[key].as_bool()? { yes } else { no };
    Some(words.to_string())
  };
  match action {
    "pigeon_config" | "flock_config" => changed_keys(&body["target_config"], before),
    "pigeon_updated" => {
      let fields = body
        .as_object()?
        .iter()
        .filter(|(_, value)| !value.is_null());
      joined(fields.map(|(key, _)| key.clone()).collect())
    }
    "pigeon_moved" => before.map(str::to_string),
    "pigeon_suspension" => either("suspended", "suspended", "resumed"),
    "pigeon_shared" | "invite_created" => text("role"),
    "pigeon_forwarding" => match body["telemetry_endpoint"]["url"].as_str() {
      Some(url) => Url::parse(url).ok()?.host_str().map(str::to_string),
      None => Some("off".to_string()),
    },
    "pigeon_shell" => {
      let command = body["cmd"].as_str()?;
      command.split_whitespace().next().map(str::to_string)
    }
    "firmware_released" => either("released", "released", "withdrawn"),
    "member_role" => {
      let role = body["role"].as_str()?;
      let before = before?;
      let mut change = String::with_capacity(before.len() + 4 + role.len());
      change.push_str(before);
      change.push_str(" to ");
      change.push_str(role);
      Some(change)
    }
    "invite_accepted" => before.map(str::to_string),
    "billing_checkout" | "billing_plan" => text("plan"),
    _ => None,
  }
}

/// The top-level keys a config write changes, a firmware image first and with its version.
fn changed_keys(after: &Value, before: Option<&str>) -> Option<String> {
  let before: Value = before
    .and_then(|before| serde_json::from_str(before).ok())
    .unwrap_or_default();
  let empty = serde_json::Map::new();
  let before = before.as_object().unwrap_or(&empty);
  let after = after.as_object()?;

  let mut changed = Vec::new();
  if before.get("firmware") != after.get("firmware") {
    let version = after.get("firmware").map(|image| image["version"].as_str());
    let mut words = String::from("firmware");
    match version {
      Some(Some(version)) => {
        words.push(' ');
        words.push_str(version);
      }
      Some(None) => {}
      None => words.push_str(" removed"),
    }
    changed.push(words);
  }
  let mut keys: Vec<&String> = after
    .iter()
    .filter(|(key, value)| before.get(*key) != Some(value))
    .map(|(key, _)| key)
    .chain(before.keys().filter(|key| !after.contains_key(*key)))
    .filter(|key| *key != "firmware")
    .collect();
  keys.sort();
  changed.extend(keys.into_iter().cloned());
  joined(changed)
}

fn joined(words: Vec<String>) -> Option<String> {
  (!words.is_empty()).then(|| words.join(", "))
}

/// A text as the store takes it: Postgres refuses a NUL, which would refuse the change with it.
fn capped(text: Option<String>) -> Option<String> {
  text.map(|text| {
    let kept = text.chars().filter(|c| *c != '\0');
    kept.take(MAX_TEXT_CHARS).collect()
  })
}

/// The config a pigeon runs, as text, and the one it will run once `own` is its own layer. The
/// layers alone would name keys the flock supplies as added or removed. A flock's image the write
/// would bring back is left out where the route will skip it. `None` for a deleted pigeon the
/// database still lists.
async fn running_configs(
  env: &Env,
  client: &Client,
  pigeon_id: &str,
  own: &Value,
) -> Result<Option<(String, Value)>> {
  let namespace = env.durable_object("PIGEONS")?;
  let stub = namespace.id_from_string(pigeon_id)?.get_stub()?;
  let mut answer = stub
    .fetch_with_str("https://internal/pigeon/internal/shadow")
    .await?;
  let Some(view) = answer.json::<Option<PigeonShadowView>>().await? else {
    return Ok(None);
  };
  let before = view.shadow.target_config.into_inner();
  // The route refuses anything but an object.
  let Some(own) = own.as_object() else {
    return Ok(Some((before, Value::Null)));
  };
  let mut flock = parse_layer(&view.flock_config.to_string()).unwrap_or_default();
  if let Some(image) = returning_flock_image(&before, &flock, own) {
    let sha256 = image["sha256"].as_str().unwrap_or_default();
    if !may_take_image(client, &pigeon_id.to_ascii_lowercase(), sha256).await? {
      flock.remove("firmware");
    }
  }
  Ok(Some((before, Value::Object(effective_config(&flock, own)))))
}

/// Records a change before the router sees it, and gives the entry to close once it is answered.
///
/// Nothing is recorded for a request that is no change, or one no organization is behind. The
/// refusal is a missing session, a sensitive change by someone outside the organization, or one
/// that could not be recorded.
pub async fn open_activity(
  req: &Request,
  env: &Env,
) -> std::result::Result<Option<Uuid>, Response> {
  let path = req.path();
  let method = req.method();
  let Some(change) = change_of(&method, &path) else {
    return Ok(None);
  };
  let Ok(auth) = require_auth_session(req, env).await else {
    return Err(Response::error("Unauthorized", 401).unwrap());
  };

  let body = if reads_body(&method, change.action) {
    read_copy(req).await
  } else {
    Value::Null
  };
  let opened = open_entry(
    req,
    env,
    change,
    &auth.user_id,
    auth.email.as_deref(),
    &body,
  )
  .await;
  match opened {
    Ok(Opened::Entry(id)) => Ok(Some(id)),
    Ok(Opened::Outsider) if change.sensitive => {
      Err(Response::error("Forbidden: You do not belong to this organization", 403).unwrap())
    }
    Ok(Opened::Outsider | Opened::NoOrganization) => Ok(None),
    Err(e) if change.sensitive => {
      console_error!("Refused {}: it could not be recorded: {e}", change.action);
      Err(
        Response::error(
          "Service Unavailable: this could not be recorded, so it was not done",
          503,
        )
        .unwrap(),
      )
    }
    Err(e) => {
      console_error!("{} went on unrecorded: {e}", change.action);
      Ok(None)
    }
  }
}

/// The body as JSON, off a copy that leaves the route its own. Null when it is not JSON, which
/// the route answers.
async fn read_copy(req: &Request) -> Value {
  let Ok(mut copy) = req.clone() else {
    return Value::Null;
  };
  copy.json().await.unwrap_or_default()
}

enum Opened {
  Entry(Uuid),
  Outsider,
  NoOrganization,
}

async fn open_entry(
  req: &Request,
  env: &Env,
  change: Change<'_>,
  user_id: &str,
  email: Option<&str>,
  body: &Value,
) -> Result<Opened> {
  let user = Uuid::parse_str(user_id).map_err(|e| Error::RustError(e.to_string()))?;
  let client = get_db_client(env).await?;
  ensure_activity_table(&client).await?;
  let Some(found) = find(&client, &user, change.target, body).await? else {
    return Ok(Opened::NoOrganization);
  };
  if !found.belongs {
    return Ok(Opened::Outsider);
  }

  let made = made_subject(change.action, body, &req.url()?);
  let subject_id = match change.target {
    _ if made.is_some() => None,
    Target::Pigeon(id)
    | Target::Move(id)
    | Target::Flock(id)
    | Target::Transfer(id)
    | Target::Firmware(id)
    | Target::Alert(id)
    | Target::Rule(id)
    | Target::Dashboard(id)
    | Target::Org(id)
    | Target::Member(_, id)
    | Target::Invite(_, id) => Some(id.to_ascii_lowercase()),
    Target::BodyFlock | Target::BodyOrg | Target::Token => None,
  };
  let subject = capped(made.or(found.subject));
  let detail = match change {
    Change {
      action: action @ "pigeon_config",
      target: Target::Pigeon(id),
      ..
    } => {
      let configs = running_configs(env, &client, id, &body["target_config"]).await?;
      configs.and_then(|(before, after)| {
        detail_of(action, &json!({ "target_config": after }), Some(&before))
      })
    }
    _ => detail_of(change.action, body, found.before.as_deref()),
  };
  let detail = capped(detail);
  let row = client
    .query_typed_one(
      "INSERT INTO organization_activity
         (org_id, user_id, email, action, subject_id, subject, detail)
       VALUES ($1, $2, $3, $4, $5, $6, $7)
       RETURNING id;",
      &[
        (&found.org_id, Type::UUID),
        (&user, Type::UUID),
        (&email, Type::TEXT),
        (&change.action, Type::TEXT),
        (&subject_id, Type::TEXT),
        (&subject, Type::TEXT),
        (&detail, Type::TEXT),
      ],
    )
    .await
    .map_err(db_error("Activity insert"))?;
  Ok(Opened::Entry(row.get("id")))
}

/// Whether an answer says the change was made; `None` for a server error, which cannot say.
fn went_through(status: u16) -> Option<bool> {
  match status {
    ..=399 => Some(true),
    400..=499 => Some(false),
    _ => None,
  }
}

/// Writes how a recorded change ended, after the response so that nobody waits on it.
pub fn close_after_response(ctx: &Context, env: Env, entry: Option<Uuid>, status: u16) {
  let Some(entry) = entry else {
    return;
  };
  let Some(outcome) = went_through(status) else {
    return;
  };
  ctx.wait_until(async move {
    let client = match get_db_client(&env).await {
      Ok(client) => client,
      Err(e) => {
        console_error!("Activity outcome lost: Hyperdrive connection failed: {e}");
        return;
      }
    };
    let closed = client
      .execute_typed(
        "UPDATE organization_activity SET went_through = $2 WHERE id = $1;",
        &[(&entry, Type::UUID), (&outcome, Type::BOOL)],
      )
      .await;
    if let Err(e) = closed {
      console_error!("Activity outcome lost: {e}");
    }
  });
}

/// One page of an organization's record, newest first, from the entry after `before`.
pub async fn read_activity(
  client: &Client,
  org_id: &Uuid,
  before: Option<Uuid>,
) -> Result<ActivityPage> {
  ensure_activity_table(client).await?;
  let limit = PAGE as i64 + 1;
  let rows = client
    .query_typed(
      "SELECT id, at, user_id, email, action, subject_id, detail, went_through,
         CASE WHEN at > now() - interval '7 days' OR action <> ALL ($4) THEN subject END AS subject
       FROM organization_activity
       WHERE org_id = $1 AND at > now() - interval '12 months'
         AND ($2::uuid IS NULL OR (at, id) < (
           SELECT at, id FROM organization_activity WHERE id = $2 AND org_id = $1
         ))
       ORDER BY at DESC, id DESC
       LIMIT $3;",
      &[
        (org_id, Type::UUID),
        (&before, Type::UUID),
        (&limit, Type::INT8),
        (&INVITED, Type::TEXT_ARRAY),
      ],
    )
    .await
    .map_err(db_error("Activity read"))?;
  let entries = rows
    .iter()
    .take(PAGE)
    .map(|row| ActivityEntry {
      id: row.get("id"),
      at: row.get("at"),
      user_id: row.get("user_id"),
      email: row.get("email"),
      action: row.get("action"),
      subject_id: row.get("subject_id"),
      subject: row.get("subject"),
      detail: row.get("detail"),
      went_through: row.get("went_through"),
    })
    .collect();
  Ok(ActivityPage {
    entries,
    more: rows.len() > PAGE,
  })
}

/// Deletes the entries past their 12 months and the invited addresses past their 7 days, a batch of
/// each per run.
pub async fn sweep_activity(env: &Env) -> Result<()> {
  let client = get_db_client(env).await?;
  ensure_activity_table(&client).await?;
  client
    .execute_typed(
      "DELETE FROM organization_activity WHERE id IN (
         SELECT id FROM organization_activity
         WHERE at <= now() - interval '12 months'
         LIMIT $1
       );",
      &[(&SWEEP_LIMIT, Type::INT8)],
    )
    .await
    .map_err(db_error("Activity sweep"))?;
  client
    .execute_typed(
      "UPDATE organization_activity SET subject = NULL WHERE id IN (
         SELECT id FROM organization_activity
         WHERE at <= now() - interval '7 days' AND subject LIKE '%@%' AND action = ANY ($2)
         LIMIT $1
       );",
      &[(&SWEEP_LIMIT, Type::INT8), (&INVITED, Type::TEXT_ARRAY)],
    )
    .await
    .map_err(db_error("Activity address sweep"))?;
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Routes that change something and that no organization's record holds.
  const LEFT_OUT: [&str; 16] = [
    // Stripe's.
    "POST /billing/webhook",
    // Reads and trials with a body.
    "POST /pigeons/batch",
    "POST /pigeons/batch/telemetry",
    "POST /flocks/:flock_id/rules/:rule_id/versions/:version/test",
    "POST /flocks/:flock_id/rules/:rule_id/watch",
    "POST /orgs/:org_id/billing/portal",
    // A person's own.
    "POST /flocks",
    "POST /dashboards/:dashboard_id/copy",
    "PUT /dashboard-state/:scope_key",
    "DELETE /dashboard-state/:scope_key",
    "POST /account/terms",
    "POST /feedback",
    "POST /contact",
    "POST /errors",
    "DELETE /errors",
    "POST /orgs",
  ];

  /// `METHOD /path` of every route in `lib.rs` that is not a read.
  fn writing_routes() -> Vec<String> {
    let source = include_str!("../lib.rs");
    let mut routes = Vec::new();
    for (call, method) in [
      (".post_async(", "POST"),
      (".put_async(", "PUT"),
      (".patch_async(", "PATCH"),
      (".delete_async(", "DELETE"),
    ] {
      for (at, _) in source.match_indices(call) {
        let path = source[at..].split('"').nth(1).expect("a quoted path");
        // A device or another service calls these, not a person.
        if path.starts_with("/device/") || path.starts_with("/internal/") {
          continue;
        }
        routes.push([method, path].join(" "));
      }
    }
    routes
  }

  #[test]
  fn every_route_that_changes_something_is_recorded_or_left_out_by_name() {
    let routes = writing_routes();
    assert!(routes.len() > 50, "found {} routes", routes.len());
    for route in routes {
      let (method, path) = route.split_once(' ').expect("a method and a path");
      let change = change_of(&Method::from(method.to_string()), path);
      let left_out = LEFT_OUT.contains(&route.as_str());
      assert_eq!(change.is_none(), left_out, "{route}");
      if let Some(change) = change {
        let label = capsules::activity_label(change.action);
        assert!(label.is_some(), "{} has no words", change.action);
      }
    }
  }

  #[test]
  fn a_config_write_names_the_keys_it_changes_and_the_image_first() {
    let before = r#"{"interval":60,"units":"C","firmware":{"version":"1.0.0"}}"#;
    let after = json!({ "interval": 90, "firmware": { "version": "1.1.0" } });
    let changed = changed_keys(&after, Some(before));
    assert_eq!(changed.as_deref(), Some("firmware 1.1.0, interval, units"));

    let removed = changed_keys(&json!({ "interval": 60, "units": "C" }), Some(before));
    assert_eq!(removed.as_deref(), Some("firmware removed"));
    let same = json!({ "interval": 60, "units": "C", "firmware": { "version": "1.0.0" } });
    assert_eq!(changed_keys(&same, Some(before)), None);
    assert_eq!(changed_keys(&json!({}), None), None);
  }

  #[test]
  fn a_text_is_kept_short_and_without_a_nul() {
    let text = |text: &str| capped(Some(text.to_string()));
    assert_eq!(text("a\u{0}b\u{0}").as_deref(), Some("ab"));
    assert_eq!(text(&"é".repeat(201)), Some("é".repeat(200)));
    assert_eq!(capped(None), None);
  }

  #[test]
  fn a_secret_in_the_body_stays_out_of_the_entry() {
    let command = json!({ "cmd": "  wifi connect -p hunter2" });
    let detail = detail_of("pigeon_shell", &command, None);
    assert_eq!(detail.as_deref(), Some("wifi"));

    let to = json!({ "telemetry_endpoint": {
      "url": "https://a:hunter2@in.example.com/v1?k=hunter2", "auth_token": "hunter2"
    } });
    let detail = detail_of("pigeon_forwarding", &to, None);
    assert_eq!(detail.as_deref(), Some("in.example.com"));
    let off = json!({ "telemetry_endpoint": null });
    let detail = detail_of("pigeon_forwarding", &off, None);
    assert_eq!(detail.as_deref(), Some("off"));
  }

  #[test]
  fn each_kind_of_change_says_what_it_was() {
    let cases = [
      (
        "pigeon_updated",
        json!({ "name": "A", "tags": "b", "board": null }),
        None,
        "name, tags",
      ),
      (
        "pigeon_moved",
        json!({ "flock_id": "f" }),
        Some("North"),
        "North",
      ),
      (
        "pigeon_suspension",
        json!({ "suspended": true }),
        None,
        "suspended",
      ),
      (
        "pigeon_suspension",
        json!({ "suspended": false }),
        None,
        "resumed",
      ),
      (
        "pigeon_config",
        json!({ "target_config": { "a": 1 } }),
        None,
        "a",
      ),
      (
        "flock_config",
        json!({ "target_config": { "a": 1 } }),
        Some("{}"),
        "a",
      ),
      ("pigeon_shared", json!({ "role": "viewer" }), None, "viewer"),
      ("invite_created", json!({ "role": "admin" }), None, "admin"),
      (
        "invite_accepted",
        json!({ "token": "hunter2" }),
        Some("admin"),
        "admin",
      ),
      (
        "firmware_released",
        json!({ "released": true }),
        None,
        "released",
      ),
      (
        "firmware_released",
        json!({ "released": false }),
        None,
        "withdrawn",
      ),
      (
        "member_role",
        json!({ "role": "admin" }),
        Some("viewer"),
        "viewer to admin",
      ),
      (
        "billing_checkout",
        json!({ "plan": "growth" }),
        None,
        "growth",
      ),
      ("billing_plan", json!({ "plan": "scale" }), None, "scale"),
    ];
    for (action, body, before, detail) in cases {
      assert_eq!(
        detail_of(action, &body, before).as_deref(),
        Some(detail),
        "{action}"
      );
    }
    assert_eq!(detail_of("pigeon_deleted", &Value::Null, Some("{}")), None);
  }

  #[test]
  fn a_thing_the_change_makes_is_named_by_the_request() {
    let url = Url::parse("https://api.example.com/x?board=b&version=2.4.0").expect("a url");
    let cases = [
      (
        "pigeon_registered",
        json!({ "name": "Sign 7", "serial": "S7" }),
        Some("Sign 7"),
      ),
      (
        "pigeon_registered",
        json!({ "name": "", "serial": "S7" }),
        Some("S7"),
      ),
      (
        "alert_created",
        json!({ "name": "Too hot" }),
        Some("Too hot"),
      ),
      ("dashboard_created", json!({ "name": "Wall" }), Some("Wall")),
      (
        "invite_created",
        json!({ "email": "a@example.com" }),
        Some("a@example.com"),
      ),
      ("firmware_uploaded", Value::Null, Some("2.4.0")),
      ("pigeon_updated", json!({ "name": "New name" }), None),
    ];
    for (action, body, subject) in cases {
      assert_eq!(
        made_subject(action, &body, &url).as_deref(),
        subject,
        "{action}"
      );
    }
  }

  #[test]
  fn an_image_and_a_builds_strings_are_not_read_for_the_entry() {
    assert!(reads_body(&Method::Put, "pigeon_config"));
    assert!(!reads_body(&Method::Delete, "pigeon_deleted"));
    assert!(!reads_body(&Method::Post, "firmware_uploaded"));
    assert!(!reads_body(&Method::Put, "log_dictionary"));
  }

  #[test]
  fn a_body_the_entry_takes_nothing_from_is_not_read() {
    for action in [
      "alert_updated",
      "billing_details",
      "dashboard_updated",
      "firmware_bound",
      "organization_updated",
      "rule_deployed",
      "rule_saved",
      "rule_updated",
    ] {
      assert!(!reads_body(&Method::Put, action), "{action}");
    }
    for action in ["dashboard_created", "flock_transferred", "invite_accepted"] {
      assert!(reads_body(&Method::Post, action), "{action}");
    }
  }

  #[test]
  fn access_firmware_and_what_cannot_be_undone_are_sensitive() {
    for (method, path, sensitive) in [
      (Method::Delete, "/pigeons/a", true),
      (Method::Post, "/pigeons/a/shell", true),
      (Method::Put, "/orgs/a/members/b", true),
      (Method::Post, "/flocks/a/firmware", true),
      (Method::Put, "/pigeons/a", false),
      (Method::Put, "/dashboards/a", false),
    ] {
      let change = change_of(&method, path).expect("a recorded change");
      assert_eq!(change.sensitive, sensitive, "{path}");
    }
    assert_eq!(change_of(&Method::Get, "/pigeons/a"), None);
  }

  #[test]
  fn only_an_answer_that_can_tell_says_how_a_change_ended() {
    assert_eq!(went_through(200), Some(true));
    assert_eq!(went_through(399), Some(true));
    assert_eq!(went_through(400), Some(false));
    assert_eq!(went_through(499), Some(false));
    assert_eq!(went_through(500), None);
    assert_eq!(went_through(504), None);
  }

  #[test]
  fn a_long_name_is_cut_by_characters() {
    let long = "é".repeat(201);
    assert_eq!(capped(Some(long)), Some("é".repeat(200)));
    assert_eq!(capped(None), None);
  }
}
