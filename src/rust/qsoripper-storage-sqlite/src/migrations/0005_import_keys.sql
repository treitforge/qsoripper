CREATE INDEX IF NOT EXISTS idx_qsos_external_identity ON qsos(external_identity, local_id)
    WHERE external_identity IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_qsos_import_fingerprint ON qsos(import_fingerprint, local_id)
    WHERE import_fingerprint IS NOT NULL;

-- Keep ambiguous legacy rows readable. Block new conflicts and reserve deleted IDs until purge.
CREATE TRIGGER IF NOT EXISTS qsos_external_insert BEFORE INSERT ON qsos
WHEN NEW.external_identity IS NOT NULL AND EXISTS (
    SELECT 1 FROM qsos WHERE external_identity = NEW.external_identity
)
BEGIN
    SELECT RAISE(ABORT, 'QSO external identity conflict');
END;
CREATE TRIGGER IF NOT EXISTS qsos_external_update BEFORE UPDATE OF external_identity, deleted_at_ms ON qsos
WHEN NEW.external_identity IS NOT NULL
    AND (NEW.external_identity IS NOT OLD.external_identity OR (OLD.deleted_at_ms IS NOT NULL AND NEW.deleted_at_ms IS NULL))
    AND EXISTS (SELECT 1 FROM qsos WHERE external_identity = NEW.external_identity AND local_id <> NEW.local_id)
BEGIN
    SELECT RAISE(ABORT, 'QSO external identity conflict');
END;
