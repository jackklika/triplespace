//! `view.job` and `view.job_reject` (step 2; 0011 §6.3; 0013 §5.5) from the `job` log
//! events of payloads.md §5: `start` opens the row, `finish`, `fail`, `revert`,
//! `interrupt` (0011 A36), `reject` and `close` (0104 §1, §2) close it. A batch's start
//! carries the hash of its value as `batch`, kept in its own column so that a write
//! naming the hash finds the open batch (0104 §1). A job's rejects travel on its finish record as `params.rejects`, the first N for
//! the job page (0010 §9); an import's own counts, as `params.import`, are kept under
//! `counts.import`, and an export job's file, as `params.export`, under `counts.export`
//! (0104 A9). Why a job is run, where its submitter said, is the comment part of its start
//! (0118 §6) and is kept among the row's `params`, where the job's page reads it: an event's
//! comment is shown to everyone, and a job's reason is not, so `view.activity` leaves it out.

use scatter_log::cbor::Value;
use scatter_log::header::Header;
use scatter_log::record::Record;
use scatter_projection::{Applied, Backend, BoxFuture, Projection, Step};

use crate::backend::PgCx;
use crate::common::{
    PAYLOAD_LOGEVENT, attested, comment, content, offset_db, partition_info, time_of, to_jsonb,
};
use scatter_log_postgres::PgClient;

fn sql(e: &tokio_postgres::Error) -> String {
    crate::common::describe(e)
}

/// The action of the event that carries a job's rejected lines apart from its finish
/// (0126 A32); `scatter-ingest` writes it.
const REJECTED_LINES: &str = "rejected-lines";

/// The parameter under which a job of `mode` shows why it is run: a revert's and a Nuke's
/// `reason`, any other's `summary`. `scatter-ingest` writes the start's comment from it.
pub(crate) fn why(mode: Option<&str>) -> &'static str {
    match mode {
        Some("revert" | "nuke") => "reason",
        _ => "summary",
    }
}

/// Whether a record is a job's start that holds in its content why the job is run, as
/// every start written before the comment part held it does: an erasure of its comment
/// takes that content too (01 §5.1).
///
/// 0126 §2 (A60).
#[must_use]
pub fn reason_in_content(record: &Record) -> bool {
    if record.header().payload_type != PAYLOAD_LOGEVENT {
        return false;
    }
    let Ok(Some(event)) = content(record) else {
        return false;
    };
    let Some(params) = event.get("params") else {
        return false;
    };
    event.get("type").is_some_and(|t| t.text_eq("job"))
        && event.get("action").is_some_and(|a| a.text_eq("start"))
        && params
            .get("args")
            .and_then(|a| a.get(why(text(params, "mode").as_deref())))
            .is_some_and(|w| w.as_text().is_some())
}

/// Takes the uploaded file of every job of `tenant`, claimed or not, for an erasure in
/// its unit of work (03 §9.9; 0126 A38, A48). The file is a copy of what the job writes as
/// records, and no re-derivation reaches it: a job run from it after the erasure would
/// write an erased revision again, since it would not find it present, whether it is a
/// job whose runner died, one still waiting that holds the same pages as an earlier
/// import, or the run under way. A claim of a row with no file fails the job, and the
/// run under way looks at its row in each unit of work it writes in and stops.
///
/// # Errors
///
/// The database's.
pub(crate) async fn take_files(cx: &PgCx, tenant: &str) -> Result<(), String> {
    cx.execute(
        "UPDATE ops.job_queue SET payload = NULL
          WHERE tenant = $1 AND payload IS NOT NULL",
        &[&tenant],
    )
    .await
    .map_err(|e| sql(&e))?;
    Ok(())
}

/// Takes the rejects the followers' rows hold until their day closes, for an erasure in
/// its unit of work (03 §9.10). A reject says why upstream's state of an entity was
/// refused, which can quote it, and names no record an erasure could find it by, so each
/// row the erasure can concern loses all of them: every row of `tenant`, its entity
/// sources' followers; or, for a takedown, the row of the one `followed`, a provider's,
/// which is the instance's (`tenant` is `""`), or that of a source of `tenant`'s (0126
/// A64). The day's open job and the one still compacting lose their rejects and keep
/// their counts, how many were rejected with them.
/// A running follower holds its own copy: `rejects_taken` counts up, and the follower,
/// which looks at it before it saves its row or closes its day, drops what it held.
///
/// 0126 §2 (A58).
///
/// # Errors
///
/// The database's.
pub async fn take_rejects(cx: &PgCx, tenant: &str, followed: Option<&str>) -> Result<(), String> {
    cx.execute(
        "UPDATE ops.repo_cursor
            SET job = job #- '{open,rejects}' #- '{closing,job,rejects}' #- '{rejects}',
                rejects_taken = rejects_taken + 1
          WHERE tenant = $1
            AND ($2::text IS NULL OR
                 (kind = CASE WHEN $1 = '' THEN 'provider' ELSE 'source' END AND name = $2))",
        &[&tenant, &followed],
    )
    .await
    .map_err(|e| sql(&e))?;
    Ok(())
}

/// `view.job` and `view.job_reject`.
#[derive(Debug, Default, Clone, Copy)]
pub struct JobProjection;

/// The tree size a checkpoint note commits to: its second line.
fn checkpoint_size(note: &str) -> Option<i64> {
    note.lines().nth(1)?.trim().parse().ok()
}

fn text(v: &Value, field: &str) -> Option<String> {
    v.get(field).and_then(Value::as_text).map(str::to_owned)
}

/// What every job event carries.
struct Event<'a> {
    tenant: &'a str,
    job_id: i64,
    time: std::time::SystemTime,
    params: &'a Value,
    offset: i64,
}

async fn start(cx: &PgCx, ev: &Event<'_>, record: &Record) -> Result<u64, String> {
    let Event {
        tenant,
        job_id,
        time,
        params,
        offset,
    } = ev;
    let (tenant, job_id, time, params, offset) = (*tenant, *job_id, *time, *params, *offset);
    let actor = attested(record).actor.unwrap_or_default();
    let mut args = params
        .get("args")
        .map_or_else(|| serde_json::json!({}), to_jsonb);
    if let (Some(words), Some(args)) = (comment(record), args.as_object_mut()) {
        args.insert(why(text(params, "mode").as_deref()).into(), words.into());
    }
    let batch = params.get("args").and_then(|a| text(a, "batch"));
    cx.execute(
                "INSERT INTO view.job (tenant, job_id, actor_key, requested_by, source, source_version, adapter_version,
                                       mode, graph, params, status, started, start_offset, batch)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'running', $11, $12, $13)
                 ON CONFLICT (tenant, job_id) DO UPDATE SET
                   actor_key = EXCLUDED.actor_key, requested_by = EXCLUDED.requested_by, source = EXCLUDED.source,
                   source_version = EXCLUDED.source_version, adapter_version = EXCLUDED.adapter_version,
                   mode = EXCLUDED.mode, graph = EXCLUDED.graph, params = EXCLUDED.params,
                   started = EXCLUDED.started, start_offset = EXCLUDED.start_offset, batch = EXCLUDED.batch,
                   status = 'running', finished = NULL, counts = NULL, finish_offset = NULL",
                &[
                    &tenant,
                    &job_id,
                    &actor,
                    &text(params, "requested_by"),
                    &text(params, "source").unwrap_or_default(),
                    &text(params, "version").or_else(|| text(params, "snapshot")),
                    &text(params, "adapter"),
                    &text(params, "mode"),
                    &text(params, "graph").unwrap_or_default(),
                    &args,
                    &time,
                    &offset,
                    &batch,
                ],
            )
            .await
            .map_err(|e| sql(&e))
}

async fn close(cx: &PgCx, ev: &Event<'_>, action: &str) -> Result<u64, String> {
    let Event {
        tenant,
        job_id,
        time,
        params,
        offset,
    } = ev;
    let (tenant, job_id, time, params, offset) = (*tenant, *job_id, *time, *params, *offset);
    let status = match action {
        "finish" => "finished",
        "fail" => "failed",
        "interrupt" => "interrupted",
        "reject" => "rejected",
        "close" => "closed",
        _ => "reverted",
    };
    let counts = match action {
        "finish" => {
            let mut c = params
                .get("counts")
                .map_or_else(|| serde_json::json!({}), to_jsonb);
            if let (Some(m), Some(obj)) = (params.get("hash_mismatches"), c.as_object_mut()) {
                obj.insert("hash_mismatches".into(), to_jsonb(m));
            }
            // An import's own counts (0008 §9): revisions written, present, restored; a
            // revert's: the job reverted, how many records, and what was skipped (0104 §3);
            // an export job's: its file, its size, what was missing, its notices (0104 A9).
            // A Nuke's: what it deleted, rolled back and hid, and what it left alone (0047 §7).
            for key in ["import", "reverts", "reverted", "skipped", "export", "nuke"] {
                if let (Some(v), Some(obj)) = (params.get(key), c.as_object_mut()) {
                    obj.insert(key.into(), to_jsonb(v));
                }
            }
            c
        }
        _ => to_jsonb(params),
    };
    let checkpoint = text(params, "checkpoint").and_then(|n| checkpoint_size(&n));
    let sweep = params.get("sweep");
    let sweep_count = sweep
        .and_then(|s| s.get("count"))
        .and_then(Value::as_u64)
        .and_then(|n| i32::try_from(n).ok());
    let sweep_threshold = sweep
        .and_then(|s| s.get("threshold"))
        .and_then(Value::as_u64)
        .and_then(|n| i32::try_from(n).ok());
    let mut n = cx
        .execute(
            "UPDATE view.job SET status = $3, finished = $4, counts = $5, checkpoint_size = $6,
                                     sweep_count = $7, sweep_threshold = $8, finish_offset = $9
                 WHERE tenant = $1 AND job_id = $2",
            &[
                &tenant,
                &job_id,
                &status,
                &time,
                &counts,
                &checkpoint,
                &sweep_count,
                &sweep_threshold,
                &offset,
            ],
        )
        .await
        .map_err(|e| sql(&e))?;
    if n == 0 {
        return Err(format!(
            "job {job_id} has no start record before its {action}"
        ));
    }
    n += rejects(cx, tenant, job_id, params).await?;
    Ok(n)
}

/// Writes the rejected lines an event carries: a `job/rejected-lines` event's, or those of
/// a finish written before that event was (0126 A32).
async fn rejects(cx: &PgCx, tenant: &str, job_id: i64, params: &Value) -> Result<u64, String> {
    let Some(Value::Array(rejects)) = params.get("rejects") else {
        return Ok(0);
    };
    let mut n = 0;
    for (i, r) in rejects.iter().enumerate() {
        let line = r
            .get("line")
            .and_then(Value::as_u64)
            .and_then(|l| i64::try_from(l).ok())
            .unwrap_or_else(|| i64::try_from(i).unwrap_or(i64::MAX));
        let match_key = r
            .get("match")
            .map(|m| serde_json::to_string(&to_jsonb(m)).unwrap_or_default());
        let reason = text(r, "reason").unwrap_or_default();
        n += cx
            .execute(
                "INSERT INTO view.job_reject (tenant, job_id, line, match_key, reason) VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (tenant, job_id, line) DO UPDATE SET match_key = EXCLUDED.match_key, reason = EXCLUDED.reason",
                &[&tenant, &job_id, &line, &match_key, &reason],
            )
            .await
            .map_err(|e| sql(&e))?;
    }
    Ok(n)
}

/// Whether a record is a job's event that carries rejected lines, which an erasure may
/// take the content of (03 §9.10; 0126 A29, A32): a `job/rejected-lines` event, or a finish
/// written before that event was, which holds the lines with its counts.
#[must_use]
pub fn carries_rejects(record: &Record) -> bool {
    if record.header().payload_type != PAYLOAD_LOGEVENT {
        return false;
    }
    let Ok(Some(event)) = content(record) else {
        return false;
    };
    event.get("type").is_some_and(|t| t.text_eq("job"))
        && (event
            .get("action")
            .is_some_and(|a| a.text_eq(REJECTED_LINES))
            || matches!(
                event.get("params").and_then(|p| p.get("rejects")),
                Some(Value::Array(lines)) if !lines.is_empty()
            ))
}

/// The job a log event with no content is about: its key, which is all an erased event
/// keeps of its job.
pub(crate) fn job_of(record: &Record) -> Option<i64> {
    record
        .header()
        .key
        .as_deref()?
        .parse::<u64>()
        .ok()?
        .try_into()
        .ok()
}

/// Replays a job's event that lost its content. The job events an erasure takes the
/// content of are a start that held why the job was run ([`reason_in_content`]) and those
/// that carry rejected lines ([`carries_rejects`]). The first opens the job with what its
/// record still says, who ran it and when, and no source, graph or parameters; it is the
/// one whose job has no row, or whose row it opened. The second is either the lines' own
/// event, which the finish follows, or an older finish: the job is closed as `erased`,
/// with no counts, where it is still running, and the finish that follows a lines' event
/// then closes it as it would have (0126 A32).
///
/// 0126 §2 (A32, A60).
async fn replay_erased(cx: &PgCx, record: &Record) -> Result<u64, String> {
    let Some(job_id) = job_of(record) else {
        return Ok(0);
    };
    let tenant = partition_info(cx, record.header().partition).await?.tenant;
    let (time, offset) = (time_of(record.header().appended_at), offset_db(record)?);
    let opened = cx
        .execute(
            "INSERT INTO view.job (tenant, job_id, actor_key, source, graph, params, status, started, start_offset)
             VALUES ($1, $2, $3, '', '', '{}', 'running', $4, $5)
             ON CONFLICT (tenant, job_id) DO UPDATE SET
               actor_key = EXCLUDED.actor_key, requested_by = NULL, source = '', source_version = NULL,
               adapter_version = NULL, mode = NULL, graph = '', params = '{}', batch = NULL,
               started = EXCLUDED.started, status = 'running', finished = NULL, counts = NULL,
               finish_offset = NULL
             WHERE view.job.start_offset = EXCLUDED.start_offset",
            &[
                &tenant,
                &job_id,
                &attested(record).actor.unwrap_or_default(),
                &time,
                &offset,
            ],
        )
        .await
        .map_err(|e| sql(&e))?;
    if opened > 0 {
        return Ok(opened);
    }
    cx.execute(
        "UPDATE view.job SET status = 'erased', finished = $3, counts = NULL, checkpoint_size = NULL,
                             sweep_count = NULL, sweep_threshold = NULL, finish_offset = $4
         WHERE tenant = $1 AND job_id = $2 AND status = 'running'",
        &[&tenant, &job_id, &time, &offset],
    )
    .await
    .map_err(|e| sql(&e))
}

/// What an erasure of a part of a job's event does, in the erasure's unit of work: the
/// job's rows are written again from the events under its key, as a rebuild writes them,
/// so what the event no longer says is in neither: a start that lost its attestation
/// names no account that ran the job. Why a job is run is in the row its runner runs it
/// from too (`ops.job_queue.params`), which loses it here: a
/// run that has begun holds its own copy until it ends, and the records it writes give it
/// as their comment, which an erasure of each takes.
///
/// 0126 §2 (A32, A60, A66).
///
/// # Errors
///
/// The database's.
pub(crate) async fn erased(cx: &PgCx, tenant: &str, record: &Record) -> Result<(), String> {
    let (Some(job_id), Some(key)) = (job_of(record), record.header().key.as_deref()) else {
        return Ok(());
    };
    for delete in [
        "DELETE FROM view.job_reject WHERE tenant = $1 AND job_id = $2",
        "DELETE FROM view.job WHERE tenant = $1 AND job_id = $2",
    ] {
        cx.execute(delete, &[&tenant, &job_id])
            .await
            .map_err(|e| sql(&e))?;
    }
    let events = scatter_log_postgres::log::read_by_key(cx, record.header().partition, key)
        .await
        .map_err(|e| e.to_string())?;
    for (_, event) in &events {
        apply_event(cx, event).await?;
    }
    if !record.body().content().is_erased() && !record.body().comment().is_erased() {
        return Ok(());
    }
    cx.execute(
        "UPDATE ops.job_queue SET params = params - 'summary' - 'reason'
          WHERE tenant = $1 AND job_id = $2 AND params ?| ARRAY['summary', 'reason']",
        &[&tenant, &job_id],
    )
    .await
    .map_err(|e| sql(&e))?;
    Ok(())
}

/// Applies one record of a `log` partition, where it is a job's event.
async fn apply_event(cx: &PgCx, record: &Record) -> Result<u64, String> {
    let Some(event) = content(record)? else {
        if record.body().content().is_erased() {
            return replay_erased(cx, record).await;
        }
        return Ok(0);
    };
    if !event.get("type").is_some_and(|t| t.text_eq("job")) {
        return Ok(0);
    }
    let tenant = partition_info(cx, record.header().partition).await?.tenant;
    let action = event
        .get("action")
        .and_then(Value::as_text)
        .ok_or("a log event has `action`")?;
    let job_id = event
        .get("target")
        .and_then(|t| t.get("id"))
        .and_then(Value::as_u64)
        .ok_or("a job event's target is `{kind: job, id}`")?;
    let ev = Event {
        tenant: &tenant,
        job_id: i64::try_from(job_id).map_err(|e| e.to_string())?,
        time: time_of(
            event
                .get("time")
                .and_then(Value::as_u64)
                .unwrap_or(record.header().appended_at),
        ),
        params: &event
            .get("params")
            .cloned()
            .unwrap_or_else(|| Value::map(Vec::new())),
        offset: offset_db(record)?,
    };
    match action {
        "start" => start(cx, &ev, record).await,
        "finish" | "fail" | "revert" | "interrupt" | "reject" | "close" => {
            close(cx, &ev, action).await
        }
        REJECTED_LINES => rejects(cx, ev.tenant, ev.job_id, ev.params).await,
        other => Err(format!("unknown job action `{other}`")),
    }
}

impl<B: Backend<Cx = PgCx>> Projection<B> for JobProjection {
    fn name(&self) -> &'static str {
        "job"
    }

    fn step(&self) -> Step {
        Step::Sources
    }

    fn accepts(&self, header: &Header) -> bool {
        header.payload_type == PAYLOAD_LOGEVENT
    }

    fn apply<'a>(
        &'a self,
        cx: &'a mut PgCx,
        record: &'a Record,
    ) -> BoxFuture<'a, Result<Applied, String>> {
        Box::pin(async move {
            let n = apply_event(cx, record).await?;
            Ok(Applied::rows(usize::try_from(n).unwrap_or(0)))
        })
    }

    fn reset<'a>(&'a self, cx: &'a mut PgCx, partition: u64) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let tenant = partition_info(cx, partition).await?.tenant;
            cx.execute("DELETE FROM view.job_reject WHERE tenant = $1", &[&tenant])
                .await
                .map_err(|e| sql(&e))?;
            cx.execute("DELETE FROM view.job WHERE tenant = $1", &[&tenant])
                .await
                .map(|_| ())
                .map_err(|e| sql(&e))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_sizes() {
        assert_eq!(
            checkpoint_size("librarybase.org/log/local\n350103\nBASE64ROOT\n\n— sig\n"),
            Some(350_103)
        );
        assert_eq!(checkpoint_size("one line"), None);
    }
}
