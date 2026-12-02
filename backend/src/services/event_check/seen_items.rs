//! The item ids an event task has seen, and the new items no run has handled yet.
//!
//! The task keeps the ids seen most recently, `KEPT_ITEM_IDS` of them, plus every
//! pending item. An id that drops out of that set and comes back reads as new. A
//! check reports at most as many items as the set keeps, so this happens only to an
//! item that left the check's output and returned.

use chrono::Utc;
use diesel::prelude::*;
use serde_json::Value;

use super::items::{CheckItem, MAX_CHECK_ITEMS};
use crate::db::models::CronTaskItem;
use crate::db::schema::cron_task_items::dsl as ti;
use crate::db::sql_types::DbDateTime;

const KEPT_ITEM_IDS: usize = MAX_CHECK_ITEMS;

/// Record what a check reported: every reported id is seen now, and an id not seen
/// before is pending until a run handles it. Returns how many are new.
pub async fn record_check(task_id: &str, items: Vec<CheckItem>) -> anyhow::Result<usize> {
    let task_id = task_id.to_string();
    crate::db::run(move |conn| {
        conn.immediate_transaction(|conn| record_in(conn, &task_id, &items, true))
    })
    .await
}

/// Forget every id and record `items` as seen, none of them new: the first check
/// of a task, or of a changed check.
pub async fn record_baseline(task_id: &str, items: Vec<CheckItem>) -> anyhow::Result<()> {
    let task_id = task_id.to_string();
    crate::db::run(move |conn| {
        conn.immediate_transaction(|conn| record_baseline_in(conn, &task_id, &items))
    })
    .await
}

/// `record_baseline` inside the caller's transaction, which also writes the task.
pub(crate) fn record_baseline_in(
    conn: &mut SqliteConnection,
    task_id: &str,
    items: &[CheckItem],
) -> anyhow::Result<()> {
    diesel::delete(ti::cron_task_items.filter(ti::task_id.eq(task_id))).execute(conn)?;
    record_in(conn, task_id, items, false)?;
    Ok(())
}

fn record_in(
    conn: &mut SqliteConnection,
    task_id: &str,
    items: &[CheckItem],
    keep_new: bool,
) -> anyhow::Result<usize> {
    let now = DbDateTime(Utc::now());
    let reported: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
    let known: Vec<String> = ti::cron_task_items
        .filter(ti::task_id.eq(task_id))
        .filter(ti::item_id.eq_any(&reported))
        .select(ti::item_id)
        .load(conn)?;
    diesel::update(
        ti::cron_task_items
            .filter(ti::task_id.eq(task_id))
            .filter(ti::item_id.eq_any(&known)),
    )
    .set(ti::seen_at.eq(now))
    .execute(conn)?;
    let mut new = 0;
    for item in items {
        if known.contains(&item.id) {
            continue;
        }
        let pending = keep_new.then(|| item.data.to_string());
        let inserted = diesel::insert_into(ti::cron_task_items)
            .values((
                ti::task_id.eq(task_id),
                ti::item_id.eq(&item.id),
                ti::seen_at.eq(now),
                ti::pending_data.eq(pending),
            ))
            .on_conflict_do_nothing()
            .execute(conn)?;
        new += inserted;
    }
    let handled_by_age: Vec<String> = ti::cron_task_items
        .filter(ti::task_id.eq(task_id))
        .filter(ti::pending_data.is_null())
        .order(ti::seen_at.desc())
        .select(ti::item_id)
        .load(conn)?;
    let forgotten = handled_by_age.get(KEPT_ITEM_IDS..).unwrap_or_default();
    if !forgotten.is_empty() {
        diesel::delete(
            ti::cron_task_items
                .filter(ti::task_id.eq(task_id))
                .filter(ti::item_id.eq_any(forgotten)),
        )
        .execute(conn)?;
    }
    Ok(if keep_new { new } else { 0 })
}

/// The new items no run has handled, oldest first, at most `MAX_CHECK_ITEMS`: one
/// run's batch. Checks go on while a run works, so more can be pending; the rest
/// wait for the run after it.
pub async fn pending(task_id: &str) -> anyhow::Result<Vec<CheckItem>> {
    let task_id = task_id.to_string();
    let rows: Vec<CronTaskItem> = crate::db::read(move |conn| {
        Ok(ti::cron_task_items
            .filter(ti::task_id.eq(&task_id))
            .filter(ti::pending_data.is_not_null())
            .order((ti::seen_at.asc(), ti::item_id.asc()))
            .limit(MAX_CHECK_ITEMS as i64)
            .select(CronTaskItem::as_select())
            .load(conn)?)
    })
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| CheckItem {
            data: row
                .pending_data
                .as_deref()
                .and_then(|data| serde_json::from_str(data).ok())
                .unwrap_or(Value::Null),
            id: row.item_id,
        })
        .collect())
}

/// Mark `ids` handled: a run read them.
pub async fn mark_handled(task_id: &str, ids: Vec<String>) -> anyhow::Result<()> {
    let task_id = task_id.to_string();
    crate::db::run(move |conn| {
        diesel::update(
            ti::cron_task_items
                .filter(ti::task_id.eq(&task_id))
                .filter(ti::item_id.eq_any(&ids)),
        )
        .set(ti::pending_data.eq(None::<String>))
        .execute(conn)?;
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::{NewAgentWorkspace, NewCronTask};
    use crate::db::schema::agent_workspaces::dsl as aw;
    use crate::db::schema::cron_tasks::dsl as ct;
    use serde_json::json;

    fn item(id: i64) -> CheckItem {
        CheckItem {
            id: id.to_string(),
            data: json!({ "id": id }),
        }
    }

    async fn insert_task() -> String {
        let task = NewCronTask::new("agent-0", "user-1", "watch", "", "Summarize the item");
        let id = task.id.clone();
        crate::db::run(move |conn| {
            let mut agent = NewAgentWorkspace::new(
                "user-1",
                "soul",
                "user",
                "memory",
                "heartbeat",
                "bootstrap",
            );
            agent.id = "agent-0".to_string();
            diesel::insert_into(aw::agent_workspaces)
                .values(&agent)
                .execute(conn)?;
            diesel::insert_into(ct::cron_tasks)
                .values(&task)
                .execute(conn)?;
            Ok(())
        })
        .await
        .unwrap();
        id
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_baseline_records_nothing_new_and_later_ids_are_pending_until_handled() {
        let _db = crate::db::testing::test_db();
        let task = insert_task().await;
        record_baseline(&task, vec![item(1), item(2)])
            .await
            .unwrap();
        assert!(pending(&task).await.unwrap().is_empty());

        assert_eq!(
            record_check(&task, vec![item(1), item(2), item(3)])
                .await
                .unwrap(),
            1
        );
        assert_eq!(record_check(&task, vec![item(3)]).await.unwrap(), 0);
        assert_eq!(pending(&task).await.unwrap(), vec![item(3)]);

        mark_handled(&task, vec!["3".into()]).await.unwrap();
        assert!(pending(&task).await.unwrap().is_empty());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn keeps_the_ids_seen_most_recently() {
        let _db = crate::db::testing::test_db();
        let task = insert_task().await;
        record_baseline(&task, (0..100).map(item).collect())
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        // Every id but 0 is seen again, and 100 is new.
        let latest: Vec<CheckItem> = (1..=100).map(item).collect();
        assert_eq!(record_check(&task, latest.clone()).await.unwrap(), 1);
        mark_handled(&task, vec!["100".into()]).await.unwrap();
        // 101 handled ids: the one seen longest ago, 0, is forgotten.
        record_check(&task, latest).await.unwrap();

        assert_eq!(record_check(&task, vec![item(50)]).await.unwrap(), 0);
        assert_eq!(record_check(&task, vec![item(0)]).await.unwrap(), 1);
    }
}
