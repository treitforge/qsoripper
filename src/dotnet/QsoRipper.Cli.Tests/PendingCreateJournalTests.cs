using Grpc.Core;
using QsoRipper.Cli.Commands;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Tests;

public sealed class PendingCreateJournalTests
{
    [Fact]
    public void MultiplePendingOperationsRetainExactRequests()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var first = NewRequest("K1TEST");
        var second = NewRequest("K2TEST");
        first.Qso.ExtraFields["APP_NOTE"] = "value\nwith=unicode ✓";
        journal.Persist(first);
        journal.Persist(second);

        var entries = journal.Load();
        Assert.Equal(2, entries.Count);
        Assert.Equal(first, Assert.Single(entries, entry => entry.OperationId == first.OperationId));
        Assert.Equal(second, Assert.Single(entries, entry => entry.OperationId == second.OperationId));
    }

    [Fact]
    public async Task PendingGetReturnsFrozenQsoWithoutRemovingJournal()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var request = NewRequest("K1TEST");
        request.Qso.ExtraFields["APP_NOTE"] = "first\nsecond\0end";
        journal.Persist(request);
        using var output = new MemoryStream();
        Assert.Equal(0, await ProtectedCreateCommand.WritePendingAsync(output, journal, request.OperationId));
        output.Position = 0;
        var restored = await StructuredQsoInput.ReadAsync(output, requireBase: true);
        Assert.Equal(request.Qso, restored.BaseQso);
        Assert.Equal(request.Qso.ExtraFields["APP_NOTE"], restored.ExtraFields["APP_NOTE"]);
        Assert.Single(journal.Load());
    }

    [Fact]
    public void JournalDoesNotOverwriteExistingOperation()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var first = NewRequest("K1TEST");
        journal.Persist(first);
        var changed = first.Clone();
        changed.Qso.WorkedCallsign = "K2TEST";
        Assert.Throws<IOException>(() => journal.Persist(changed));
        Assert.Equal(first, Assert.Single(journal.Load()));
    }

    [Fact]
    public void JournalRejectsSymlinkedDirectoryAndAncestors()
    {
        if (OperatingSystem.IsWindows())
        { return; }
        var root = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        Directory.CreateDirectory(root, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        var target = Path.Combine(root, "target");
        Directory.CreateDirectory(target, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        var link = Path.Combine(root, "link");
        Directory.CreateSymbolicLink(link, target);
        foreach (var path in new[] { link, Path.Combine(link, "nested") })
        {
            var journal = new PendingCreateJournal(path);
            Assert.Throws<IOException>(() => journal.Persist(NewRequest("K1TEST")));
            Assert.Throws<IOException>(() => journal.Load());
        }
        Assert.Empty(Directory.EnumerateFileSystemEntries(target));
    }

    [Fact]
    public void JournalRejectsInsecureDirectoryAndFilesWithoutChangingTheirPermissions()
    {
        if (OperatingSystem.IsWindows())
        { return; }
        var root = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        Directory.CreateDirectory(root, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        var journal = new PendingCreateJournal(Path.Combine(root, "pending"));
        var request = NewRequest("K1TEST");
        journal.Persist(request);
        var file = Path.Combine(root, "pending", request.OperationId + ".qso");
        var publicFile = UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.GroupRead;
        File.SetUnixFileMode(file, publicFile);
        Assert.Throws<IOException>(() => journal.Load());
        Assert.Equal(publicFile, File.GetUnixFileMode(file));
        File.SetUnixFileMode(file, UnixFileMode.UserRead | UnixFileMode.UserWrite);
        var publicDirectory = UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute | UnixFileMode.GroupWrite;
        File.SetUnixFileMode(root, publicDirectory);
        Assert.Throws<IOException>(() => journal.Load());
        Assert.Throws<IOException>(() => journal.Persist(NewRequest("K2TEST")));
        Assert.Equal(publicDirectory, File.GetUnixFileMode(root));
    }

    [Fact]
    public void JournalRejectsSymlinkAndOversizedFiles()
    {
        if (OperatingSystem.IsWindows())
        { return; }
        var root = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(root);
        var request = NewRequest("K1TEST");
        journal.Persist(request);
        var entry = Path.Combine(root, request.OperationId + ".qso");
        var target = Path.Combine(root, "target");
        File.Move(entry, target);
        File.CreateSymbolicLink(entry, target);
        Assert.Throws<IOException>(() => journal.Load());
        File.Delete(entry);
        using (var stream = new FileStream(entry, new FileStreamOptions
        {
            Mode = FileMode.CreateNew,
            Access = FileAccess.Write,
            UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite,
        }))
        { stream.SetLength(4 * 1024 * 1024 + 1); }
        Assert.Throws<IOException>(() => journal.Load());
    }

    [Fact]
    public async Task UnknownSaveKeepsFrozenRequestAndRetryNeedsMatchingLogbook()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var identity = Guid.NewGuid().ToString("D");
        var localId = Guid.NewGuid().ToString("D");
        var calls = new List<LogQsoOnceRequest>();
        var fail = true;
        var service = new ProtectedCreateService(journal, () => Task.FromResult(identity), request =>
        {
            calls.Add(request.Clone());
            if (fail)
            { throw new RpcException(new Status(StatusCode.DeadlineExceeded, "test")); }
            return Task.FromResult(new LogQsoOnceResponse
            {
                LocalId = localId,
                Disposition = LogQsoOnceDisposition.Replayed,
                QrzSyncState = LogQsoOnceSyncState.NotRequested,
                LotwSyncState = LogQsoOnceSyncState.NotRequested,
                QsoState = LogQsoOnceQsoState.Active
            });
        });
        var draft = new QsoRecord { WorkedCallsign = "K1TEST", Comment = "original" };
        var first = await service.StartAsync(draft);
        Assert.Equal("unknown", first.Status);
        Assert.NotNull(first.OperationId);
        draft.Comment = "next draft";
        identity = Guid.NewGuid().ToString("D");
        var wrongStore = await service.RetryAsync(first.OperationId);
        Assert.Equal("different_logbook", wrongStore.Status);
        Assert.Single(calls);
        identity = calls[0].ExpectedLogbookId;
        fail = false;
        var retry = await service.RetryAsync(first.OperationId);
        Assert.Equal("saved", retry.Status);
        Assert.Equal(localId, retry.LocalId);
        Assert.Equal(calls[0], calls[1]);
        Assert.Equal("original", calls[1].Qso.Comment);
        Assert.Single(journal.Load());
    }

    [Fact]
    public async Task IdentityFailureDoesNotCreateOrSendAnOperation()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var sent = false;
        var service = new ProtectedCreateService(journal,
            () => throw new RpcException(new Status(StatusCode.Unimplemented, "unsupported")),
            _ => { sent = true; return Task.FromResult(new LogQsoOnceResponse()); });
        var result = await service.StartAsync(new QsoRecord { WorkedCallsign = "K1TEST" });
        Assert.Equal("not_sent", result.Status);
        Assert.False(sent);
        Assert.Empty(journal.Load());
    }

    [Fact]
    public async Task CancellationAfterSendKeepsOperationForRecovery()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var service = new ProtectedCreateService(journal, () => Task.FromResult(Guid.NewGuid().ToString("D")),
            _ => throw new OperationCanceledException());
        var result = await service.StartAsync(new QsoRecord { WorkedCallsign = "K1TEST" });
        Assert.Equal("unknown", result.Status);
        Assert.Equal(result.OperationId, Assert.Single(journal.Load()).OperationId);
    }

    [Theory]
    [InlineData(StatusCode.InvalidArgument)]
    [InlineData(StatusCode.FailedPrecondition)]
    public async Task RejectedRpcRetainsPotentiallyCommittedOperation(StatusCode status)
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var identity = Guid.NewGuid().ToString("D");
        var service = new ProtectedCreateService(journal, () => Task.FromResult(identity),
            _ => throw new RpcException(new Status(status, "test")));
        var initial = await service.StartAsync(new QsoRecord { WorkedCallsign = "K1TEST" });
        Assert.Equal("unknown", initial.Status);
        var retry = await service.RetryAsync(initial.OperationId!);
        Assert.Equal("unknown", retry.Status);
        Assert.Equal(initial.OperationId, Assert.Single(journal.Load()).OperationId);
    }

    [Theory]
    [InlineData(LogQsoOnceSyncState.Unspecified, false)]
    [InlineData(LogQsoOnceSyncState.NotRequested, true)]
    [InlineData(LogQsoOnceSyncState.Pending, false)]
    [InlineData(LogQsoOnceSyncState.Succeeded, false)]
    [InlineData(LogQsoOnceSyncState.Failed, false)]
    [InlineData(LogQsoOnceSyncState.Unknown, false)]
    [InlineData((LogQsoOnceSyncState)99, false)]
    public async Task SavedResponseMustMatchBothUnrequestedSyncFlags(LogQsoOnceSyncState state, bool valid)
    {
        foreach (var qrz in new[] { false, true })
        {
            var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
            var journal = new PendingCreateJournal(path);
            var identity = Guid.NewGuid().ToString("D");
            var response = new LogQsoOnceResponse
            {
                LocalId = Guid.NewGuid().ToString("D"),
                Disposition = LogQsoOnceDisposition.Inserted,
                QsoState = LogQsoOnceQsoState.Active,
                QrzSyncState = qrz ? state : LogQsoOnceSyncState.NotRequested,
                LotwSyncState = qrz ? LogQsoOnceSyncState.NotRequested : state,
            };
            var service = new ProtectedCreateService(journal, () => Task.FromResult(identity), _ => Task.FromResult(response));
            var result = await service.StartAsync(new QsoRecord { WorkedCallsign = "K1TEST" });
            Assert.Equal(valid ? "saved" : "unknown", result.Status);
            Assert.Single(journal.Load());
        }
    }

    [Theory]
    [InlineData(true, false)]
    [InlineData(false, true)]
    public async Task RetryDoesNotSendAnOperationRequestingRemoteSync(bool qrz, bool lotw)
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var request = NewRequest("K1TEST");
        request.SyncToQrz = qrz;
        request.SyncToLotw = lotw;
        journal.Persist(request);
        var sent = false;
        var service = new ProtectedCreateService(journal, () => Task.FromResult(request.ExpectedLogbookId),
            _ => { sent = true; return Task.FromResult(new LogQsoOnceResponse()); });
        Assert.Equal("unsupported", (await service.RetryAsync(request.OperationId)).Status);
        Assert.False(sent);
        Assert.Equal(request, Assert.Single(journal.Load()));
    }

    [Theory]
    [InlineData(0, "rejected")]
    [InlineData(1, "unknown")]
    [InlineData(2, "unknown")]
    [InlineData(3, "unknown")]
    [InlineData(4, "unknown")]
    [InlineData(5, "unknown")]
    [InlineData(6, "unknown")]
    [InlineData(7, "unknown")]
    public async Task SealedRejectionRequiresAnUnambiguousResponse(int defect, string expected)
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var identity = Guid.NewGuid().ToString("D");
        var response = new LogQsoOnceResponse { Disposition = LogQsoOnceDisposition.Rejected };
        switch (defect)
        {
            case 1:
                response.LocalId = Guid.NewGuid().ToString("D");
                break;
            case 2:
                response.QsoState = LogQsoOnceQsoState.Active;
                break;
            case 3:
                response.QrzSyncState = LogQsoOnceSyncState.Pending;
                break;
            case 4:
                response.LotwSyncState = LogQsoOnceSyncState.Pending;
                break;
            case 5:
                response.QrzLogid = "";
                break;
            case 6:
                response.QrzSyncError = "";
                break;
            case 7:
                response.LotwSyncError = "";
                break;
        }
        var service = new ProtectedCreateService(journal, () => Task.FromResult(identity), _ => Task.FromResult(response));
        var initial = await service.StartAsync(new QsoRecord { WorkedCallsign = "K1TEST", Comment = "original" });
        Assert.Equal(expected, initial.Status);
        var request = Assert.Single(journal.Load());
        Assert.Equal(initial.OperationId, request.OperationId);
        Assert.Equal("original", request.Qso.Comment);
        Assert.Equal(expected, (await service.RetryAsync(request.OperationId)).Status);
        using var output = new StringWriter();
        Assert.Equal(expected == "rejected" ? 1 : 2, ProtectedCreateCommand.WriteOutcome(output, initial));
        Assert.Contains($"\"status\":\"{expected}\"", output.ToString(), StringComparison.Ordinal);
    }

    [Fact]
    public async Task InvalidResponseStaysPendingAndPurgedReplayIsNotActive()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var identity = Guid.NewGuid().ToString("D");
        var valid = false;
        var service = new ProtectedCreateService(journal, () => Task.FromResult(identity), _ => Task.FromResult(
            valid
                ? new LogQsoOnceResponse
                {
                    LocalId = Guid.NewGuid().ToString("D"),
                    Disposition = LogQsoOnceDisposition.Replayed,
                    QrzSyncState = LogQsoOnceSyncState.NotRequested,
                    LotwSyncState = LogQsoOnceSyncState.NotRequested,
                    QsoState = LogQsoOnceQsoState.Purged
                }
                : new LogQsoOnceResponse()));
        var initial = await service.StartAsync(new QsoRecord { WorkedCallsign = "K1TEST" });
        Assert.Equal("unknown", initial.Status);
        Assert.Single(journal.Load());
        valid = true;
        var retry = await service.RetryAsync(initial.OperationId!);
        Assert.Equal("saved", retry.Status);
        Assert.Equal((int)LogQsoOnceQsoState.Purged, retry.QsoState);
        var request = Assert.Single(journal.Load());
        journal.Remove(request);
        Assert.Empty(journal.Load());
    }

    [Fact]
    public async Task UnsupportedProtectedRpcDoesNotFallBackToLegacyCreate()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var identity = Guid.NewGuid().ToString("D");
        var sends = 0;
        var service = new ProtectedCreateService(journal, () => Task.FromResult(identity), _ =>
        {
            sends++;
            throw new RpcException(new Status(StatusCode.Unimplemented, "unsupported"));
        });
        var result = await service.StartAsync(new QsoRecord { WorkedCallsign = "K1TEST" });
        Assert.Equal("unsupported", result.Status);
        Assert.Equal(1, sends);
        Assert.Single(journal.Load());
    }

    [Fact]
    public void JournalRejectsAnOperationWhoseFileNameDoesNotMatch()
    {
        var path = Path.Combine(Path.GetTempPath(), "qsoripper-cli-journal-" + Guid.NewGuid().ToString("D"));
        var journal = new PendingCreateJournal(path);
        var first = NewRequest("K1TEST");
        journal.Persist(first);
        var original = Path.Combine(path, first.OperationId + ".qso");
        var wrong = Path.Combine(path, Guid.NewGuid().ToString("D") + ".qso");
        File.Move(original, wrong);
        Assert.Throws<IOException>(() => journal.Load());
    }

    [Fact]
    public void UnknownOutcomeReportsOperationWithoutClaimingSuccess()
    {
        using var output = new StringWriter();
        var id = Guid.NewGuid().ToString("D");
        var code = ProtectedCreateCommand.WriteOutcome(output, new PendingCreateOutcome("unknown", id));
        Assert.Equal(2, code);
        Assert.Contains("\"status\":\"unknown\"", output.ToString(), StringComparison.Ordinal);
        Assert.Contains(id, output.ToString(), StringComparison.Ordinal);
        Assert.DoesNotContain("saved", output.ToString(), StringComparison.Ordinal);
    }

    private static LogQsoOnceRequest NewRequest(string call) => new()
    {
        OperationId = Guid.NewGuid().ToString("D"),
        ExpectedLogbookId = Guid.NewGuid().ToString("D"),
        Qso = new QsoRecord { WorkedCallsign = call },
    };
}
