using Microsoft.Data.Sqlite;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Sqlite;

namespace QsoRipper.Engine.Storage.Sqlite.Tests;

public sealed class NumericQrzIdTests
{
    [Theory]
    [InlineData("000123", "123", false)]
    [InlineData("123", "000123", false)]
    [InlineData("0000", "0", false)]
    [InlineData("000999999999999999999999999999999999", "999999999999999999999999999999999", false)]
    [InlineData(" 000123 ", "123", true)]
    public async Task EquivalentNumericIdsCannotResolveAcrossConnections(string existing, string candidate, bool legacy)
    {
        var path = Path.Combine(Path.GetTempPath(), "qso-numeric-qrz-" + Guid.NewGuid().ToString("N"), "log.db");
        using var first = new SqliteStorageBuilder().Path(path).Build();
        using var second = new SqliteStorageBuilder().Path(path).Build();
        var owner = new QsoRecord { LocalId = "owner" };
        if (legacy)
        { owner.ExtraFields["APP_QRZ_LOGID"] = existing; }
        else
        { owner.QrzLogid = existing; }
        await first.InsertQsoAsync(owner);
        var target = new QsoRecord { LocalId = "target" };
        await second.InsertQsoAsync(target);
        using var guard = await second.TryAcquireUploadGuardAsync(target.LocalId, CreateSyncProvider.Qrz);
        var claim = (await second.BeginUploadClaimAsync(target, CreateSyncProvider.Qrz, null))!;

        await Assert.ThrowsAsync<InvalidOperationException>(async () => await second.CompleteUploadClaimAsync(claim, candidate));

        Assert.Equal(claim.Revision, Assert.Single(await second.ListUploadClaimsAsync()).Revision);
        Assert.False((await first.GetQsoAsync(target.LocalId))!.HasQrzLogid);
    }

    [Fact]
    public async Task NormalizedLookupUsesItsExpressionIndex()
    {
        var path = Path.Combine(Path.GetTempPath(), "qso-numeric-index-" + Guid.NewGuid().ToString("N"), "log.db");
        using var storage = new SqliteStorageBuilder().Path(path).Build();
        await storage.InsertQsoAsync(new QsoRecord { LocalId = "id", QrzLogid = "000123" });
        using var connection = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = path }.ConnectionString);
        await connection.OpenAsync();
        using var command = connection.CreateCommand();
        command.CommandText = """
            EXPLAIN QUERY PLAN SELECT record FROM qsos WHERE local_id != $id AND
                (CASE WHEN qrz_logid <> '' AND qrz_logid NOT GLOB '*[^0-9]*' THEN COALESCE(NULLIF(ltrim(qrz_logid,'0'),''),'0') ELSE qrz_logid END) = $logid
            """;
        command.Parameters.AddWithValue("$id", "other");
        command.Parameters.AddWithValue("$logid", "123");
        using var reader = await command.ExecuteReaderAsync();
        Assert.True(await reader.ReadAsync());
        Assert.Contains("idx_qsos_qrz_logid_normalized", reader.GetString(3), StringComparison.Ordinal);
    }
}
