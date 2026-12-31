//! 后台任务管理（对应 Node 版 jobs.js）：同一时间只跑一个任务，可复用或拒绝，可取消。

use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};
use tokio::sync::watch;

use crate::error::SgError;
use crate::util::{iso_from_millis, now_ms, random_bytes};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfBusy {
    Reuse,
    Reject,
}

struct JobInner {
    id: String,
    kind: String,
    done: bool,
    cancelled: bool,
    stage: String,
    pct: i64,
    message: String,
    error: Option<String>,
    code: Option<String>,
    state: Option<Value>,
    started_at: i64,
}

struct JobSlot {
    inner: Arc<Mutex<JobInner>>,
    cancel_tx: watch::Sender<bool>,
}

struct Manager {
    jobs: Vec<(String, JobSlot)>,
    active: Option<String>,
}

fn manager() -> &'static Mutex<Manager> {
    static M: OnceLock<Mutex<Manager>> = OnceLock::new();
    M.get_or_init(|| {
        Mutex::new(Manager {
            jobs: Vec::new(),
            active: None,
        })
    })
}

fn prune(m: &mut Manager) {
    while m.jobs.len() > 20 {
        if let Some(pos) = m
            .jobs
            .iter()
            .position(|(_, s)| s.inner.lock().map(|j| j.done).unwrap_or(true))
        {
            m.jobs.remove(pos);
        } else {
            break;
        }
    }
}

#[derive(Clone)]
pub struct JobHandle {
    inner: Arc<Mutex<JobInner>>,
    cancel_tx: watch::Sender<bool>,
}

impl JobHandle {
    pub fn id(&self) -> String {
        self.inner.lock().map(|j| j.id.clone()).unwrap_or_default()
    }

    pub fn kind(&self) -> String {
        self.inner.lock().map(|j| j.kind.clone()).unwrap_or_default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.lock().map(|j| j.cancelled).unwrap_or(false) || *self.cancel_tx.borrow()
    }

    /// 取消信号接收端：可放进 tokio::select! 里中断网络请求。
    pub fn cancel_receiver(&self) -> watch::Receiver<bool> {
        self.cancel_tx.subscribe()
    }

    pub fn update(&self, stage: &str, pct: f64, message: &str) {
        if let Ok(mut j) = self.inner.lock() {
            if j.cancelled {
                return;
            }
            if !stage.is_empty() {
                j.stage = stage.to_string();
            }
            let p = pct.round();
            j.pct = if p.is_finite() { p.clamp(0.0, 100.0) as i64 } else { 0 };
            j.message = message.to_string();
        }
    }

    pub fn set_state(&self, state: Value) {
        if let Ok(mut j) = self.inner.lock() {
            j.state = Some(state);
        }
    }

    pub fn throw_if_cancelled(&self) -> Result<(), SgError> {
        if self.is_cancelled() {
            Err(SgError::new("CANCELLED", "任务已取消"))
        } else {
            Ok(())
        }
    }
}

fn public_job(j: &JobInner) -> Value {
    json!({
        "id": j.id,
        "kind": j.kind,
        "done": j.done,
        "stage": j.stage,
        "pct": j.pct,
        "message": j.message,
        "error": j.error,
        "code": j.code,
        "state": j.state,
        "startedAt": iso_from_millis(j.started_at),
        "canCancel": !j.done,
        "cancelled": j.cancelled,
    })
}

/// 启动一个后台任务，返回任务 ID；需要在本就运行中的 tokio 运行时内调用。
pub fn run_job<F, Fut>(kind: &str, if_busy: IfBusy, work: F) -> Result<String, SgError>
where
    F: FnOnce(JobHandle) -> Fut + Send + 'static,
    Fut: Future<Output = Result<Option<String>, SgError>> + Send + 'static,
{
    let mut m = manager().lock().unwrap();
    if let Some(active_id) = m.active.clone() {
        if let Some((_, slot)) = m.jobs.iter().find(|(jid, _)| *jid == active_id) {
            let done = slot.inner.lock().map(|j| j.done).unwrap_or(true);
            if !done {
                if if_busy == IfBusy::Reuse {
                    return Ok(active_id);
                }
                return Err(SgError::new("JOB_BUSY", "有任务正在进行，请等它完成后再试。"));
            }
        }
    }

    let mut id: String = random_bytes(4).iter().map(|b| format!("{:02x}", b)).collect();
    while m.jobs.iter().any(|(jid, _)| *jid == id) {
        id = random_bytes(4).iter().map(|b| format!("{:02x}", b)).collect();
    }

    let inner = Arc::new(Mutex::new(JobInner {
        id: id.clone(),
        kind: kind.to_string(),
        done: false,
        cancelled: false,
        stage: "start".into(),
        pct: 0,
        message: String::new(),
        error: None,
        code: None,
        state: None,
        started_at: now_ms(),
    }));
    let (tx, _rx) = watch::channel(false);
    let handle = JobHandle {
        inner: inner.clone(),
        cancel_tx: tx.clone(),
    };
    m.jobs.push((
        id.clone(),
        JobSlot {
            inner: inner.clone(),
            cancel_tx: tx,
        },
    ));
    m.active = Some(id.clone());
    prune(&mut m);
    drop(m);

    let h = handle.clone();
    tokio::spawn(async move {
        let res = work(h.clone()).await;
        let mut j = h.inner.lock().unwrap();
        j.done = true;
        let cancelled = j.cancelled || matches!(&res, Err(e) if e.code == "CANCELLED");
        if cancelled {
            j.cancelled = true;
            j.stage = "cancelled".into();
            j.code = Some("CANCELLED".into());
            j.error = Some("任务已取消".into());
            j.message = "已取消".into();
            return;
        }
        match res {
            Ok(final_msg) => {
                j.pct = 100;
                j.stage = "done".into();
                if let Some(m) = final_msg.filter(|m| !m.is_empty()) {
                    j.message = m;
                } else if j.message.is_empty() {
                    j.message = "完成".into();
                }
            }
            Err(e) => {
                j.stage = "error".into();
                j.error = Some(e.message.clone());
                j.code = Some(if e.code.is_empty() { "ERROR".into() } else { e.code.clone() });
            }
        }
    });
    Ok(id)
}

/// 便于路由层直接返回：{ jobId, running: true }。
pub fn run_job_result<F, Fut>(kind: &str, if_busy: IfBusy, work: F) -> Result<Value, SgError>
where
    F: FnOnce(JobHandle) -> Fut + Send + 'static,
    Fut: Future<Output = Result<Option<String>, SgError>> + Send + 'static,
{
    let id = run_job(kind, if_busy, work)?;
    Ok(json!({ "jobId": id, "running": true }))
}

pub fn get_job(id: &str) -> Option<Value> {
    let m = manager().lock().unwrap();
    let (_, slot) = m.jobs.iter().find(|(jid, _)| jid == id)?;
    let j = slot.inner.lock().unwrap();
    Some(public_job(&j))
}

/// 取消正在运行的任务：返回 {jobId, cancelling:true} 或 {jobId, alreadyDone}。
pub fn cancel_job(id: &str) -> Result<Value, SgError> {
    let m = manager().lock().unwrap();
    let Some(active_id) = m.active.clone() else {
        return Err(SgError::new("NO_JOB", "当前没有正在运行的任务。"));
    };
    let Some((_, slot)) = m.jobs.iter().find(|(jid, _)| *jid == active_id) else {
        return Err(SgError::new("NO_JOB", "当前没有正在运行的任务。"));
    };
    let done = slot.inner.lock().map(|j| j.done).unwrap_or(true);
    if done {
        return Err(SgError::new("NO_JOB", "当前没有正在运行的任务。"));
    }
    let wanted = id.trim();
    if !wanted.is_empty() && wanted != active_id {
        let Some((_, other)) = m.jobs.iter().find(|(jid, _)| jid == wanted) else {
            return Err(SgError::new("NO_JOB", "任务不存在或已过期。"));
        };
        let od = other.inner.lock().unwrap();
        return Ok(json!({ "jobId": wanted, "alreadyDone": od.done }));
    }
    let mut j = slot.inner.lock().unwrap();
    if j.cancelled {
        return Ok(json!({ "jobId": j.id, "cancelling": true }));
    }
    j.cancelled = true;
    j.message = "正在取消任务…".into();
    let _ = slot.cancel_tx.send(true);
    Ok(json!({ "jobId": j.id, "cancelling": true }))
}

pub fn is_job_active() -> bool {
    let m = manager().lock().unwrap();
    let Some(active_id) = m.active.clone() else {
        return false;
    };
    m.jobs
        .iter()
        .find(|(jid, _)| *jid == active_id)
        .map(|(_, slot)| !slot.inner.lock().map(|g| g.done).unwrap_or(true))
        .unwrap_or(false)
}
