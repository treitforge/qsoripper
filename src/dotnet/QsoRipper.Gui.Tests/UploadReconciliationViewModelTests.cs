using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed class UploadReconciliationViewModelTests
{
    [Fact]
    public async Task QrzAlreadyUploadedRequiresLogIdAndUsesExactAttempt()
    {
        var engine = CreateEngine(RemoteUploadProvider.Qrz, UnresolvedUploadState.Unknown);
        var vm = new UploadReconciliationViewModel(engine);
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.Equal("test-logbook", engine.LastUploadListRequest!.ExpectedLogbookId);
        Assert.Contains("K1TEST", vm.SelectedUpload!.AttemptText, StringComparison.Ordinal);
        Assert.Contains("14.225", vm.SelectedUpload.AttemptText, StringComparison.Ordinal);
        vm.DecisionIndex = 0;
        Assert.True(vm.NeedsQrzLogId);
        Assert.False(vm.CanApply);
        await vm.ApplyCommand.ExecuteAsync(null);
        Assert.Empty(engine.UploadResolveRequests);
        vm.QrzLogId = "  13579  ";
        await vm.ApplyCommand.ExecuteAsync(null);
        var request = Assert.Single(engine.UploadResolveRequests);
        Assert.Equal("test-logbook", request.ExpectedLogbookId);
        Assert.Equal("local-1", request.LocalId);
        Assert.Equal("attempt-1", request.ExpectedRevision);
        Assert.Equal(RemoteUploadProvider.Qrz, request.Provider);
        Assert.Equal(UploadReconciliationAction.AlreadyUploaded, request.Action);
        Assert.Equal("13579", request.QrzLogid);
        Assert.Empty(vm.Uploads);
        Assert.Contains("No upload", vm.StatusText, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData(RemoteUploadProvider.Qrz, 1, UploadReconciliationAction.VerifiedNotUploadedAllowRetry)]
    [InlineData(RemoteUploadProvider.Lotw, 0, UploadReconciliationAction.AlreadyUploaded)]
    [InlineData(RemoteUploadProvider.Lotw, 1, UploadReconciliationAction.VerifiedNotUploadedAllowRetry)]
    public async Task ReviewRecordsChoiceWithoutRemoteId(RemoteUploadProvider provider, int decision, UploadReconciliationAction expected)
    {
        var engine = CreateEngine(provider, UnresolvedUploadState.Unknown);
        var vm = new UploadReconciliationViewModel(engine);
        await vm.RefreshCommand.ExecuteAsync(null);
        vm.DecisionIndex = decision;
        Assert.False(vm.NeedsQrzLogId);
        Assert.True(vm.CanApply);
        await vm.ApplyCommand.ExecuteAsync(null);
        var request = Assert.Single(engine.UploadResolveRequests);
        Assert.Equal(expected, request.Action);
        Assert.False(request.HasQrzLogid);
    }

    [Fact]
    public async Task InFlightUploadCannotBeResolved()
    {
        var engine = CreateEngine(RemoteUploadProvider.Lotw, UnresolvedUploadState.InFlight);
        var vm = new UploadReconciliationViewModel(engine);
        await vm.RefreshCommand.ExecuteAsync(null);
        vm.DecisionIndex = 1;
        Assert.False(vm.CanApply);
        await vm.ApplyCommand.ExecuteAsync(null);
        Assert.Empty(engine.UploadResolveRequests);
        Assert.Single(vm.Uploads);
    }

    [Theory]
    [InlineData(StatusCode.Aborted)]
    [InlineData(StatusCode.FailedPrecondition)]
    [InlineData(StatusCode.Unavailable)]
    public async Task FailedReviewAndRefreshPreserveOperatorSelection(StatusCode code)
    {
        var engine = CreateEngine(RemoteUploadProvider.Qrz, UnresolvedUploadState.Unknown);
        var vm = new UploadReconciliationViewModel(engine);
        await vm.RefreshCommand.ExecuteAsync(null);
        vm.DecisionIndex = 0;
        vm.QrzLogId = "123";
        engine.UploadResolveError = new RpcException(new Status(code, "internal details"));
        await vm.ApplyCommand.ExecuteAsync(null);
        Assert.Single(vm.Uploads);
        Assert.Equal("123", vm.QrzLogId);
        Assert.DoesNotContain("internal details", vm.StatusText, StringComparison.Ordinal);
        engine.UploadListError = engine.UploadResolveError;
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.Single(vm.Uploads);
        Assert.Equal("123", vm.QrzLogId);
        Assert.Equal("test-logbook", engine.LastUploadListRequest!.ExpectedLogbookId);
    }

    private static QsoLoggerEnrichmentTests.FakeEngineClient CreateEngine(RemoteUploadProvider provider, UnresolvedUploadState state)
    {
        var engine = new QsoLoggerEnrichmentTests.FakeEngineClient();
        engine.Uploads.Uploads.Add(new UnresolvedUpload
        {
            LocalId = "local-1",
            Provider = provider,
            Revision = "attempt-1",
            State = state,
            AttemptedAt = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 12, 3, 2, 5, 0, TimeSpan.Zero)),
            AttemptedQso = new QsoRecord
            {
                WorkedCallsign = "K1TEST",
                Band = Band._20M,
                Mode = Mode.Cw,
                FrequencyHz = 14225100,
                UtcTimestamp = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 12, 3, 2, 0, 0, TimeSpan.Zero)),
            },
        });
        return engine;
    }
}
