using System.Text;
using QsoRipper.Domain;
using QsoRipper.Engine.DotNet;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Engine.Storage.Sqlite;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class ExternalImportTests
{
    private const string Uuid = "FB443E8E-F4F5-472E-8CCD-0EBBE404AC09";
    private const string Field = "APP_POTACAT_UUID";

    private static ManagedEngineState Open(IEngineStorage storage) =>
        new(Path.Combine(Path.GetTempPath(), $"qsoripper-replay-{Guid.NewGuid():N}", "config.toml"), storage);

    private static ImportAdifResponse Import(ManagedEngineState engine, string call, string uuid, string comment, bool refresh) =>
        engine.ImportAdif(Encoding.UTF8.GetBytes(
            $"<STATION_CALLSIGN:5>K7TST<CALL:{call.Length}>{call}<QSO_DATE:8>20261201<TIME_ON:6>144122<BAND:3>20M<MODE:2>CW<{Field}:{uuid.Length}>{uuid}<COMMENT:{comment.Length}>{comment}<EOR>"), refresh);

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task ReplayRetainsLocalIdentityEditsAndDeletion(bool sqlite)
    {
        using var database = sqlite ? new SqliteStorageBuilder().InMemory().Build() : null;
        IEngineStorage storage = database is null ? new MemoryStorage() : database;
        var engine = Open(storage);
        Assert.Equal(1u, Import(engine, "W1AW", Uuid, "initial", false).RecordsImported);
        var original = Assert.Single(engine.ListQsos(new ListQsosRequest()));
        var id = original.LocalId;
        var exported = Encoding.UTF8.GetString(ManagedAdifCodec.SerializeAdiQsos([original], false));
        Assert.Contains($"<{Field}:36>{Uuid}", exported, StringComparison.Ordinal);
        Assert.DoesNotContain("APP_QSORIPPER_IMPORT_FINGERPRINT", exported, StringComparison.Ordinal);
        Assert.Equal(1u, Import(engine, "W1AW", "fb443e8e-f4f5-472e-8ccd-0ebbe404ac09", "initial", true).RecordsSkipped);
        Assert.Equal(original, await storage.Logbook.GetQsoAsync(id));

        var local = original.Clone();
        local.Notes = "operator";
        local.ExtraFields.Clear();
        engine.UpdateQso(new UpdateQsoRequest { Qso = local });
        Assert.Equal(1u, Import(engine, "W1AW", Uuid, "correction", true).RecordsUpdated);
        var updated = Assert.Single(engine.ListQsos(new ListQsosRequest()));
        Assert.Equal(id, updated.LocalId);
        Assert.Equal(original.CreatedAt, updated.CreatedAt);
        Assert.Equal("operator", updated.Notes);
        Assert.Equal("correction", updated.Comment);
        var conflict = Import(engine, "DX1BAD", Uuid, "discard", true);
        Assert.Equal(1u, conflict.RecordsSkipped);
        Assert.Contains(conflict.Warnings, w => w.Contains("identity conflict", StringComparison.Ordinal));
        Assert.DoesNotContain(conflict.Warnings, w => w.Contains(Uuid, StringComparison.Ordinal));
        Assert.Equal(updated, await storage.Logbook.GetQsoAsync(id));

        var duplicate = updated.Clone();
        duplicate.LocalId = "other-id";
        await Assert.ThrowsAsync<StorageException>(() => storage.Logbook.InsertQsoAsync(duplicate).AsTask());
        var corrected = updated.Clone();
        corrected.WorkedCallsign = "W2AW";
        corrected.ExtraFields.Clear();
        engine.UpdateQso(new UpdateQsoRequest { Qso = corrected });
        var saved = Assert.Single(engine.ListQsos(new ListQsosRequest()));
        Assert.Equal(Uuid, saved.ExtraFields[Field]);
        Assert.Equal(1u, Import(engine, "W1AW", Uuid, "replayed", true).RecordsSkipped);
        Assert.Equal(saved, await storage.Logbook.GetQsoAsync(id));
        Assert.True(await storage.Logbook.SoftDeleteQsoAsync(id, DateTimeOffset.UtcNow, false));
        Assert.Equal(1u, Import(engine, "W1AW", Uuid, "discard", true).RecordsSkipped);
        Assert.NotNull((await storage.Logbook.GetQsoAsync(id))?.DeletedAt);
        Assert.True(await storage.Logbook.RestoreQsoAsync(id));
        Assert.True(await storage.Logbook.SoftDeleteQsoAsync(id, DateTimeOffset.UtcNow, false));
        Assert.Equal(1, await storage.Logbook.PurgeDeletedQsosAsync([id], null));
        Assert.Equal(1u, Import(engine, "W1AW", Uuid, "new", false).RecordsImported);
    }

    [Fact]
    public void OnlyRegisteredAndValidProducerUuidsBecomeKeys()
    {
        var qso = new QsoRecord();
        qso.ExtraFields["APP_OTHER_UUID"] = Uuid;
        Assert.Null(QsoImportKey.External(qso));
        foreach (var raw in new[] { "", "x", "00000000-0000-0000-0000-000000000000", "fffffffffffffffffffffffffffffffff", "not-valid-0000-0000-0000000000000000" })
        {
            qso.ExtraFields[Field] = raw;
            Assert.Null(QsoImportKey.External(qso));
        }
        qso.ExtraFields[Field] = Uuid.Replace("-", "", StringComparison.Ordinal);
        var compact = QsoImportKey.External(qso);
        qso.ExtraFields[Field] = Uuid;
        Assert.NotNull(compact);
        Assert.Equal(compact, QsoImportKey.External(qso));
    }

    [Fact]
    public void ReplayAfterSqliteRestart()
    {
        var builder = new SqliteStorageBuilder().Path(Path.Combine(Path.GetTempPath(), $"qsoripper-replay-{Guid.NewGuid():N}", "replay.db"));
        using (var storage = builder.Build())
        {
            Assert.Equal(1u, Import(Open(storage), "W1AW", Uuid, "initial", false).RecordsImported);
        }

        using var reopened = builder.Build();
        var engine = Open(reopened);
        Assert.Equal(1u, Import(engine, "W1AW", Uuid, "initial", false).RecordsSkipped);
        Assert.Equal(1u, Import(engine, "DX1BAD", Uuid, "discard", true).RecordsSkipped);
    }
}
