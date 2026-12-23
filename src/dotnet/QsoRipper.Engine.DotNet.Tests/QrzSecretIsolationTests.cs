using QsoRipper.Engine.DotNet;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class QrzSecretIsolationTests
{
    [Fact]
    public void IsolatedStoresCannotReadOrWritePlatformSecrets()
    {
        var first = QrzSecretStoreFactory.Create(_ => "1");
        var second = QrzSecretStoreFactory.Create(_ => "1");
        Assert.IsType<MemoryQrzSecretStore>(first);
        Assert.Null(first.Get(QrzSecret.LogbookApiKey));
        first.Set(QrzSecret.LogbookApiKey, "fixture-key");
        Assert.Equal("fixture-key", first.Get(QrzSecret.LogbookApiKey));
        Assert.Null(second.Get(QrzSecret.LogbookApiKey));
    }

    [Theory]
    [InlineData(null)]
    [InlineData("0")]
    [InlineData("true")]
    public void PlatformStoreRemainsDefault(string? value)
    {
        Assert.IsType<PlatformQrzSecretStore>(QrzSecretStoreFactory.Create(_ => value));
    }
}
