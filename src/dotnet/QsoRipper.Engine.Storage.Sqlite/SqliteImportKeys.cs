using Microsoft.Data.Sqlite;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage.Sqlite;

public sealed partial class SqliteStorage
{
    /// <inheritdoc/>
    public ValueTask<IReadOnlyList<QsoRecord>> FindImportKeyAsync(QsoImportKey key)
    {
        lock (_lock)
        {
            using var query = _connection.CreateCommand();
            if (key.IsExternal)
            {
                query.CommandText = "SELECT record FROM qsos WHERE external_identity = $value ORDER BY local_id LIMIT 2";
            }
            else
            {
                query.CommandText = "SELECT record FROM qsos WHERE import_fingerprint = $value ORDER BY local_id LIMIT 2";
            }
            query.Parameters.AddWithValue("$value", key.Value);
            using var reader = query.ExecuteReader();
            var rows = new List<QsoRecord>(2);
            while (reader.Read())
            {
                rows.Add(QsoRecord.Parser.ParseFrom((byte[])reader[0]));
            }
            return ValueTask.FromResult<IReadOnlyList<QsoRecord>>(rows);
        }
    }

    private static void BindImportKeys(SqliteCommand command, QsoRecord qso)
    {
        command.Parameters.AddWithValue("$external_identity", (object?)QsoImportKey.External(qso)?.Value ?? DBNull.Value);
        command.Parameters.AddWithValue("$import_fingerprint", (object?)QsoImportKey.Fingerprint(qso)?.Value ?? DBNull.Value);
    }

    private static int ExecuteQsoWrite(SqliteCommand command)
    {
        try
        {
            return command.ExecuteNonQuery();
        }
        catch (SqliteException ex) when (ex.SqliteExtendedErrorCode == 1811
            && ex.Message.Contains("QSO external identity conflict", StringComparison.Ordinal))
        {
            throw StorageException.Duplicate("external identity", "reserved");
        }
    }

    private void ApplyImportKeyMigration()
    {
        using var transaction = _connection.BeginTransaction(deferred: false);
        using var command = _connection.CreateCommand();
        command.Transaction = transaction;
        if (!HasColumn("qsos", "external_identity", transaction))
        {
            command.CommandText = """
                ALTER TABLE qsos ADD COLUMN external_identity TEXT;
                ALTER TABLE qsos ADD COLUMN import_fingerprint TEXT;
                """;
            command.ExecuteNonQuery();
            BackfillImportKeys(transaction);
        }
        command.CommandText = """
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
            """;
        command.ExecuteNonQuery();
        transaction.Commit();
    }

    private void BackfillImportKeys(SqliteTransaction transaction)
    {
        // Finish each bounded read before changing the same table.
        long last = long.MinValue;
        while (true)
        {
            using var query = _connection.CreateCommand();
            query.Transaction = transaction;
            query.CommandText = """
                SELECT rowid, record FROM qsos
                WHERE rowid > $last AND instr(record, CAST('APP_' AS BLOB)) > 0 ORDER BY rowid LIMIT 256
                """;
            query.Parameters.AddWithValue("$last", last);
            var batch = new List<(long RowId, QsoRecord Qso)>();
            using (var reader = query.ExecuteReader())
            {
                while (reader.Read())
                {
                    last = reader.GetInt64(0);
                    batch.Add((last, QsoRecord.Parser.ParseFrom((byte[])reader[1])));
                }
            }
            if (batch.Count == 0)
            {
                return;
            }
            foreach (var (rowId, qso) in batch)
            {
                using var update = _connection.CreateCommand();
                update.Transaction = transaction;
                update.CommandText = "UPDATE qsos SET external_identity = $external_identity, import_fingerprint = $import_fingerprint WHERE rowid = $id";
                update.Parameters.AddWithValue("$id", rowId);
                BindImportKeys(update, qso);
                update.ExecuteNonQuery();
            }
        }
    }
}
