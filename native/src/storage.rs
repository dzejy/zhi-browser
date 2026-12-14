//! A bounded FIFO with one SQLite owner. Replies carry their original scope.
use crate::model::{Browser, Fallible, Id};
use std::{
    path::Path,
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};
use zhi_data::{ImportPlan, ImportResult, Kind, Record, Scope, Store};

pub const FLUSH_OP: u64 = 1 << 63;
pub enum Update {
    NotesSaved(usize),
    Attachment(Vec<u8>),
    Superseded,
    Suggest {
        token: Id,
        target: zhi_intelligence::Target,
        rows: Fallible<Vec<Record>>,
    },
    Study(Box<crate::library::Report>),
    Lab(serde_json::Value),
    Site(serde_json::Value),
    Transfer(serde_json::Value),
    Persisted(u64),
    Committed {
        operation: u64,
        record: Record,
    },
    Rows {
        scope: Scope,
        kind: Option<Kind>,
        token: u64,
        records: Vec<Record>,
    },
    Removed(Scope, u64),
    Cleared(Scope, usize),
    Preview(Scope, Arc<ImportPlan>),
    Imported(Scope, ImportResult),
    Completed(String),
    Undone(Scope, Vec<u64>),
    Pruned(Scope, Vec<u64>),
    SkippedHistory,
}
pub type Reply = Fallible<Update>;
pub struct Response {
    pub window: Id,
    pub op: u64,
    pub result: Reply,
}
type Work = Box<dyn FnOnce(&mut Store) -> Reply + Send + 'static>;
struct Job {
    window: Id,
    op: u64,
    run: Work,
}
pub struct Storage {
    jobs: Option<SyncSender<Job>>,
    results: Receiver<Response>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Storage {
    pub fn open(dir: &Path) -> Fallible<(Self, Browser)> {
        let mut store = Store::open(dir).map_err(|e| format!("资料暂时无法打开，原件保留。{e}"))?;
        let b = match store.load_state().map_err(|e| e.to_string())? {
            Some(s) => Browser::parse(&s)?,
            None => Browser::default(),
        };
        let (tx, rx) = mpsc::sync_channel::<Job>(192);
        let (out, results) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("zhi-library".into())
            .spawn(move || {
                while let Ok(Job { window, op, run }) = rx.recv() {
                    let result = run(&mut store);
                    if out.send(Response { window, op, result }).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| "无法创建本地资料线程")?;
        Ok((
            Self {
                jobs: Some(tx),
                results,
                worker: Some(worker),
            },
            b,
        ))
    }
    pub fn run(
        &self,
        window: Id,
        op: u64,
        run: impl FnOnce(&mut Store) -> Reply + Send + 'static,
    ) -> Fallible {
        self.jobs
            .as_ref()
            .ok_or("资料库正在关闭")?
            .try_send(Job {
                window,
                op,
                run: Box::new(run),
            })
            .map_err(|_| "资料库繁忙，变更仍在本窗口，请稍后重试".into())
    }
    pub fn persist(&self, revision: u64, snapshot: Browser) -> Fallible {
        self.run(0, revision | FLUSH_OP, move |store| {
            let json = serde_json::to_string(&snapshot).map_err(|_| "资料编码失败")?;
            store.save_state(&json).map_err(|e| e.to_string())?;
            Ok(Update::Persisted(revision))
        })
    }
    pub fn query(
        &self,
        window: Id,
        token: u64,
        scope: Scope,
        kind: Option<Kind>,
        q: String,
    ) -> Fallible {
        self.run(window, 0, move |db| {
            let records = db.search(scope, kind, &q, 256).map_err(|e| e.to_string())?;
            Ok(Update::Rows {
                scope,
                kind,
                token,
                records,
            })
        })
    }
    pub fn save(&self, window: Id, operation: u64, record: Record) -> Fallible {
        self.run(window, operation, move |db| {
            let record = if record.kind == Kind::History {
                let Some(r) = db.save_history(&record).map_err(|e| e.to_string())? else {
                    return Ok(Update::SkippedHistory);
                };
                r
            } else {
                db.save(&record).map_err(|e| e.to_string())?
            };
            Ok(Update::Committed { operation, record })
        })
    }
    pub fn poll(&self) -> Option<Response> {
        self.results.try_recv().ok()
    }
    /// Called once after the foreground loop and before unloading any DLL.
    pub fn finish(&mut self, last: Browser) -> Fallible {
        let (tx, rx) = mpsc::sync_channel(1);
        let job = Job {
            window: 0,
            op: 0,
            run: Box::new(move |db| {
                let result = serde_json::to_string(&last)
                    .map_err(|e| e.to_string())
                    .and_then(|s| db.save_state(&s).map_err(|e| e.to_string()));
                let _ = tx.send(result.clone());
                result.map(|_| Update::Persisted(0))
            }),
        };
        if let Some(jobs) = self.jobs.take() {
            jobs.send(job).map_err(|_| "资料库已停止，无法写入会话")?
        }
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| "资料库意外退出")?
        }
        rx.recv().map_err(|_| "无法核对最终写入")?
    }
}
impl Drop for Storage {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
