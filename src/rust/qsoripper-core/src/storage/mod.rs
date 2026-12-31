//! Storage ports, errors, and query types for engine-owned persistence.

mod activation;
mod create_once;
mod error;
mod ports;
mod query;

pub use activation::ActivationStore;
pub use create_once::{
    apply_upload_success, clear_unneeded_remote_delete, is_valid_qrz_logid, known_qrz_logid,
    lotw_upload_excluded, normalize_qrz_logid, qso_uses_qrz_logid, upload_is_eligible,
    upload_lock_stripe, upload_timestamp, CreateOnceResult, CreateOperation, CreateSyncProvider,
    UploadClaim, UploadCompletion,
};
pub use error::StorageError;
pub use ports::{EngineStorage, LogbookStore, LookupSnapshotStore};
pub use query::{
    DeletedRecordsFilter, LogbookCounts, LookupSnapshot, QsoHistoryPage, QsoListQuery,
    QsoSortOrder, SyncMetadata,
};
