use super::*;
use crate::helpers::rule_store::pg::{Scratch, run};

/// Sets this hour's count without the code under test.
async fn set_posts(client: &Client, posts: i32) {
  client
    .execute(
      "INSERT INTO feedback_hours (hour, posts) VALUES (date_trunc('hour', now()), $1)
       ON CONFLICT (hour) DO UPDATE SET posts = $1",
      &[&posts],
    )
    .await
    .expect("Failed to set the hour's count");
}

/// Every hour's count, oldest first, read without the code under test.
async fn posts(client: &Client) -> Vec<i32> {
  let rows = client
    .query("SELECT posts FROM feedback_hours ORDER BY hour", &[])
    .await
    .expect("Failed to read feedback_hours");
  rows.iter().map(|row| row.get(0)).collect()
}

#[test]
fn the_notice_names_the_cap() {
  assert!(FULL_TEXT.contains(&["mailed ", &FEEDBACK_PER_HOUR.to_string(), " feedback"].concat()));
}

#[test]
#[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
fn thirty_posts_pass_then_one_tells_ops_and_the_rest_are_refused() {
  run(async {
    let db = Scratch::new("feedback_cap").await;
    let client = db.client().await;
    for post in 1..=30 {
      let slot = take_slot(&client).await.expect("Failed to count a post");
      assert_eq!(slot, Slot::Free, "post {post}");
    }
    let mut refused = Vec::with_capacity(3);
    for _ in 0..3 {
      refused.push(take_slot(&client).await.expect("Failed to count a post"));
    }
    assert_eq!(refused, [Slot::JustFull, Slot::Full, Slot::Full]);
    assert_eq!(posts(&client).await, [31]);
    db.drop().await;
  });
}

#[test]
#[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
fn a_full_hour_does_not_refuse_the_next_one() {
  run(async {
    let db = Scratch::new("feedback_hour").await;
    let client = db.client().await;
    client
      .execute(
        "INSERT INTO feedback_hours (hour, posts)
         VALUES (date_trunc('hour', now()) - interval '1 hour', 31)",
        &[],
      )
      .await
      .expect("Failed to fill the last hour");
    let slot = take_slot(&client).await.expect("Failed to count a post");
    assert_eq!(slot, Slot::Free);
    assert_eq!(posts(&client).await, [31, 1]);
    db.drop().await;
  });
}

#[test]
#[ignore = "needs DOVECOTE_TEST_PG: the dev docker Postgres"]
fn a_notice_that_was_not_sent_is_tried_again_by_the_next_post() {
  run(async {
    let db = Scratch::new("feedback_notice").await;
    let client = db.client().await;
    set_posts(&client, 31).await;
    release_notice(&client).await.expect("Failed to release");
    let slot = take_slot(&client).await.expect("Failed to count a post");
    assert_eq!(slot, Slot::JustFull);
    db.drop().await;
  });
}
