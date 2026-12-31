using Grpc.Core;
using QsoRipper.Cli.Commands;
using QsoRipper.Services;

namespace QsoRipper.Cli.Tests;

public sealed class LotwSyncCommandTests
{
    [Theory]
    [InlineData("--download", false, true, false)]
    [InlineData("--download --full", false, true, true)]
    [InlineData("--upload", true, false, false)]
    [InlineData("--download --upload --full", true, true, true)]
    public void BothPhaseFlagsAreExplicit(string options, bool upload, bool download, bool full)
    {
        ArgumentNullException.ThrowIfNull(options);
        var args = CliArgumentParser.Parse(["lotw-sync", .. options.Split(' '), "--json"]);
        var request = LotwSyncCommand.Parse(args);
        Assert.NotNull(request);
        Assert.True(args.JsonOutput);
        Assert.True(request.HasUpload);
        Assert.True(request.HasDownload);
        Assert.Equal(upload, request.Upload);
        Assert.Equal(download, request.Download);
        Assert.Equal(full, request.FullSync);
    }

    [Theory]
    [InlineData("")]
    [InlineData("--full")]
    [InlineData("--upload --full")]
    [InlineData("--upload --downlod")]
    [InlineData("--upload --upload")]
    [InlineData("--upload --force")]
    [InlineData("--upload --status")]
    [InlineData("--upload --refresh")]
    [InlineData("--upload --from-env")]
    [InlineData("--upload --skip-cache")]
    public void InvalidOptionsNeverSendARequest(string options)
    {
        ArgumentNullException.ThrowIfNull(options);
        var args = CliArgumentParser.Parse(["lotw-sync", .. options.Split(' ', StringSplitOptions.RemoveEmptyEntries)]);
        Assert.Null(LotwSyncCommand.Parse(args));
    }

    [Fact]
    public async Task RequiresOneTerminalResultAndReportsPartialFailures()
    {
        var progress = new SyncWithLotwResponse { CurrentAction = "Starting" };
        var summary = new SyncWithLotwResponse { Complete = true, ConfirmedRecords = 1, UnmatchedRecords = 2 };
        Assert.Equal(1, await Consume(new ResponseStream()));
        Assert.Equal(1, await Consume(new ResponseStream(progress)));
        Assert.Equal(1, await Consume(new ResponseStream(summary, progress)));
        Assert.Equal(1, await Consume(new ResponseStream(summary, summary)));
        Assert.Equal(0, await Consume(new ResponseStream(progress, summary)));
        summary.ErrorRecords = 2;
        Assert.Equal(1, await Consume(new ResponseStream(summary)));
        summary.ErrorRecords = 0;
        summary.Error = "Upload result unknown.";
        Assert.Equal(1, await LotwSyncCommand.ConsumeAsync(new ResponseStream(summary), false, CancellationToken.None));

        static Task<int> Consume(ResponseStream stream) => LotwSyncCommand.ConsumeAsync(stream, true, CancellationToken.None);
    }

    private sealed class ResponseStream(params SyncWithLotwResponse[] responses) : IAsyncStreamReader<SyncWithLotwResponse>
    {
        private int _index = -1;
        public SyncWithLotwResponse Current => responses[_index];

        public Task<bool> MoveNext(CancellationToken cancellationToken)
        {
            cancellationToken.ThrowIfCancellationRequested();
            return Task.FromResult(++_index < responses.Length);
        }
    }
}
