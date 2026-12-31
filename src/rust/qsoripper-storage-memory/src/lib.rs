//! In-memory storage adapter for `QsoRipper` engine services.

mod activation;

use qsoripper_core::application::logbook::is_pending_sync_status;
use qsoripper_core::domain::import::ImportKey;
use qsoripper_core::domain::lookup::normalize_callsign;
use qsoripper_core::proto::qsoripper::domain::{QsoRecord, SyncStatus};
use qsoripper_core::storage::{
    CreateOnceResult, CreateOperation, CreateSyncProvider, DeletedRecordsFilter, EngineStorage,
    LogbookCounts, LogbookStore, LookupSnapshot, LookupSnapshotStore, QsoHistoryPage, QsoListQuery,
    QsoSortOrder, StorageError, SyncMetadata, UploadClaim, UploadCompletion,
};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tokio::sync::RwLock;

/// In-memory storage implementation used for tests and backend-swapping validation.
pub struct MemoryStorage {
    state: RwLock<MemoryState>,
    upload_locks: [Arc<tokio::sync::Mutex<()>>; 64],
}

impl Default for MemoryStorage {
    fn default() -> Self {
        Self {
            state: RwLock::new(MemoryState::default()),
            upload_locks: std::array::from_fn(|_| Arc::new(tokio::sync::Mutex::new(()))),
        }
    }
}

#[derive(Debug)]
struct MemoryState {
    logbook_id: String,
    activations: activation::Sessions,
    create_operations: BTreeMap<String, CreateOperation>,
    create_operations_by_local_id: BTreeMap<String, Vec<String>>,
    upload_claims: BTreeMap<(String, CreateSyncProvider), UploadClaim>,
    upload_reconciliations: Vec<UploadReconciliationAudit>,
    qrz_delete_attempts: BTreeMap<String, String>,
    qsos: BTreeMap<String, QsoRecord>,
    import_keys: BTreeMap<ImportKey, BTreeSet<String>>,
    qrz_logid_owners: BTreeMap<String, BTreeSet<String>>,
    sync_metadata: SyncMetadata,
    lookup_snapshots: BTreeMap<String, LookupSnapshot>,
}

#[derive(Debug)]
struct UploadReconciliationAudit {
    local_id: String,
    _revision: String,
    _provider: CreateSyncProvider,
    _action: i32,
    _resolved_at: prost_types::Timestamp,
    qrz_logid: Option<String>,
}

impl Default for MemoryState {
    fn default() -> Self {
        Self {
            logbook_id: qsoripper_core::domain::qso::new_local_id(),
            activations: activation::Sessions::default(),
            create_operations: BTreeMap::new(),
            create_operations_by_local_id: BTreeMap::new(),
            upload_claims: BTreeMap::new(),
            upload_reconciliations: Vec::new(),
            qrz_delete_attempts: BTreeMap::new(),
            qsos: BTreeMap::new(),
            import_keys: BTreeMap::new(),
            qrz_logid_owners: BTreeMap::new(),
            sync_metadata: SyncMetadata::default(),
            lookup_snapshots: BTreeMap::new(),
        }
    }
}

impl MemoryState {
    fn apply_claim_result(
        &mut self,
        claim: &UploadClaim,
        completion: &UploadCompletion,
    ) -> Result<(), StorageError> {
        if let UploadCompletion::Succeeded { qrz_logid } = completion {
            if claim.provider == CreateSyncProvider::Qrz {
                if let Some(logid) = qrz_logid.as_deref().filter(|id| !id.trim().is_empty()) {
                    if self
                        .qrz_logid_owners
                        .get(qsoripper_core::storage::normalize_qrz_logid(logid))
                        .is_some_and(|owners| {
                            owners
                                .iter()
                                .any(|owner| owner != &claim.attempted_qso.local_id)
                        })
                    {
                        return Err(StorageError::duplicate("QRZ logbook ID", logid));
                    }
                }
            }
            let mut current = self
                .qsos
                .get(&claim.attempted_qso.local_id)
                .cloned()
                .ok_or_else(|| StorageError::backend("Upload QSO no longer exists"))?;
            qsoripper_core::storage::apply_upload_success(
                &mut current,
                claim,
                qrz_logid.as_deref(),
            )?;
            self.put_qso(current)?;
        } else if *completion == UploadCompletion::LotwNotSent {
            if claim.provider != CreateSyncProvider::Lotw {
                return Err(StorageError::backend("Expected a LoTW upload claim"));
            }
            if let Some(mut current) = self.qsos.get(&claim.attempted_qso.local_id).cloned() {
                if qsoripper_core::storage::upload_is_eligible(&current, claim.provider) {
                    current.lotw_sync_status =
                        qsoripper_core::proto::qsoripper::domain::LotwSyncStatus::Failed.into();
                    self.put_qso(current)?;
                }
            }
        } else if *completion == UploadCompletion::NotSent
            && claim.provider == CreateSyncProvider::Qrz
        {
            let mut current = self
                .qsos
                .get(&claim.attempted_qso.local_id)
                .cloned()
                .ok_or_else(|| StorageError::backend("Upload QSO no longer exists"))?;
            if qsoripper_core::storage::clear_unneeded_remote_delete(&mut current) {
                self.put_qso(current)?;
            }
        }
        Ok(())
    }

    fn ensure_qrz_id_is_unambiguous(
        &self,
        qso: &QsoRecord,
        provider: CreateSyncProvider,
    ) -> Result<(), StorageError> {
        if provider == CreateSyncProvider::Qrz {
            if let Some(logid) = qsoripper_core::storage::known_qrz_logid(qso)? {
                if self
                    .qrz_logid_owners
                    .get(qsoripper_core::storage::normalize_qrz_logid(logid))
                    .is_some_and(|owners| owners.iter().any(|owner| owner != &qso.local_id))
                {
                    return Err(StorageError::duplicate("QRZ logbook ID", logid));
                }
            }
        }
        Ok(())
    }

    fn remove_qso(&mut self, local_id: &str) -> Option<QsoRecord> {
        let removed = self.qsos.remove(local_id)?;
        for key in ImportKey::keys(&removed) {
            if let Some(ids) = self.import_keys.get_mut(&key) {
                ids.remove(local_id);
                if ids.is_empty() {
                    self.import_keys.remove(&key);
                }
            }
        }
        for key in qrz_logid_keys(&removed) {
            if let Some(owners) = self.qrz_logid_owners.get_mut(&key) {
                owners.remove(local_id);
                if owners.is_empty() {
                    self.qrz_logid_owners.remove(&key);
                }
            }
        }
        Some(removed)
    }

    fn ensure_import_key(&self, qso: &QsoRecord) -> Result<(), StorageError> {
        if ImportKey::external(qso)
            .and_then(|key| self.import_keys.get(&key))
            .is_some_and(|ids| ids.iter().any(|id| id != &qso.local_id))
        {
            return Err(StorageError::duplicate("external identity", "reserved"));
        }
        Ok(())
    }

    fn put_qso(&mut self, mut qso: QsoRecord) -> Result<(), StorageError> {
        qsoripper_core::domain::activity::normalize(&mut qso);
        self.ensure_import_key(&qso)?;
        self.remove_qso(&qso.local_id);
        for key in ImportKey::keys(&qso) {
            self.import_keys
                .entry(key)
                .or_default()
                .insert(qso.local_id.clone());
        }
        for key in qrz_logid_keys(&qso) {
            self.qrz_logid_owners
                .entry(key)
                .or_default()
                .insert(qso.local_id.clone());
        }
        self.qsos.insert(qso.local_id.clone(), qso);
        Ok(())
    }
}

fn qrz_logid_keys(qso: &QsoRecord) -> BTreeSet<String> {
    if let Some(id) = qso
        .qrz_logid
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        return BTreeSet::from([qsoripper_core::storage::normalize_qrz_logid(id).to_string()]);
    }
    let mut keys = BTreeSet::new();
    for value in ["APP_QRZLOG_LOGID", "APP_QRZ_LOGID"]
        .iter()
        .filter_map(|key| qso.extra_fields.get(*key))
    {
        if !value.is_empty() {
            keys.insert(qsoripper_core::storage::normalize_qrz_logid(value).to_string());
        }
        if !value.trim().is_empty() {
            keys.insert(qsoripper_core::storage::normalize_qrz_logid(value.trim()).to_string());
        }
    }
    keys
}

impl MemoryStorage {
    /// Create a new empty in-memory storage backend.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl EngineStorage for MemoryStorage {
    fn logbook(&self) -> &dyn LogbookStore {
        self
    }

    fn lookup_snapshots(&self) -> &dyn LookupSnapshotStore {
        self
    }

    fn backend_name(&self) -> &'static str {
        "memory"
    }
}

#[tonic::async_trait]
impl LogbookStore for MemoryStorage {
    fn activations(&self) -> Option<&dyn qsoripper_core::storage::ActivationStore> {
        Some(self)
    }

    async fn has_unresolved_qrz_delete(&self, local_id: &str) -> Result<bool, StorageError> {
        Ok(self
            .state
            .read()
            .await
            .qrz_delete_attempts
            .contains_key(local_id))
    }

    async fn begin_qrz_delete(&self, local_id: &str) -> Result<Option<String>, StorageError> {
        let mut state = self.state.write().await;
        if state.upload_claims.keys().any(|(id, _)| id == local_id) {
            return Err(StorageError::backend(
                "Resolve the QSO upload before QRZ deletion",
            ));
        }
        let prior = state.qrz_delete_attempts.get(local_id).cloned();
        let qso = state.qsos.get(local_id).cloned();
        let Some(qso) = qso else {
            return if prior.is_some() {
                Err(StorageError::backend("QRZ deletion status is unknown"))
            } else {
                Ok(None)
            };
        };
        let logid = qsoripper_core::storage::known_qrz_logid(&qso)?;
        if qso.deleted_at.is_none() || !qso.pending_remote_delete || logid.is_none() {
            return if prior.is_some() {
                Err(StorageError::backend("QRZ deletion status is unknown"))
            } else {
                Ok(None)
            };
        }
        state.ensure_qrz_id_is_unambiguous(&qso, CreateSyncProvider::Qrz)?;
        let logid = logid.unwrap_or_default();
        if prior.as_deref().is_some_and(|previous| previous != logid) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        state
            .qrz_delete_attempts
            .insert(local_id.to_string(), logid.to_string());
        Ok(Some(logid.to_string()))
    }

    async fn complete_qrz_delete(&self, local_id: &str, logid: &str) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        if state
            .qrz_delete_attempts
            .get(local_id)
            .is_none_or(|prior| prior != logid)
        {
            return Ok(false);
        }
        let Some(mut current) = state.qsos.get(local_id).cloned() else {
            return Ok(false);
        };
        if current.deleted_at.is_none()
            || !current.pending_remote_delete
            || current.qrz_logid.as_deref() != Some(logid)
        {
            return Ok(false);
        }
        current.qrz_logid = None;
        current.pending_remote_delete = false;
        current.extra_fields.remove("APP_QRZLOG_LOGID");
        current.extra_fields.remove("APP_QRZ_LOGID");
        state.put_qso(current)?;
        state.qrz_delete_attempts.remove(local_id);
        Ok(true)
    }
    async fn try_upload_lease(
        &self,
        local_id: &str,
        provider: CreateSyncProvider,
    ) -> Result<Option<Box<dyn Send>>, StorageError> {
        let state = self.state.read().await;
        let stripe =
            qsoripper_core::storage::upload_lock_stripe(&state.logbook_id, provider, local_id);
        let lease = self.upload_locks[usize::from(stripe)]
            .clone()
            .try_lock_owned();
        Ok(lease.ok().map(|guard| Box::new(guard) as Box<dyn Send>))
    }

    async fn list_upload_claims(&self) -> Result<Vec<UploadClaim>, StorageError> {
        Ok(self
            .state
            .read()
            .await
            .upload_claims
            .values()
            .cloned()
            .collect())
    }

    async fn begin_upload_claim(
        &self,
        local_id: &str,
        provider: CreateSyncProvider,
        create_operation_id: Option<&str>,
    ) -> Result<Option<UploadClaim>, StorageError> {
        let mut state = self.state.write().await;
        if state.qrz_delete_attempts.contains_key(local_id) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        let key = (local_id.to_string(), provider);
        if let Some(existing) = state.upload_claims.get(&key).cloned() {
            let pending = create_operation_id
                .and_then(|id| state.create_operations.get(id))
                .is_some_and(|operation| match provider {
                    CreateSyncProvider::Qrz => operation.qrz_sync_state == 2,
                    CreateSyncProvider::Lotw => operation.lotw_sync_state == 2,
                });
            if create_operation_id.is_none()
                || existing.create_operation_id.as_deref() != create_operation_id
                || !pending
            {
                return Ok(None);
            }
            let Some(current) = state.qsos.get(local_id).cloned() else {
                return Ok(None);
            };
            if !qsoripper_core::storage::upload_is_eligible(&current, provider) {
                if let Some(operation) = state
                    .create_operations
                    .get_mut(create_operation_id.unwrap_or_default())
                {
                    match provider {
                        CreateSyncProvider::Qrz => operation.qrz_sync_state = 5,
                        CreateSyncProvider::Lotw => operation.lotw_sync_state = 5,
                    }
                }
                return Ok(None);
            }
            state.ensure_qrz_id_is_unambiguous(&current, provider)?;
            let mut refreshed = existing;
            refreshed.attempted_qso = current;
            state.upload_claims.insert(key, refreshed.clone());
            return Ok(Some(refreshed));
        }
        if create_operation_id.is_some() {
            return Ok(None);
        }
        if state
            .create_operations_by_local_id
            .get(local_id)
            .is_some_and(|ids| {
                ids.iter().any(|id| {
                    state.create_operations.get(id).is_none_or(|operation| {
                        matches!(
                            match provider {
                                CreateSyncProvider::Qrz => operation.qrz_sync_state,
                                CreateSyncProvider::Lotw => operation.lotw_sync_state,
                            },
                            2 | 5
                        )
                    })
                })
            })
        {
            return Ok(None);
        }
        let Some(qso) = state
            .qsos
            .get(local_id)
            .filter(|qso| qsoripper_core::storage::upload_is_eligible(qso, provider))
        else {
            return Ok(None);
        };
        state.ensure_qrz_id_is_unambiguous(qso, provider)?;
        let claim = UploadClaim {
            provider,
            revision: qsoripper_core::domain::qso::new_local_id(),
            attempted_qso: qso.clone(),
            attempted_at: qsoripper_core::storage::upload_timestamp(),
            create_operation_id: None,
        };
        state.upload_claims.insert(key, claim.clone());
        Ok(Some(claim))
    }

    async fn complete_upload_claim(
        &self,
        claim: &UploadClaim,
        completion: UploadCompletion,
        audit_action: Option<i32>,
    ) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        let key = (claim.attempted_qso.local_id.clone(), claim.provider);
        let Some(stored) = state
            .upload_claims
            .get(&key)
            .filter(|stored| stored.revision == claim.revision)
            .cloned()
        else {
            return Ok(false);
        };
        let claim = &stored;
        if state
            .qrz_delete_attempts
            .contains_key(&claim.attempted_qso.local_id)
        {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        if claim
            .create_operation_id
            .as_ref()
            .is_some_and(|id| !state.create_operations.contains_key(id))
        {
            return Err(StorageError::backend(
                "Upload create operation no longer exists",
            ));
        }
        if matches!(
            completion,
            UploadCompletion::NotSent | UploadCompletion::LotwNotSent
        ) && audit_action.is_none()
        {
            if let Some(operation_id) = &claim.create_operation_id {
                let pending = state
                    .create_operations
                    .get(operation_id)
                    .is_some_and(|operation| match claim.provider {
                        CreateSyncProvider::Qrz => operation.qrz_sync_state == 2,
                        CreateSyncProvider::Lotw => operation.lotw_sync_state == 2,
                    });
                if !pending {
                    return Ok(false);
                }
            }
        }
        if audit_action.is_some() && completion == UploadCompletion::Unknown {
            return Err(StorageError::backend(
                "An unknown upload cannot be reconciled without a decision",
            ));
        }
        state.apply_claim_result(claim, &completion)?;
        let sync_state = match &completion {
            UploadCompletion::Succeeded { .. } => 3,
            UploadCompletion::NotSent | UploadCompletion::LotwNotSent => 4,
            UploadCompletion::Unknown => 5,
        };
        if let Some(operation_id) = &claim.create_operation_id {
            let operation = state
                .create_operations
                .get_mut(operation_id)
                .ok_or_else(|| StorageError::backend("Upload create operation no longer exists"))?;
            match claim.provider {
                CreateSyncProvider::Qrz => operation.qrz_sync_state = sync_state,
                CreateSyncProvider::Lotw => operation.lotw_sync_state = sync_state,
            }
        }
        if let Some(action) = audit_action {
            let qrz_logid = match &completion {
                UploadCompletion::Succeeded { qrz_logid } => qrz_logid.clone(),
                _ => None,
            };
            state
                .upload_reconciliations
                .push(UploadReconciliationAudit {
                    local_id: claim.attempted_qso.local_id.clone(),
                    _revision: claim.revision.clone(),
                    _provider: claim.provider,
                    _action: action,
                    _resolved_at: qsoripper_core::storage::upload_timestamp(),
                    qrz_logid,
                });
        }
        if completion != UploadCompletion::Unknown {
            state.upload_claims.remove(&key);
        }
        Ok(true)
    }

    async fn logbook_identity(&self) -> Result<String, StorageError> {
        Ok(self.state.read().await.logbook_id.clone())
    }

    async fn get_create_operation(
        &self,
        operation_id: &str,
    ) -> Result<Option<CreateOperation>, StorageError> {
        Ok(self
            .state
            .read()
            .await
            .create_operations
            .get(operation_id)
            .cloned())
    }

    async fn has_unresolved_create_sync(
        &self,
        local_id: &str,
        provider: CreateSyncProvider,
    ) -> Result<bool, StorageError> {
        let state = self.state.read().await;
        Ok(state
            .create_operations_by_local_id
            .get(local_id)
            .is_some_and(|ids| {
                ids.iter().any(|id| {
                    state.create_operations.get(id).is_none_or(|operation| {
                        matches!(
                            match provider {
                                CreateSyncProvider::Qrz => operation.qrz_sync_state,
                                CreateSyncProvider::Lotw => operation.lotw_sync_state,
                            },
                            2 | 5
                        )
                    })
                })
            }))
    }

    async fn create_qso_once(
        &self,
        expected_logbook_id: &str,
        operation: &CreateOperation,
        qso: &QsoRecord,
    ) -> Result<CreateOnceResult, StorageError> {
        if operation.local_id.is_empty() || operation.local_id != qso.local_id {
            return Err(StorageError::backend(
                "create operation QSO ID does not match",
            ));
        }
        let mut state = self.state.write().await;
        if state.logbook_id != expected_logbook_id {
            return Ok(CreateOnceResult::WrongLogbook);
        }
        if let Some(existing) = state.create_operations.get(&operation.operation_id) {
            return Ok(if existing.request_digest == operation.request_digest {
                CreateOnceResult::Replayed(existing.clone())
            } else {
                CreateOnceResult::DifferentRequest
            });
        }
        if state.qsos.contains_key(&qso.local_id) {
            return Err(StorageError::duplicate("qso", &qso.local_id));
        }
        state.put_qso(qso.clone())?;
        for (provider, sync_state) in [
            (CreateSyncProvider::Qrz, operation.qrz_sync_state),
            (CreateSyncProvider::Lotw, operation.lotw_sync_state),
        ] {
            if sync_state == 2 {
                state.upload_claims.insert(
                    (qso.local_id.clone(), provider),
                    UploadClaim {
                        provider,
                        revision: operation.operation_id.clone(),
                        attempted_qso: qso.clone(),
                        attempted_at: qsoripper_core::storage::upload_timestamp(),
                        create_operation_id: Some(operation.operation_id.clone()),
                    },
                );
            }
        }
        let mut stored = operation.clone();
        stored.qrz_logid = None;
        state
            .create_operations
            .insert(operation.operation_id.clone(), stored.clone());
        state
            .create_operations_by_local_id
            .entry(stored.local_id.clone())
            .or_default()
            .push(stored.operation_id.clone());
        Ok(CreateOnceResult::Inserted(stored))
    }

    async fn reject_qso_once(
        &self,
        expected_logbook_id: &str,
        operation: &CreateOperation,
    ) -> Result<CreateOnceResult, StorageError> {
        let mut state = self.state.write().await;
        if state.logbook_id != expected_logbook_id {
            return Ok(CreateOnceResult::WrongLogbook);
        }
        if let Some(existing) = state.create_operations.get(&operation.operation_id) {
            return Ok(if existing.request_digest == operation.request_digest {
                CreateOnceResult::Replayed(existing.clone())
            } else {
                CreateOnceResult::DifferentRequest
            });
        }
        let mut rejected = operation.clone();
        rejected.local_id.clear();
        rejected.qrz_sync_state = 0;
        rejected.lotw_sync_state = 0;
        rejected.qrz_logid = None;
        state
            .create_operations
            .insert(rejected.operation_id.clone(), rejected.clone());
        state
            .create_operations_by_local_id
            .entry(rejected.local_id.clone())
            .or_default()
            .push(rejected.operation_id.clone());
        Ok(CreateOnceResult::Inserted(rejected))
    }

    async fn complete_create_operation(
        &self,
        operation: &CreateOperation,
    ) -> Result<(), StorageError> {
        let mut state = self.state.write().await;
        let Some(existing) = state.create_operations.get_mut(&operation.operation_id) else {
            return Err(StorageError::backend("create operation not found"));
        };
        if existing.local_id != operation.local_id
            || existing.request_digest != operation.request_digest
        {
            return Err(StorageError::backend("create operation does not match"));
        }
        *existing = operation.clone();
        existing.qrz_logid = None;
        Ok(())
    }
    fn supports_atomic_qso_compare_and_swap(&self) -> bool {
        true
    }

    async fn insert_qso(&self, qso: &QsoRecord) -> Result<(), StorageError> {
        let mut state = self.state.write().await;
        if state.qsos.contains_key(&qso.local_id) {
            return Err(StorageError::duplicate("qso", &qso.local_id));
        }

        state.put_qso(qso.clone())?;
        Ok(())
    }

    async fn update_qso(&self, qso: &QsoRecord) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        if state.qrz_delete_attempts.contains_key(&qso.local_id) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        let Some(current) = state.qsos.get(&qso.local_id) else {
            return Ok(false);
        };
        if current.deleted_at.is_some() && qso.deleted_at.is_none() {
            return Err(StorageError::backend("Restore the QSO before editing it"));
        }

        state.put_qso(qso.clone())?;
        Ok(true)
    }

    async fn update_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
    ) -> Result<bool, StorageError> {
        if expected.local_id != replacement.local_id {
            return Ok(false);
        }

        let mut state = self.state.write().await;
        if state.qrz_delete_attempts.contains_key(&expected.local_id) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        let Some(current) = state.qsos.get(&expected.local_id) else {
            return Ok(false);
        };
        if !qsoripper_core::domain::qso::qso_semantically_equal(current, expected) {
            return Ok(false);
        }

        state.put_qso(replacement.clone())?;
        Ok(true)
    }

    async fn update_qso_if_unchanged_and_no_qrz_claim(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
    ) -> Result<bool, StorageError> {
        if expected.local_id != replacement.local_id {
            return Ok(false);
        }
        let mut state = self.state.write().await;
        if state.qrz_delete_attempts.contains_key(&expected.local_id) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        if state
            .upload_claims
            .contains_key(&(expected.local_id.clone(), CreateSyncProvider::Qrz))
        {
            return Ok(false);
        }
        let Some(current) = state.qsos.get(&expected.local_id) else {
            return Ok(false);
        };
        if !qsoripper_core::domain::qso::qso_semantically_equal(current, expected) {
            return Ok(false);
        }
        state.ensure_qrz_id_is_unambiguous(replacement, CreateSyncProvider::Qrz)?;
        state.put_qso(replacement.clone())?;
        Ok(true)
    }

    async fn repair_qrz_group_if_unchanged(
        &self,
        expected: &[QsoRecord],
        keeper: &QsoRecord,
    ) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        let mut ids = BTreeSet::new();
        for snapshot in expected {
            if snapshot.local_id.is_empty() || !ids.insert(snapshot.local_id.as_str()) {
                return Ok(false);
            }
            if state.qrz_delete_attempts.contains_key(&snapshot.local_id)
                || state
                    .upload_claims
                    .keys()
                    .any(|(id, _)| id == &snapshot.local_id)
            {
                return Ok(false);
            }
            let Some(current) = state.qsos.get(&snapshot.local_id) else {
                return Ok(false);
            };
            if !qsoripper_core::domain::qso::qso_semantically_equal(current, snapshot) {
                return Ok(false);
            }
        }
        if !ids.contains(keeper.local_id.as_str()) {
            return Ok(false);
        }
        state.ensure_import_key(keeper)?;
        for id in ids {
            if id != keeper.local_id.as_str() {
                for audit in &mut state.upload_reconciliations {
                    if audit.local_id == id {
                        audit.qrz_logid = None;
                    }
                }
                state.remove_qso(id);
            }
        }
        state.put_qso(keeper.clone())?;
        Ok(true)
    }

    async fn update_qrz_sync_metadata(
        &self,
        local_id: &str,
        expected_updated_at: Option<&prost_types::Timestamp>,
        qrz_logid: &str,
    ) -> Result<Option<QsoRecord>, StorageError> {
        let mut state = self.state.write().await;
        if state.qrz_delete_attempts.contains_key(local_id) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        let Some(mut record) = state.qsos.get(local_id).cloned() else {
            return Ok(None);
        };

        let unchanged_since_upload_started = record.updated_at.as_ref() == expected_updated_at;
        record.qrz_logid = Some(qrz_logid.to_string());
        if record.deleted_at.is_some() {
            record.pending_remote_delete = true;
            if record.sync_status != SyncStatus::Conflict as i32 {
                record.sync_status = SyncStatus::Modified as i32;
            }
            state.put_qso(record.clone())?;
            return Ok(Some(record));
        }
        record.sync_status = if unchanged_since_upload_started {
            SyncStatus::Synced as i32
        } else if record.sync_status == SyncStatus::Conflict as i32 {
            record.sync_status
        } else {
            SyncStatus::Modified as i32
        };

        state.put_qso(record.clone())?;
        Ok(Some(record))
    }

    async fn delete_qso(&self, local_id: &str) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        if state.qrz_delete_attempts.contains_key(local_id) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        if state.upload_claims.keys().any(|(id, _)| id == local_id) {
            return Err(StorageError::backend(
                "Resolve the QSO upload before removing it",
            ));
        }
        for audit in &mut state.upload_reconciliations {
            if audit.local_id == local_id {
                audit.qrz_logid = None;
            }
        }
        Ok(state.remove_qso(local_id).is_some())
    }

    async fn soft_delete_qso(
        &self,
        local_id: &str,
        deleted_at_ms: i64,
        pending_remote_delete: bool,
    ) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        if state.qrz_delete_attempts.contains_key(local_id) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        let Some(record) = state.qsos.get_mut(local_id) else {
            return Ok(false);
        };
        record.deleted_at = Some(millis_to_timestamp(deleted_at_ms));
        record.pending_remote_delete = pending_remote_delete;
        Ok(true)
    }

    async fn soft_delete_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
        replacement: &QsoRecord,
        delete_from_qrz: bool,
    ) -> Result<Option<QsoRecord>, StorageError> {
        if expected.local_id != replacement.local_id || replacement.deleted_at.is_none() {
            return Ok(None);
        }
        let mut state = self.state.write().await;
        if state.qrz_delete_attempts.contains_key(&expected.local_id) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        let Some(current) = state.qsos.get(&expected.local_id) else {
            return Ok(None);
        };
        if !qsoripper_core::domain::qso::qso_semantically_equal(current, expected) {
            return Ok(None);
        }
        let mut updated = replacement.clone();
        updated.pending_remote_delete |= current.pending_remote_delete;
        if delete_from_qrz
            && (current
                .qrz_logid
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
                || state
                    .upload_claims
                    .contains_key(&(expected.local_id.clone(), CreateSyncProvider::Qrz)))
        {
            updated.pending_remote_delete = true;
        }
        state.put_qso(updated.clone())?;
        Ok(Some(updated))
    }

    async fn restore_qso(&self, local_id: &str) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        if state.qrz_delete_attempts.contains_key(local_id) {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }
        let Some(record) = state.qsos.get_mut(local_id) else {
            return Ok(false);
        };
        record.deleted_at = None;
        record.pending_remote_delete = false;
        Ok(true)
    }

    async fn get_qso(&self, local_id: &str) -> Result<Option<QsoRecord>, StorageError> {
        let state = self.state.read().await;
        Ok(state.qsos.get(local_id).cloned())
    }

    async fn find_import_key(&self, key: &ImportKey) -> Result<Vec<QsoRecord>, StorageError> {
        let state = self.state.read().await;
        Ok(state
            .import_keys
            .get(key)
            .into_iter()
            .flatten()
            .take(2)
            .filter_map(|id| state.qsos.get(id).cloned())
            .collect())
    }

    async fn list_qsos(&self, query: &QsoListQuery) -> Result<Vec<QsoRecord>, StorageError> {
        let state = self.state.read().await;
        let mut records = state
            .qsos
            .values()
            .filter(|record| matches_query(record, query))
            .cloned()
            .collect::<Vec<_>>();

        match query.sort {
            QsoSortOrder::NewestFirst => {
                records.sort_by_key(|record| {
                    (
                        Reverse(timestamp_to_millis(record.utc_timestamp.as_ref())),
                        Reverse(record.local_id.clone()),
                    )
                });
            }
            QsoSortOrder::OldestFirst => {
                records.sort_by_key(|record| {
                    (
                        timestamp_to_millis(record.utc_timestamp.as_ref()),
                        record.local_id.clone(),
                    )
                });
            }
        }

        let offset = usize::try_from(query.offset)
            .map_err(|_| StorageError::backend("offset does not fit in usize"))?;
        let limit = query
            .limit
            .map(|value| {
                usize::try_from(value)
                    .map_err(|_| StorageError::backend("limit does not fit in usize"))
            })
            .transpose()?;

        let sliced = records.into_iter().skip(offset);
        let result = if let Some(limit) = limit {
            sliced.take(limit).collect()
        } else {
            sliced.collect()
        };

        Ok(result)
    }

    async fn list_qso_history(
        &self,
        worked_callsign: &str,
        limit: u32,
    ) -> Result<QsoHistoryPage, StorageError> {
        let normalized = normalize_callsign(worked_callsign);
        if normalized.is_empty() {
            return Ok(QsoHistoryPage::default());
        }

        let state = self.state.read().await;
        let mut matching = state
            .qsos
            .values()
            .filter(|record| {
                record.deleted_at.is_none()
                    && record.worked_callsign.eq_ignore_ascii_case(&normalized)
            })
            .cloned()
            .collect::<Vec<_>>();

        let total = u32::try_from(matching.len())
            .map_err(|_| StorageError::backend("history total exceeds u32"))?;

        if limit == 0 {
            return Ok(QsoHistoryPage {
                entries: Vec::new(),
                total,
            });
        }

        matching.sort_by_key(|record| {
            (
                Reverse(timestamp_to_millis(record.utc_timestamp.as_ref())),
                Reverse(record.local_id.clone()),
            )
        });

        let take = usize::try_from(limit)
            .map_err(|_| StorageError::backend("limit does not fit in usize"))?;
        matching.truncate(take);

        Ok(QsoHistoryPage {
            entries: matching,
            total,
        })
    }

    async fn qso_counts(&self) -> Result<LogbookCounts, StorageError> {
        let state = self.state.read().await;
        let active_iter = state
            .qsos
            .values()
            .filter(|record| record.deleted_at.is_none());
        let local_qso_count = active_iter.clone().count();
        let pending_upload_count = active_iter
            .filter(|record| is_pending_sync_status(record.sync_status))
            .count();

        Ok(LogbookCounts {
            local_qso_count: u32::try_from(local_qso_count)
                .map_err(|_| StorageError::backend("local_qso_count exceeds u32"))?,
            pending_upload_count: u32::try_from(pending_upload_count)
                .map_err(|_| StorageError::backend("pending_upload_count exceeds u32"))?,
        })
    }

    async fn get_sync_metadata(&self) -> Result<SyncMetadata, StorageError> {
        let state = self.state.read().await;
        Ok(state.sync_metadata.clone())
    }

    async fn upsert_sync_metadata(&self, metadata: &SyncMetadata) -> Result<(), StorageError> {
        let mut state = self.state.write().await;
        state.sync_metadata = metadata.clone();
        Ok(())
    }

    async fn update_provider_metadata(
        &self,
        provider: CreateSyncProvider,
        metadata: &SyncMetadata,
    ) -> Result<(), StorageError> {
        let mut state = self.state.write().await;
        let current = &mut state.sync_metadata;
        match provider {
            CreateSyncProvider::Qrz => {
                current.qrz_qso_count = metadata.qrz_qso_count;
                current.last_sync = metadata.last_sync;
                current
                    .qrz_logbook_owner
                    .clone_from(&metadata.qrz_logbook_owner);
            }
            CreateSyncProvider::Lotw => {
                current.lotw_last_sync = metadata.lotw_last_sync;
                current.lotw_last_qsl.clone_from(&metadata.lotw_last_qsl);
            }
        }
        Ok(())
    }

    async fn purge_deleted_qsos(
        &self,
        local_ids: &[String],
        older_than_ms: Option<i64>,
    ) -> Result<u32, StorageError> {
        let mut state = self.state.write().await;
        let ids_to_purge: Vec<String> = state
            .qsos
            .iter()
            .filter(|(_, record)| record.deleted_at.is_some())
            .filter(|(id, _)| local_ids.is_empty() || local_ids.contains(id))
            .filter(|(_, record)| {
                older_than_ms
                    .is_none_or(|cutoff| timestamp_to_millis(record.deleted_at.as_ref()) <= cutoff)
            })
            .map(|(id, _)| id.clone())
            .collect();

        if ids_to_purge.iter().any(|id| {
            state
                .upload_claims
                .keys()
                .any(|(claimed_id, _)| claimed_id == id)
        }) {
            return Err(StorageError::backend(
                "Resolve the QSO upload before removing it",
            ));
        }
        if ids_to_purge
            .iter()
            .any(|id| state.qrz_delete_attempts.contains_key(id))
        {
            return Err(StorageError::backend("QRZ deletion status is unknown"));
        }

        for audit in &mut state.upload_reconciliations {
            if ids_to_purge.contains(&audit.local_id) {
                audit.qrz_logid = None;
            }
        }

        let count = u32::try_from(ids_to_purge.len()).unwrap_or(u32::MAX);
        for id in &ids_to_purge {
            state.remove_qso(id);
        }
        Ok(count)
    }

    async fn purge_deleted_qso_if_unchanged(
        &self,
        expected: &QsoRecord,
    ) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        let Some(current) = state.qsos.get(&expected.local_id) else {
            return Ok(false);
        };
        if current.deleted_at.is_none()
            || !qsoripper_core::domain::qso::qso_semantically_equal(current, expected)
        {
            return Ok(false);
        }
        if state.qrz_delete_attempts.contains_key(&expected.local_id)
            || state
                .upload_claims
                .keys()
                .any(|(id, _)| id == &expected.local_id)
        {
            return Err(StorageError::backend(
                "Resolve the QSO synchronization before removing it",
            ));
        }
        for audit in &mut state.upload_reconciliations {
            if audit.local_id == expected.local_id {
                audit.qrz_logid = None;
            }
        }
        Ok(state.remove_qso(&expected.local_id).is_some())
    }
}

#[tonic::async_trait]
impl LookupSnapshotStore for MemoryStorage {
    async fn get_lookup_snapshot(
        &self,
        callsign: &str,
    ) -> Result<Option<LookupSnapshot>, StorageError> {
        let state = self.state.read().await;
        Ok(state
            .lookup_snapshots
            .get(&normalize_callsign(callsign))
            .cloned())
    }

    async fn upsert_lookup_snapshot(&self, snapshot: &LookupSnapshot) -> Result<(), StorageError> {
        let mut state = self.state.write().await;
        let key = normalize_callsign(&snapshot.callsign);
        let mut stored_snapshot = snapshot.clone();
        stored_snapshot.callsign.clone_from(&key);
        state.lookup_snapshots.insert(key, stored_snapshot);
        Ok(())
    }

    async fn delete_lookup_snapshot(&self, callsign: &str) -> Result<bool, StorageError> {
        let mut state = self.state.write().await;
        Ok(state
            .lookup_snapshots
            .remove(&normalize_callsign(callsign))
            .is_some())
    }
}

fn matches_query(record: &QsoRecord, query: &QsoListQuery) -> bool {
    match query.deleted_filter {
        DeletedRecordsFilter::ActiveOnly => {
            if record.deleted_at.is_some() {
                return false;
            }
        }
        DeletedRecordsFilter::DeletedOnly => {
            if record.deleted_at.is_none() {
                return false;
            }
        }
        DeletedRecordsFilter::All => {}
    }

    if let Some(after) = query.after.as_ref() {
        if timestamp_to_millis(record.utc_timestamp.as_ref()) < timestamp_to_millis(Some(after)) {
            return false;
        }
    }

    if let Some(before) = query.before.as_ref() {
        if timestamp_to_millis(record.utc_timestamp.as_ref()) > timestamp_to_millis(Some(before)) {
            return false;
        }
    }

    if let Some(filter) = query.callsign_filter.as_deref() {
        let normalized_filter = filter.trim().to_ascii_uppercase();
        if !normalized_filter.is_empty()
            && !record
                .station_callsign
                .to_ascii_uppercase()
                .contains(&normalized_filter)
            && !record
                .worked_callsign
                .to_ascii_uppercase()
                .contains(&normalized_filter)
        {
            return false;
        }
    }

    if let Some(band) = query.band_filter {
        if record.band != band as i32 {
            return false;
        }
    }

    if let Some(mode) = query.mode_filter {
        if record.mode != mode as i32 {
            return false;
        }
    }

    if query.activation_session_id.is_some()
        && record.activation_session_id != query.activation_session_id
    {
        return false;
    }
    if let Some(contest_id) = query.contest_id.as_deref() {
        if record.contest_id.as_deref() != Some(contest_id) {
            return false;
        }
    }

    true
}

fn timestamp_to_millis(timestamp: Option<&prost_types::Timestamp>) -> i64 {
    timestamp.map_or(0, |value| {
        value
            .seconds
            .saturating_mul(1_000)
            .saturating_add(i64::from(value.nanos) / 1_000_000)
    })
}

fn millis_to_timestamp(millis: i64) -> prost_types::Timestamp {
    let seconds = millis.div_euclid(1_000);
    let nanos = i32::try_from(millis.rem_euclid(1_000))
        .unwrap_or(0)
        .saturating_mul(1_000_000);
    prost_types::Timestamp { seconds, nanos }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use super::MemoryStorage;
    use prost_types::Timestamp;
    use qsoripper_core::application::logbook::LogbookEngine;
    use qsoripper_core::domain::qso::QsoRecordBuilder;
    use qsoripper_core::proto::qsoripper::domain::{
        Band, LookupResult, LookupState, Mode, QsoRecord, RstReport, StationProfile, SyncStatus,
    };
    use qsoripper_core::storage::{
        DeletedRecordsFilter, EngineStorage, LogbookStore, LookupSnapshot, LookupSnapshotStore,
        QsoListQuery, QsoSortOrder,
    };
    use std::sync::Arc;

    #[tokio::test]
    async fn rejection_and_create_share_the_same_operation_lock() {
        use qsoripper_core::storage::{CreateOnceResult, CreateOperation};
        let storage = MemoryStorage::new();
        let store = storage.logbook();
        let identity = store.logbook_identity().await.unwrap();
        for rejected_first in [true, false] {
            let id = if rejected_first { "rejected" } else { "saved" };
            let mut qso = QsoRecordBuilder::new("K7TST", "K1ABC").build();
            qso.local_id = id.into();
            let operation = CreateOperation {
                operation_id: id.into(),
                request_digest: vec![1],
                local_id: id.into(),
                qrz_sync_state: 0,
                lotw_sync_state: 0,
                qrz_logid: None,
            };
            let (winner, loser) = if rejected_first {
                (
                    store.reject_qso_once(&identity, &operation).await.unwrap(),
                    store
                        .create_qso_once(&identity, &operation, &qso)
                        .await
                        .unwrap(),
                )
            } else {
                (
                    store
                        .create_qso_once(&identity, &operation, &qso)
                        .await
                        .unwrap(),
                    store.reject_qso_once(&identity, &operation).await.unwrap(),
                )
            };
            let CreateOnceResult::Inserted(winner) = winner else {
                panic!("missing winner")
            };
            assert_eq!(loser, CreateOnceResult::Replayed(winner));
            assert_eq!(store.get_qso(id).await.unwrap().is_none(), rejected_first);
            let mut changed = operation.clone();
            changed.request_digest.push(2);
            assert_eq!(
                store.reject_qso_once(&identity, &changed).await.unwrap(),
                CreateOnceResult::DifferentRequest
            );
            assert_eq!(
                store.reject_qso_once("wrong", &operation).await.unwrap(),
                CreateOnceResult::WrongLogbook
            );
        }
    }

    #[tokio::test]
    async fn competing_create_and_reject_replay_the_winner() {
        use qsoripper_core::storage::{CreateOnceResult, CreateOperation};
        use tokio::sync::{oneshot, Barrier};
        for rejected_first in [true, false] {
            let storage = Arc::new(MemoryStorage::new());
            let identity = storage.logbook().logbook_identity().await.unwrap();
            let operation = CreateOperation {
                operation_id: "racing".into(),
                request_digest: vec![1],
                local_id: "saved".into(),
                qrz_sync_state: 0,
                lotw_sync_state: 0,
                qrz_logid: None,
            };
            let mut qso = QsoRecordBuilder::new("K7TST", "K1ABC").build();
            qso.local_id = "saved".into();
            let boundary = Arc::new(Barrier::new(2));
            let (release, wait) = oneshot::channel();
            let first_storage = storage.clone();
            let first_boundary = boundary.clone();
            let first_identity = identity.clone();
            let first_operation = operation.clone();
            let first_qso = qso.clone();
            let winner = tokio::spawn(async move {
                assert!(first_storage
                    .logbook()
                    .get_create_operation("racing")
                    .await
                    .unwrap()
                    .is_none());
                first_boundary.wait().await;
                let result = if rejected_first {
                    first_storage
                        .logbook()
                        .reject_qso_once(&first_identity, &first_operation)
                        .await
                        .unwrap()
                } else {
                    first_storage
                        .logbook()
                        .create_qso_once(&first_identity, &first_operation, &first_qso)
                        .await
                        .unwrap()
                };
                release.send(()).unwrap();
                result
            });
            let loser_storage = storage.clone();
            let loser = tokio::spawn(async move {
                assert!(loser_storage
                    .logbook()
                    .get_create_operation("racing")
                    .await
                    .unwrap()
                    .is_none());
                boundary.wait().await;
                wait.await.unwrap();
                if rejected_first {
                    loser_storage
                        .logbook()
                        .create_qso_once(&identity, &operation, &qso)
                        .await
                        .unwrap()
                } else {
                    loser_storage
                        .logbook()
                        .reject_qso_once(&identity, &operation)
                        .await
                        .unwrap()
                }
            });
            let CreateOnceResult::Inserted(winner) = winner.await.unwrap() else {
                panic!("missing winner")
            };
            assert_eq!(loser.await.unwrap(), CreateOnceResult::Replayed(winner));
            assert_eq!(
                storage.logbook().get_qso("saved").await.unwrap().is_none(),
                rejected_first
            );
        }
    }

    #[tokio::test]
    #[allow(deprecated)]
    async fn client_writes_check_band_pairs_and_exact_end_time() {
        let storage = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage.clone());
        let profile = StationProfile {
            station_callsign: "W1AW".into(),
            ..Default::default()
        };
        let start = Timestamp {
            seconds: 1_767_225_599,
            nanos: 1,
        };
        let mut qso = QsoRecordBuilder::new("W1AW", "K7ABC")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(start)
            .build();
        qso.band_rx = Band::Band2m as i32;
        let invalid = [
            (
                "frequency_hz",
                QsoRecord {
                    frequency_hz: Some(7_100_000),
                    ..qso.clone()
                },
            ),
            (
                "frequency_rx_hz",
                QsoRecord {
                    frequency_rx_hz: Some(435_000_000),
                    ..qso.clone()
                },
            ),
            (
                "frequency_khz",
                QsoRecord {
                    frequency_khz: Some(7_100),
                    ..qso.clone()
                },
            ),
            (
                "frequency_rx_khz",
                QsoRecord {
                    frequency_rx_khz: Some(435_000),
                    ..qso.clone()
                },
            ),
            (
                "utc_end_timestamp",
                QsoRecord {
                    utc_end_timestamp: Some(Timestamp { nanos: 0, ..start }),
                    ..qso.clone()
                },
            ),
        ];
        for (field, draft) in invalid {
            let error = engine
                .log_qso_with_station_profile(draft, Some(&profile))
                .await
                .unwrap_err();
            assert!(error.to_string().contains(field), "{field}: {error}");
        }

        qso.prop_mode = Some("SAT".into());
        qso.band = Band::Band2m as i32;
        qso.frequency_hz = Some(145_900_001);
        qso.band_rx = Band::Band70cm as i32;
        qso.frequency_rx_hz = Some(435_100_002);
        qso.utc_end_timestamp = Some(Timestamp {
            seconds: start.seconds + 1,
            nanos: 0,
        });
        let mut legacy = engine
            .log_qso_with_station_profile(qso, Some(&profile))
            .await
            .unwrap();
        legacy.frequency_hz = Some(7_100_000);
        legacy.utc_end_timestamp = Some(Timestamp {
            seconds: start.seconds - 60,
            nanos: 0,
        });
        storage.logbook().update_qso(&legacy).await.unwrap();
        let mut edit = legacy.clone();
        edit.comment = Some("corrected".into());
        let saved = engine
            .merge_qso_update(legacy.clone(), edit.clone())
            .await
            .unwrap();
        assert_eq!(saved.utc_end_timestamp, legacy.utc_end_timestamp);
        assert_eq!(saved.frequency_hz, legacy.frequency_hz);
        edit.frequency_hz = Some(7_100_001);
        assert!(engine.update_qso(edit.clone()).await.is_err());
        edit.frequency_hz = Some(145_900_001);
        edit.utc_end_timestamp.as_mut().unwrap().seconds += 1;
        assert!(engine.merge_qso_update(saved, edit.clone()).await.is_err());
        edit.utc_end_timestamp = Some(start);
        assert!(engine.update_qso(edit).await.is_ok());
    }

    #[tokio::test]
    async fn client_writes_validate_structured_reports_without_breaking_legacy_edits() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage.clone());
        let profile = StationProfile {
            station_callsign: "W1AW".into(),
            ..Default::default()
        };
        let base = QsoRecordBuilder::new("W1AW", "K7ABC")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        for report in [
            RstReport {
                readability: Some(0),
                ..Default::default()
            },
            RstReport {
                readability: Some(6),
                ..Default::default()
            },
            RstReport {
                strength: Some(0),
                ..Default::default()
            },
            RstReport {
                strength: Some(10),
                ..Default::default()
            },
            RstReport {
                tone: Some(0),
                ..Default::default()
            },
            RstReport {
                tone: Some(10),
                ..Default::default()
            },
        ] {
            let mut qso = base.clone();
            qso.rst_sent = Some(report);
            assert!(engine
                .log_qso_with_station_profile(qso, Some(&profile))
                .await
                .is_err());
        }
        let mut valid = base.clone();
        valid.rst_sent = Some(RstReport {
            raw: "-10".into(),
            ..Default::default()
        });
        valid.rst_received = Some(RstReport {
            readability: Some(5),
            strength: Some(9),
            tone: Some(9),
            ..Default::default()
        });
        let stored = engine
            .log_qso_with_station_profile(valid, Some(&profile))
            .await
            .unwrap();
        let mut invalid_edit = stored.clone();
        invalid_edit.rst_received = Some(RstReport {
            readability: Some(9),
            ..Default::default()
        });
        assert!(engine.update_qso(invalid_edit).await.is_err());

        let mut legacy = stored;
        legacy.rst_received = Some(RstReport {
            readability: Some(9),
            ..Default::default()
        });
        storage.logbook().update_qso(&legacy).await.unwrap();
        legacy.comment = Some("corrected note".into());
        legacy.rst_received.as_mut().unwrap().strength = Some(7);
        assert!(engine.update_qso(legacy.clone()).await.is_ok());
        legacy.rst_received.as_mut().unwrap().readability = Some(10);
        assert!(engine.update_qso(legacy).await.is_err());
    }

    #[tokio::test]
    async fn memory_storage_round_trips_qsos_through_logbook_engine() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage);
        let qso = QsoRecordBuilder::new("W1AW", "K7ABC")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();

        let stored = engine.log_qso(qso).await.unwrap();
        let loaded = engine.get_qso(&stored.local_id).await.unwrap();

        assert_eq!(loaded.local_id, stored.local_id);
        assert_eq!(loaded.worked_callsign, "K7ABC");
        assert!(loaded.created_at.is_some());
        assert!(loaded.updated_at.is_some());
    }

    #[tokio::test]
    async fn memory_storage_lists_qsos_with_filters_and_sorting() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage.clone());

        let older = QsoRecordBuilder::new("W1AW", "K7OLD")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .contest("ARRL-DX")
            .build();
        let newer = QsoRecordBuilder::new("W1AW", "K7NEW")
            .band(Band::Band40m)
            .mode(Mode::Cw)
            .timestamp(Timestamp {
                seconds: 1_700_000_100,
                nanos: 0,
            })
            .build();

        let _ = engine.log_qso(older).await.unwrap();
        let _ = engine.log_qso(newer).await.unwrap();

        let records = engine
            .list_qsos(&QsoListQuery {
                callsign_filter: Some("K7".into()),
                limit: Some(1),
                sort: QsoSortOrder::NewestFirst,
                ..QsoListQuery::default()
            })
            .await
            .unwrap();

        assert_eq!(records.len(), 1);
        assert_eq!(
            records
                .first()
                .map(|record| record.worked_callsign.as_str()),
            Some("K7NEW")
        );

        let filtered = engine
            .list_qsos(&QsoListQuery {
                contest_id: Some("ARRL-DX".into()),
                ..QsoListQuery::default()
            })
            .await
            .unwrap();

        assert_eq!(filtered.len(), 1);
        assert_eq!(
            filtered
                .first()
                .map(|record| record.worked_callsign.as_str()),
            Some("K7OLD")
        );
    }

    #[tokio::test]
    async fn memory_storage_persists_lookup_snapshots() {
        let storage = MemoryStorage::new();
        let snapshot = LookupSnapshot {
            callsign: "w1aw".into(),
            result: LookupResult {
                state: LookupState::Found as i32,
                queried_callsign: "W1AW".into(),
                ..LookupResult::default()
            },
            stored_at: Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            },
            expires_at: None,
        };

        storage.upsert_lookup_snapshot(&snapshot).await.unwrap();
        let loaded = storage.get_lookup_snapshot("W1AW").await.unwrap();

        let Some(loaded) = loaded else {
            panic!("Expected persisted lookup snapshot to exist");
        };

        assert_eq!(loaded.callsign, "W1AW");
        assert_eq!(loaded.result.state, LookupState::Found as i32);
    }

    #[tokio::test]
    async fn memory_storage_soft_delete_keeps_row_with_tombstone() {
        let storage = MemoryStorage::new();
        let qso = QsoRecordBuilder::new("W1AW", "K7ABC")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        let local_id = qso.local_id.clone();
        storage.insert_qso(&qso).await.unwrap();

        assert!(storage
            .soft_delete_qso(&local_id, 1_700_000_500_000, true)
            .await
            .unwrap());

        let fetched = storage.get_qso(&local_id).await.unwrap().unwrap();
        assert!(fetched.deleted_at.is_some());
        assert!(fetched.pending_remote_delete);
    }

    #[tokio::test]
    async fn memory_storage_list_qsos_active_only_excludes_soft_deleted() {
        let storage = MemoryStorage::new();
        for callsign in ["A1A", "B2B"] {
            let qso = QsoRecordBuilder::new("W1AW", callsign)
                .band(Band::Band20m)
                .mode(Mode::Ft8)
                .timestamp(Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 0,
                })
                .build();
            storage.insert_qso(&qso).await.unwrap();
        }
        let all = storage
            .list_qsos(&QsoListQuery {
                deleted_filter: DeletedRecordsFilter::All,
                ..QsoListQuery::default()
            })
            .await
            .unwrap();
        let target = all
            .iter()
            .find(|r| r.worked_callsign == "B2B")
            .map(|r| r.local_id.clone())
            .unwrap();

        storage
            .soft_delete_qso(&target, 1_700_000_500_000, false)
            .await
            .unwrap();

        let active = storage.list_qsos(&QsoListQuery::default()).await.unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active.first().unwrap().worked_callsign, "A1A");

        let deleted_only = storage
            .list_qsos(&QsoListQuery {
                deleted_filter: DeletedRecordsFilter::DeletedOnly,
                ..QsoListQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(deleted_only.len(), 1);
        assert_eq!(deleted_only.first().unwrap().worked_callsign, "B2B");

        let all_after = storage
            .list_qsos(&QsoListQuery {
                deleted_filter: DeletedRecordsFilter::All,
                ..QsoListQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(all_after.len(), 2);
    }

    #[tokio::test]
    async fn memory_storage_qso_counts_excludes_soft_deleted() {
        let storage = MemoryStorage::new();
        for cs in ["A", "B"] {
            let qso = QsoRecordBuilder::new("W1AW", cs)
                .band(Band::Band20m)
                .mode(Mode::Ft8)
                .timestamp(Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 0,
                })
                .build();
            storage.insert_qso(&qso).await.unwrap();
        }
        let listed = storage
            .list_qsos(&QsoListQuery {
                deleted_filter: DeletedRecordsFilter::All,
                ..QsoListQuery::default()
            })
            .await
            .unwrap();
        let target = listed
            .iter()
            .find(|r| r.worked_callsign == "B")
            .map(|r| r.local_id.clone())
            .unwrap();
        storage
            .soft_delete_qso(&target, 1_700_000_500_000, false)
            .await
            .unwrap();

        let counts = storage.qso_counts().await.unwrap();
        assert_eq!(counts.local_qso_count, 1);
    }

    #[tokio::test]
    async fn memory_storage_restore_clears_tombstone() {
        let storage = MemoryStorage::new();
        let qso = QsoRecordBuilder::new("W1AW", "K7ABC")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        let local_id = qso.local_id.clone();
        storage.insert_qso(&qso).await.unwrap();
        storage
            .soft_delete_qso(&local_id, 1_700_000_500_000, true)
            .await
            .unwrap();

        assert!(storage.restore_qso(&local_id).await.unwrap());

        let fetched = storage.get_qso(&local_id).await.unwrap().unwrap();
        assert!(fetched.deleted_at.is_none());
        assert!(!fetched.pending_remote_delete);
    }

    #[tokio::test]
    async fn logbook_restore_preserves_conflict_status() {
        let storage = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage.clone());
        let mut qso = QsoRecordBuilder::new("W1AW", "K7ABC")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        qso.sync_status = SyncStatus::Conflict as i32;
        let local_id = qso.local_id.clone();
        storage.insert_qso(&qso).await.unwrap();

        engine.delete_qso(&local_id, false).await.unwrap();
        let restored = engine.restore_qso(&local_id).await.unwrap();

        assert_eq!(restored.sync_status, SyncStatus::Conflict as i32);
    }

    #[tokio::test]
    async fn memory_storage_qrz_metadata_patch_on_deleted_row_queues_remote_delete() {
        let storage = MemoryStorage::new();
        let mut qso = QsoRecordBuilder::new("W1AW", "K7DEL")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        qso.sync_status = SyncStatus::Modified as i32;
        qso.updated_at = Some(Timestamp {
            seconds: 1_700_000_010,
            nanos: 0,
        });
        let local_id = qso.local_id.clone();
        storage.insert_qso(&qso).await.unwrap();
        storage
            .soft_delete_qso(&local_id, 1_700_000_500_000, false)
            .await
            .unwrap();

        let patched = storage
            .update_qrz_sync_metadata(&local_id, qso.updated_at.as_ref(), "QRZ-DEL")
            .await
            .unwrap()
            .unwrap();

        assert!(patched.deleted_at.is_some());
        assert!(patched.pending_remote_delete);
        assert_eq!(patched.qrz_logid.as_deref(), Some("QRZ-DEL"));
        assert_eq!(patched.sync_status, SyncStatus::Modified as i32);
    }

    #[tokio::test]
    async fn memory_storage_conditional_update_rejects_stale_snapshot() {
        let storage = MemoryStorage::new();
        let original = QsoRecordBuilder::new("W1AW", "K7CAS")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        storage.insert_qso(&original).await.unwrap();
        let mut current = original.clone();
        current.notes = Some("operator edit".into());
        storage.update_qso(&current).await.unwrap();

        let mut stale_replacement = original.clone();
        stale_replacement.notes = Some("stale sync value".into());
        assert!(!storage
            .update_qso_if_unchanged(&original, &stale_replacement)
            .await
            .unwrap());
        let saved = storage.get_qso(&original.local_id).await.unwrap().unwrap();
        assert_eq!(saved.notes.as_deref(), Some("operator edit"));
    }

    #[tokio::test]
    async fn memory_storage_soft_delete_missing_returns_false() {
        let storage = MemoryStorage::new();
        assert!(!storage
            .soft_delete_qso("missing", 1_700_000_500_000, false)
            .await
            .unwrap());
        assert!(!storage.restore_qso("missing").await.unwrap());
    }

    #[test]
    fn timestamp_to_millis_saturates_positive_overflow() {
        let value = super::timestamp_to_millis(Some(&Timestamp {
            seconds: i64::MAX,
            nanos: 999_999_999,
        }));

        assert_eq!(value, i64::MAX);
    }

    #[test]
    fn timestamp_to_millis_saturates_negative_overflow() {
        let value = super::timestamp_to_millis(Some(&Timestamp {
            seconds: i64::MIN,
            nanos: -999_999_999,
        }));

        assert_eq!(value, i64::MIN);
    }

    #[tokio::test]
    async fn memory_purge_removes_only_soft_deleted_rows() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage.clone());

        let active = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7ACT")
                    .band(Band::Band20m)
                    .mode(Mode::Ft8)
                    .timestamp(Timestamp {
                        seconds: 1_700_000_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        let deleted = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7DEL")
                    .band(Band::Band40m)
                    .mode(Mode::Cw)
                    .timestamp(Timestamp {
                        seconds: 1_700_001_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        engine.delete_qso(&deleted.local_id, false).await.unwrap();

        let purged = storage
            .logbook()
            .purge_deleted_qsos(&[], None)
            .await
            .unwrap();
        assert_eq!(purged, 1);

        // Active row survives.
        assert!(storage
            .logbook()
            .get_qso(&active.local_id)
            .await
            .unwrap()
            .is_some());
        // Deleted row is gone.
        assert!(storage
            .logbook()
            .get_qso(&deleted.local_id)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn memory_purge_filters_by_local_ids() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage.clone());

        let d1 = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7D1")
                    .band(Band::Band20m)
                    .mode(Mode::Ft8)
                    .timestamp(Timestamp {
                        seconds: 1_700_000_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        let d2 = engine
            .log_qso(
                QsoRecordBuilder::new("W1AW", "K7D2")
                    .band(Band::Band40m)
                    .mode(Mode::Cw)
                    .timestamp(Timestamp {
                        seconds: 1_700_001_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        engine.delete_qso(&d1.local_id, false).await.unwrap();
        engine.delete_qso(&d2.local_id, false).await.unwrap();

        // Purge only d1.
        let purged = storage
            .logbook()
            .purge_deleted_qsos(&[d1.local_id.clone()], None)
            .await
            .unwrap();
        assert_eq!(purged, 1);

        // d2 is still in trash.
        assert!(storage
            .logbook()
            .get_qso(&d2.local_id)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn memory_purge_filters_by_older_than() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let logbook = storage.logbook();

        // Insert two QSOs and soft-delete at different times.
        let q1 = QsoRecordBuilder::new("W1AW", "K7OLD")
            .band(Band::Band20m)
            .mode(Mode::Ft8)
            .timestamp(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            })
            .build();
        let q2 = QsoRecordBuilder::new("W1AW", "K7NEW")
            .band(Band::Band40m)
            .mode(Mode::Cw)
            .timestamp(Timestamp {
                seconds: 1_700_001_000,
                nanos: 0,
            })
            .build();

        let engine = LogbookEngine::new(storage.clone());
        let stored1 = engine.log_qso(q1).await.unwrap();
        let stored2 = engine.log_qso(q2).await.unwrap();

        // Soft-delete with explicit timestamps: q1 "old" at 1000ms, q2 "new" at 5000ms.
        logbook
            .soft_delete_qso(&stored1.local_id, 1000, false)
            .await
            .unwrap();
        logbook
            .soft_delete_qso(&stored2.local_id, 5000, false)
            .await
            .unwrap();

        // Purge only rows deleted before 3000ms.
        let purged = logbook.purge_deleted_qsos(&[], Some(3000)).await.unwrap();
        assert_eq!(purged, 1);

        // q1 purged, q2 survives.
        assert!(logbook.get_qso(&stored1.local_id).await.unwrap().is_none());
        assert!(logbook.get_qso(&stored2.local_id).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn memory_purge_no_match_returns_zero() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let purged = storage
            .logbook()
            .purge_deleted_qsos(&[], None)
            .await
            .unwrap();
        assert_eq!(purged, 0);
    }

    #[tokio::test]
    async fn memory_storage_history_returns_exact_matches_only() {
        let storage = MemoryStorage::new();
        let logbook = storage.logbook();
        for (id, worked, ts_secs) in [
            ("q1", "K7ABC", 1_700_000_000_i64),
            ("q2", "K7AB", 1_700_001_000),
            ("q3", "K7ABCD", 1_700_002_000),
            ("q4", "k7abc", 1_700_003_000),
        ] {
            let mut qso = QsoRecordBuilder::new("W1AW", worked)
                .timestamp(Timestamp {
                    seconds: ts_secs,
                    nanos: 0,
                })
                .build();
            qso.local_id = id.to_string();
            logbook.insert_qso(&qso).await.unwrap();
        }

        let page = logbook.list_qso_history("k7abc", 10).await.unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.entries.len(), 2);
        assert_eq!(page.entries[0].local_id, "q4");
        assert_eq!(page.entries[1].local_id, "q1");
    }

    #[tokio::test]
    async fn memory_storage_history_excludes_soft_deleted_and_respects_limit() {
        let storage = MemoryStorage::new();
        let logbook = storage.logbook();
        for (id, ts_secs) in [
            ("a", 1_700_000_000_i64),
            ("b", 1_700_001_000),
            ("c", 1_700_002_000),
            ("d", 1_700_003_000),
        ] {
            let mut qso = QsoRecordBuilder::new("W1AW", "K7ABC")
                .timestamp(Timestamp {
                    seconds: ts_secs,
                    nanos: 0,
                })
                .build();
            qso.local_id = id.to_string();
            logbook.insert_qso(&qso).await.unwrap();
        }
        logbook
            .soft_delete_qso("c", 1_700_500_000_000, false)
            .await
            .unwrap();

        let page = logbook.list_qso_history("K7ABC", 2).await.unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.entries.len(), 2);
        assert_eq!(page.entries[0].local_id, "d");
        assert_eq!(page.entries[1].local_id, "b");

        let zero = logbook.list_qso_history("K7ABC", 0).await.unwrap();
        assert_eq!(zero.total, 3);
        assert!(zero.entries.is_empty());

        let none = logbook.list_qso_history("NEVER", 5).await.unwrap();
        assert_eq!(none.total, 0);
        assert!(none.entries.is_empty());
    }

    /// Regression for the bug where editing a previously-synced QSO left the
    /// row's `sync_status` as `SYNCED`, so the next bulk sync skipped the
    /// upload and the local correction was stranded on the local DB. See
    /// docs/architecture/engine-specification.md §UpdateQso step 4: "If the
    /// QSO was previously synced, set `sync_status` to `SYNC_STATUS_MODIFIED`."
    #[tokio::test]
    async fn update_qso_flips_synced_to_modified() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage.clone());

        let stored = engine
            .log_qso(
                QsoRecordBuilder::new("KC7AVA", "WG0Y")
                    .band(Band::Band20m)
                    .mode(Mode::Cw)
                    .timestamp(Timestamp {
                        seconds: 1_700_000_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();

        // Simulate a successful prior sync: the row carries a QRZ logid and is
        // marked Synced.
        let mut synced = stored.clone();
        synced.sync_status = SyncStatus::Synced as i32;
        synced.qrz_logid = Some("1451311710".into());
        assert!(storage.logbook().update_qso(&synced).await.unwrap());

        // Operator corrects a field. The client typically round-trips the
        // record verbatim, so the inbound `sync_status` is still Synced — the
        // engine must override it.
        let mut edit = synced.clone();
        edit.notes = Some("Corrected state to CO".into());
        let updated = engine.update_qso(edit).await.unwrap();

        assert_eq!(
            updated.sync_status,
            SyncStatus::Modified as i32,
            "edit of a Synced QSO must flip to Modified so the next sync uploads via REPLACE"
        );
        assert_eq!(
            updated.qrz_logid.as_deref(),
            Some("1451311710"),
            "qrz_logid must be preserved so the next sync can issue REPLACE against the same remote row"
        );

        // And the persisted row reflects the same state — not just the
        // returned value.
        let reloaded = engine.get_qso(&updated.local_id).await.unwrap();
        assert_eq!(reloaded.sync_status, SyncStatus::Modified as i32);
        assert_eq!(reloaded.qrz_logid.as_deref(), Some("1451311710"));
    }

    /// Editing a row that's already `Modified` (a second local edit before the
    /// next sync) keeps it `Modified` — never demotes it back to `LocalOnly`
    /// or accidentally upgrades it to `Synced`.
    #[tokio::test]
    async fn update_qso_keeps_modified_modified() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage.clone());

        let stored = engine
            .log_qso(
                QsoRecordBuilder::new("KC7AVA", "K7ABC")
                    .band(Band::Band20m)
                    .mode(Mode::Cw)
                    .timestamp(Timestamp {
                        seconds: 1_700_000_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();

        let mut modified = stored.clone();
        modified.sync_status = SyncStatus::Modified as i32;
        modified.qrz_logid = Some("999".into());
        assert!(storage.logbook().update_qso(&modified).await.unwrap());

        let mut edit = modified.clone();
        edit.notes = Some("second edit before sync".into());
        let updated = engine.update_qso(edit).await.unwrap();

        assert_eq!(updated.sync_status, SyncStatus::Modified as i32);
        assert_eq!(updated.qrz_logid.as_deref(), Some("999"));
    }

    /// A client that round-trips a stale `Synced` value on a row that the
    /// engine considers `LocalOnly` (e.g., a freshly logged but never-synced
    /// row) must not be able to claim the row is synced. The engine is the
    /// authority on `sync_status` and `qrz_logid`.
    #[tokio::test]
    async fn update_qso_ignores_client_supplied_sync_status_for_local_only_row() {
        let storage: Arc<dyn EngineStorage> = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(storage.clone());

        let stored = engine
            .log_qso(
                QsoRecordBuilder::new("KC7AVA", "K7NEW")
                    .band(Band::Band20m)
                    .mode(Mode::Cw)
                    .timestamp(Timestamp {
                        seconds: 1_700_000_000,
                        nanos: 0,
                    })
                    .build(),
            )
            .await
            .unwrap();
        assert_eq!(stored.sync_status, SyncStatus::LocalOnly as i32);

        let mut edit = stored.clone();
        edit.sync_status = SyncStatus::Synced as i32;
        edit.qrz_logid = Some("fake-logid".into());
        edit.notes = Some("client tried to claim synced".into());

        let updated = engine.update_qso(edit).await.unwrap();
        assert_eq!(updated.sync_status, SyncStatus::LocalOnly as i32);
        assert!(updated.qrz_logid.as_deref().unwrap_or("").is_empty());
    }
}
