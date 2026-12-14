//! 本地资料层。只在资料线程打开，一个浏览器资料目录使用一个 Store。
//! 所有用户操作逐次绑定 workspace 和 environment，禁止使用当前焦点补全缺失的归属。
#![forbid(unsafe_code)]

mod backup;
mod capture;
pub mod downloads;
mod history;
mod import;
mod local_files;
mod local_path;
mod local_secrets;
mod model;
mod research;
mod screenshot;
mod store;

pub use backup::{ArchivePreview, ArchiveRelation, BackupInfo, BackupPassword};
pub use capture::{Capture, Link};
pub use history::{HISTORY_PAGE, HistoryItem, HistoryReview, HistoryRule, history_host};
pub use import::{
    ArcEntry, ImportBatch, ImportFormat, ImportIssue, ImportIssueKind, ImportPlan, ImportResult,
    ImportReview, InventoryItem, LegacyCommand, LegacyFileCheck, LegacyGroup, LegacyLayout,
    LegacyLink, LegacyPart, LegacyTab, LegacyWorkspace, PartStatus,
};
pub use local_files::{LOCAL_PAGE, LocalList, LocalPreview, LocalRecord};
pub use local_path::{check as check_local, read_handle as open_local, write_local_new};

/// Keep a local directory and its existing ancestors stable during a file
/// operation. Bind the returned guard until the final verification completes.
pub fn hold_local_directory(path: &std::path::Path) -> Result<impl Send + use<>> {
    local_path::pin_directory(path)
}

pub use local_secrets::LocalSecrets;
pub use model::{Error, Kind, Record, Result, Scope, Search, safe_link};
pub use research::{
    Citation, CitationState, CopyInfo, DeletionPreview, Delta, Passage, Reference, SharePreview,
};
pub use screenshot::ScreenshotInfo;
pub use store::{Cleanup, Store, Totals};
