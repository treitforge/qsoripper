using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;

namespace QsoRipper.Engine.Storage.Memory.Tests;

public sealed class NumericQrzIdTests
{
    [Theory]
    [InlineData("000123", "123", false)]
    [InlineData("123", "000123", false)]
    [InlineData("0000", "0", false)]
    [InlineData("000999999999999999999999999999999999", "999999999999999999999999999999999", false)]
    [InlineData(" 000123 ", "123", true)]
    public async Task EquivalentNumericIdsCannotResolveDifferentContacts(string existing, string candidate, bool legacy)
    {
        var storage = new MemoryStorage();
        var owner = new QsoRecord { LocalId = "owner" };
        if (legacy)
        { owner.ExtraFields["APP_QRZLOG_LOGID"] = existing; }
        else
        { owner.QrzLogid = existing; }
        await storage.InsertQsoAsync(owner);
        var target = new QsoRecord { LocalId = "target" };
        await storage.InsertQsoAsync(target);
        using var guard = await storage.TryAcquireUploadGuardAsync(target.LocalId, CreateSyncProvider.Qrz);
        var claim = (await storage.BeginUploadClaimAsync(target, CreateSyncProvider.Qrz, null))!;

        await Assert.ThrowsAsync<InvalidOperationException>(async () => await storage.CompleteUploadClaimAsync(claim, candidate));

        Assert.Equal(claim.Revision, Assert.Single(await storage.ListUploadClaimsAsync()).Revision);
        Assert.False((await storage.GetQsoAsync(target.LocalId))!.HasQrzLogid);
    }

    [Fact]
    public async Task NonnumericIdsRetainExactComparison()
    {
        var storage = new MemoryStorage();
        await storage.InsertQsoAsync(new QsoRecord { LocalId = "owner", QrzLogid = "001abc" });
        var target = new QsoRecord { LocalId = "target" };
        await storage.InsertQsoAsync(target);
        using var guard = await storage.TryAcquireUploadGuardAsync(target.LocalId, CreateSyncProvider.Qrz);
        var claim = (await storage.BeginUploadClaimAsync(target, CreateSyncProvider.Qrz, null))!;
        await storage.CompleteUploadClaimAsync(claim, "1abc");
        Assert.Equal("1abc", (await storage.GetQsoAsync(target.LocalId))!.QrzLogid);
    }
}
