//! A session is unique per station context even for independent engine connections.

use prost::Message;
use prost_types::Timestamp;
use qsoripper_core::proto::qsoripper::domain::{ActivationSession, ActivationStatus, QsoRecord};
use qsoripper_core::storage::{ActivationStore, LogbookStore};
use qsoripper_storage_memory::MemoryStorage;
use qsoripper_storage_sqlite::SqliteStorageBuilder;
use std::sync::Arc;
use tokio::sync::Barrier;

type TestResult = Result<(), Box<dyn std::error::Error>>;
const CONTEXT: &str = "K7TST|W1AW|Field";

fn visit(id: &str, context: &str, seconds: i64) -> ActivationSession {
    ActivationSession {
        session_id: id.into(),
        start_operation_id: format!("operation-{id}"),
        station_context_id: context.into(),
        status: ActivationStatus::Active.into(),
        started_at: Some(Timestamp { seconds, nanos: 0 }),
        revision: 1,
        ..Default::default()
    }
}

async fn exercise(first: &dyn ActivationStore, second: &dyn ActivationStore) -> TestResult {
    let visit_a = visit("a", CONTEXT, 100);
    let visit_b = visit("b", CONTEXT, 100);
    let mut other = visit("c", "K7TST|K7TST|Field", 50);
    assert!(first.try_start(&visit_a).await?);
    assert!(!second.try_start(&visit_b).await?);
    assert!(second
        .by_operation(&visit_b.start_operation_id)
        .await?
        .is_none());
    other
        .start_operation_id
        .clone_from(&visit_a.start_operation_id);
    assert!(!second.try_start(&other).await?);
    other.start_operation_id = "different".into();
    assert!(second.try_start(&other).await?);
    assert_eq!(
        first.active(&other.station_context_id).await?,
        Some(other.clone())
    );

    let mut closed = visit_a.clone();
    closed.status = ActivationStatus::Closed.into();
    closed.revision = 2;
    assert!(!second.try_transition(&closed, 9).await?);
    assert_eq!(first.active(CONTEXT).await?, Some(visit_a.clone()));
    assert!(first.try_transition(&closed, 1).await?);
    assert!(!second.try_transition(&closed, 1).await?);
    assert_eq!(
        second.by_operation(&visit_a.start_operation_id).await?,
        Some(closed.clone())
    );
    assert!(second.active(CONTEXT).await?.is_none());
    assert!(second.try_start(&visit_b).await?);
    let mut resumed = visit_a;
    resumed.revision = 3;
    assert!(!first.try_transition(&resumed, 2).await?);
    assert_eq!(second.get("a").await?, Some(closed.clone()));
    assert_eq!(first.active(CONTEXT).await?, Some(visit_b.clone()));
    assert_eq!(first.list(1, 0).await?, [visit_b]);
    assert_eq!(second.list(2, 1).await?, [closed, other]);
    assert!(second.list(5, 3).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn migration_leaves_old_visits_unassigned_and_indexes_new_links() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.db");
    let original = QsoRecord {
        local_id: "old".into(),
        station_callsign: "K7TST".into(),
        worked_callsign: "W1AW".into(),
        my_pota_refs: vec!["US-0001".into()],
        ..Default::default()
    };
    {
        let db = sqlite::open(&path)?;
        db.execute(include_str!("../src/migrations/0001_initial.sql"))?;
        let mut insert = db.prepare(
            "INSERT INTO qsos(local_id,station_callsign,worked_callsign,band,mode,sync_status,record)
             VALUES ('old','K7TST','W1AW',0,0,0,?)",
        )?;
        insert.bind((1, original.encode_to_vec().as_slice()))?;
        insert.next()?;
    }
    let storage = SqliteStorageBuilder::new().path(&path).build()?;
    assert_eq!(storage.get_qso("old").await?, Some(original));
    assert!(storage.list(10, 0).await?.is_empty());
    let db = sqlite::open(&path)?;
    let mut count = db.prepare("SELECT count(*) FROM qsos WHERE activation_session_id IS NULL")?;
    count.next()?;
    assert_eq!(count.read::<i64, _>(0)?, 1);
    for (query, index) in [
        (
            "EXPLAIN QUERY PLAN SELECT record FROM activation_sessions
          WHERE context_id='K7TST' AND status=1",
            "idx_activation_active",
        ),
        (
            "EXPLAIN QUERY PLAN SELECT record FROM qsos
          WHERE deleted_at_ms IS NULL AND activation_session_id='visit'
          ORDER BY utc_timestamp_ms, local_id LIMIT 100",
            "idx_qsos_activation",
        ),
    ] {
        let mut plan = db.prepare(query)?;
        let mut details = String::new();
        while plan.next()? == sqlite::State::Row {
            details.push_str(&plan.read::<String, _>("detail")?);
        }
        assert!(details.contains(index), "{details}");
    }
    Ok(())
}

#[tokio::test]
async fn revisions_context_and_paging_match_across_backends() -> TestResult {
    let memory = MemoryStorage::new();
    exercise(&memory, &memory).await?;
    let dir = tempfile::tempdir()?;
    let builder = SqliteStorageBuilder::new().path(dir.path().join("sessions.db"));
    exercise(&builder.clone().build()?, &builder.clone().build()?).await?;
    let reopened = builder.build()?;
    assert_eq!(reopened.active(CONTEXT).await?, reopened.get("b").await?);
    assert_eq!(reopened.list(10, 0).await?.len(), 3);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn competing_writers_cannot_both_start() -> TestResult {
    let dir = tempfile::tempdir()?;
    let builder = SqliteStorageBuilder::new().path(dir.path().join("concurrent.db"));
    let gate = Arc::new(Barrier::new(2));
    let start = |id: &'static str| {
        let gate = Arc::clone(&gate);
        let connection = builder.clone().build()?;
        Ok::<_, qsoripper_core::storage::StorageError>(tokio::spawn(async move {
            gate.wait().await;
            connection.try_start(&visit(id, CONTEXT, 100)).await
        }))
    };
    let a = start("a")?;
    let b = start("b")?;
    let (left, right) = tokio::join!(a, b);
    let won = left??;
    assert_ne!(won, right??);
    let reopened = builder.build()?;
    let winner = visit(if won { "a" } else { "b" }, CONTEXT, 100);
    assert_eq!(reopened.active(CONTEXT).await?, Some(winner.clone()));
    assert_eq!(reopened.list(100, 0).await?, [winner]);
    Ok(())
}
