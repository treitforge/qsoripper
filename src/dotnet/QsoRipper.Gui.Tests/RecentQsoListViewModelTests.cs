using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public class RecentQsoListViewModelTests
{
    [Fact]
    public async Task TrashIgnoresStaleRepliesAndBlocksRepeatedRestore()
    {
        var active = CreateQso("active", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var deleted = active.Clone();
        deleted.LocalId = "deleted";
        deleted.DeletedAt = Timestamp.FromDateTime(DateTime.UnixEpoch);
        deleted.PendingRemoteDelete = true;
        var stale = new TaskCompletionSource<IReadOnlyList<QsoRecord>>(TaskCreationOptions.RunContinuationsAsynchronously);
        var restore = new TaskCompletionSource<RestoreQsoResponse>(TaskCreationOptions.RunContinuationsAsynchronously);
        var engine = new FakeEngineClient { RecentQsos = [active], DeletedList = stale.Task, RestoreResult = restore.Task };
        var vm = new RecentQsoListViewModel(engine);
        var trash = vm.Trash;
        var first = trash.RefreshAsync();
        Assert.True(trash.IsLoading);
        engine.DeletedList = Task.FromResult<IReadOnlyList<QsoRecord>>([active, deleted]);
        await vm.RefreshAsync();
        stale.SetResult([]);
        await first;

        Assert.Equal("deleted", Assert.Single(trash.Rows).LocalId);
        Assert.Equal("Delete pending", trash.Selected!.QrzStatus);
        Assert.Contains("1 pending QRZ delete", trash.Summary, StringComparison.Ordinal);
        var draft = Assert.Single(vm.VisibleItems);
        draft.BeginEdit();
        draft.Note = "unsaved";
        draft.EndEdit();
        var pending = trash.RestoreAsync();
        Assert.False(trash.RestoreCommand.CanExecute(null));
        Assert.False(trash.RefreshCommand.CanExecute(null));
        await trash.RestoreAsync();
        Assert.Equal(["deleted"], engine.RestoreRequests);

        engine.DeletedList = Task.FromResult<IReadOnlyList<QsoRecord>>([]);
        restore.SetResult(new RestoreQsoResponse { Success = true, Restored = new QsoRecord { LocalId = "deleted" } });
        await pending;
        Assert.Equal("Trash (0)", trash.CountLabel);
        Assert.Null(trash.Selected);
        Assert.Contains("Restored", trash.Message, StringComparison.Ordinal);
        Assert.Same(draft, Assert.Single(vm.VisibleItems));
        Assert.Equal("unsaved", draft.Note);
    }

    [Fact]
    public async Task FailedTrashRequestDoesNotDisableTheActiveLogOrLeakDetails()
    {
        var active = CreateQso("active", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var deleted = active.Clone();
        deleted.LocalId = "other";
        deleted.DeletedAt = Timestamp.FromDateTime(DateTime.UnixEpoch);
        var engine = new FakeEngineClient
        {
            RecentQsos = [active],
            DeletedList = Task.FromResult<IReadOnlyList<QsoRecord>>([deleted]),
            RestoreResult = Task.FromException<RestoreQsoResponse>(new RpcException(new Status(StatusCode.Aborted, "internal detail"))),
        };
        var vm = new RecentQsoListViewModel(engine);
        await vm.RefreshAsync();
        await vm.Trash.RestoreAsync();
        Assert.Contains("busy", vm.Trash.Message, StringComparison.Ordinal);
        Assert.DoesNotContain("internal", vm.Trash.Message, StringComparison.Ordinal);
        Assert.Single(vm.Trash.Rows);
        engine.RestoreResult = Task.FromResult(new RestoreQsoResponse { Error = "internal detail" });
        await vm.Trash.RestoreAsync();
        Assert.StartsWith("Restore failed", vm.Trash.Message, StringComparison.Ordinal);
        engine.RestoreResult = Task.FromResult(new RestoreQsoResponse { Success = true, Restored = active });
        await vm.Trash.RestoreAsync();
        Assert.StartsWith("Could not confirm", vm.Trash.Message, StringComparison.Ordinal);
        engine.DeletedList = Task.FromException<IReadOnlyList<QsoRecord>>(new OperationCanceledException());
        await vm.RefreshAsync();
        Assert.Empty(vm.Trash.Rows);
        Assert.False(vm.Trash.RestoreCommand.CanExecute(null));
        Assert.Equal("Trash", vm.Trash.CountLabel);
        Assert.Null(vm.ErrorMessage);
        Assert.Equal("active", Assert.Single(vm.VisibleItems).LocalId);
    }

    [Theory]
    [InlineData("")]
    [InlineData("different-qso")]
    public async Task InvalidSavedRecordIdentityKeepsGridDraft(string returnedId)
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var returned = original.Clone();
        returned.LocalId = returnedId;
        var engine = new FakeEngineClient { RecentQsos = [original], MergeResult = returned };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var item = Assert.Single(viewModel.VisibleItems);
        item.BeginEdit();
        item.Note = "My edit";
        item.EndEdit();

        await viewModel.SaveEditsCommand.ExecuteAsync(null);

        Assert.True(item.IsDirty);
        Assert.Equal("qso-1", item.LocalId);
        Assert.Equal("My edit", item.Note);
        Assert.NotNull(viewModel.ErrorMessage);
    }

    [Theory]
    [InlineData("", "")]
    [InlineData("original", "other")]
    public async Task InvalidRequestedIdentityDoesNotSendUpdate(string originalId, string draftId)
    {
        var engine = new FakeEngineClient();
        var original = new QsoRecord { LocalId = originalId };
        var draft = new QsoRecord { LocalId = draftId };
        await Assert.ThrowsAsync<InvalidOperationException>(() => QsoProtectedUpdate.SaveAsync(engine, original, draft, null));
        Assert.Empty(engine.MergeBases);
    }
    [Fact]
    public async Task SaveUsesOriginalRecordAndAdoptsMergedRecord()
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var merged = original.Clone();
        merged.WorkedGrid = "FN31";
        merged.Notes = "My edit";
        var engine = new FakeEngineClient { RecentQsos = [original], MergeResult = merged };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var item = Assert.Single(viewModel.VisibleItems);
        item.BeginEdit();
        item.Note = "My edit";
        item.EndEdit();

        await viewModel.SaveEditsCommand.ExecuteAsync(null);

        Assert.Equal(original, Assert.Single(engine.MergeBases));
        Assert.Equal("My edit", Assert.Single(engine.UpdatedQsos).Notes);
        Assert.Equal("FN31", item.Grid);
        Assert.False(item.IsDirty);
    }

    [Theory]
    [InlineData(StatusCode.Aborted, "conflict")]
    [InlineData(StatusCode.Unimplemented, "does not support")]
    [InlineData(StatusCode.DeadlineExceeded, "UNKNOWN")]
    [InlineData(StatusCode.Unavailable, "UNKNOWN")]
    public async Task FailedProtectedSaveRetainsDraftWithoutLegacyFallback(StatusCode status, string errorText)
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var engine = new FakeEngineClient { RecentQsos = [original], MergeException = new RpcException(new Status(status, "failure")) };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var item = Assert.Single(viewModel.VisibleItems);
        item.BeginEdit();
        item.Note = "My edit";
        item.EndEdit();

        await viewModel.SaveEditsCommand.ExecuteAsync(null);

        Assert.True(item.IsDirty);
        Assert.Equal("My edit", item.Note);
        Assert.Contains(errorText, viewModel.ErrorMessage, StringComparison.OrdinalIgnoreCase);
        Assert.Equal(0, engine.LegacyUpdateCalls);
    }

    [Fact]
    public async Task InputEnteredDuringProtectedSaveIsNotDiscarded()
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var engine = new FakeEngineClient { RecentQsos = [original], PendingMerge = new TaskCompletionSource<MergeQsoUpdateResponse>() };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var item = Assert.Single(viewModel.VisibleItems);
        item.BeginEdit();
        item.Note = "First edit";
        item.EndEdit();
        var save = viewModel.SaveEditsCommand.ExecuteAsync(null);
        var submitted = Assert.Single(engine.UpdatedQsos);
        item.BeginEdit();
        item.Note = "Later edit";
        item.EndEdit();
        engine.PendingMerge.SetResult(new MergeQsoUpdateResponse { Qso = submitted.Clone() });

        await save;

        Assert.Equal("Later edit", item.Note);
        Assert.True(item.IsDirty);
    }

    [Fact]
    public async Task InlineConflictPresentsChoiceAndUsesProtectedResolution()
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var current = original.Clone();
        current.Notes = "Remote";
        var group = new QsoMergeConflictGroup { FieldPaths = { "notes" } };
        var conflict = new QsoMergeConflict { CurrentQso = current, Groups = { group } };
        var engine = new FakeEngineClient { RecentQsos = [original], Conflict = conflict };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var item = Assert.Single(viewModel.VisibleItems);
        item.BeginEdit();
        item.Note = "Local";
        item.EndEdit();
        viewModel.ConflictPresenter = (seenBase, seenDraft, seenConflict) =>
        {
            Assert.Equal(original, seenBase);
            Assert.Equal("Local", seenDraft.Notes);
            Assert.Equal(current, seenConflict.CurrentQso);
            return Task.FromResult<QsoConflictResolutionResult?>(new QsoConflictResolutionResult(
                current.Clone(), [new QsoMergeResolution { Group = group.Clone(), Choice = QsoMergeChoice.Draft }]));
        };

        await viewModel.SaveEditsCommand.ExecuteAsync(null);

        Assert.Equal(original, engine.LastResolveBase);
        Assert.Equal("Local", engine.LastResolveDraft?.Notes);
        Assert.Equal(current, engine.LastResolveCurrent);
        Assert.Equal(QsoMergeChoice.Draft, Assert.Single(engine.LastResolutions).Choice);
        Assert.Equal(0, engine.LegacyUpdateCalls);
    }

    [Fact]
    public async Task RefreshKeepsUnsavedEditAndAddsNewQso()
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var engine = new FakeEngineClient { RecentQsos = [original] };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var edited = Assert.Single(viewModel.VisibleItems);
        edited.BeginEdit();
        edited.Note = "Unsaved";
        edited.EndEdit();
        engine.RecentQsos = [original, CreateQso("qso-2", "K1NEW", Band._20M, Mode.Cw, 14_025_000, "CN87", "New")];

        Assert.True(viewModel.RefreshCommand.CanExecute(null));
        await viewModel.RefreshCommand.ExecuteAsync(null);

        Assert.Equal(2, viewModel.VisibleItems.Count);
        Assert.Same(edited, viewModel.VisibleItems.Single(item => item.LocalId == "qso-1"));
        Assert.Equal("Unsaved", edited.Note);
        Assert.True(edited.IsDirty);
        Assert.Equal(1, viewModel.PendingEditCount);
    }

    [Fact]
    public async Task RefreshKeepsUnsavedRowMissingFromServer()
    {
        var engine = new FakeEngineClient { RecentQsos = [CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original")] };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var edited = Assert.Single(viewModel.VisibleItems);
        edited.BeginEdit();
        edited.Note = "Unsaved";
        edited.EndEdit();
        engine.RecentQsos = [];

        await viewModel.RefreshAsync();

        Assert.Same(edited, Assert.Single(viewModel.VisibleItems));
        Assert.Equal("Unsaved", edited.Note);
        Assert.True(viewModel.HasPendingEdits);
    }

    [Fact]
    public async Task RefreshDoesNotReplaceAnActiveGridEditor()
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var engine = new FakeEngineClient { RecentQsos = [original] };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var view = viewModel.View;
        var edited = Assert.Single(viewModel.VisibleItems);
        view.EditItem(edited);
        engine.RecentQsos = [original, CreateQso("qso-2", "K1NEW", Band._20M, Mode.Cw, 14_025_000, "CN87", "New")];

        await viewModel.RefreshAsync();

        Assert.Same(view, viewModel.View);
        Assert.True(view.IsEditingItem);
        Assert.Same(edited, Assert.Single(viewModel.VisibleItems));
    }

    [Fact]
    public async Task DeferredRefreshRunsAfterGridEditEnds()
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var engine = new FakeEngineClient { RecentQsos = [original] };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var edited = Assert.Single(viewModel.VisibleItems);
        viewModel.View.EditItem(edited);
        engine.RecentQsos = [original, CreateQso("qso-2", "K1NEW", Band._20M, Mode.Cw, 14_025_000, "CN87", "New")];
        await viewModel.RefreshAsync();

        viewModel.View.CommitEdit();
        await WaitForConditionAsync(() => viewModel.VisibleItemCount == 2);

        Assert.Equal(2, viewModel.VisibleItems.Count);
    }

    private static async Task WaitForConditionAsync(Func<bool> condition)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(3));
        while (!condition())
        {
            await Task.Delay(10, timeout.Token);
        }
    }

    [Fact]
    public async Task RefreshKeepsEditStartedWhileRequestIsPending()
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var engine = new FakeEngineClient { RecentQsos = [original] };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var edited = Assert.Single(viewModel.VisibleItems);
        engine.PendingList = new TaskCompletionSource<IReadOnlyList<QsoRecord>>();
        var refresh = viewModel.RefreshAsync();
        edited.BeginEdit();
        edited.Note = "Unsaved";
        edited.EndEdit();
        engine.PendingList.SetResult([original, CreateQso("qso-2", "K1NEW", Band._20M, Mode.Cw, 14_025_000, "CN87", "New")]);

        await refresh;

        Assert.Same(edited, viewModel.VisibleItems.Single(item => item.LocalId == "qso-1"));
        Assert.Equal("Unsaved", edited.Note);
        Assert.True(viewModel.HasPendingEdits);
        Assert.Equal(2, viewModel.VisibleItems.Count);
    }

    [Fact]
    public async Task RefreshCompletingDuringGridEditDefersUntilCommit()
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        var engine = new FakeEngineClient { RecentQsos = [original] };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var view = viewModel.View;
        var edited = Assert.Single(viewModel.VisibleItems);
        engine.PendingList = new TaskCompletionSource<IReadOnlyList<QsoRecord>>();
        var refresh = viewModel.RefreshAsync();
        view.EditItem(edited);
        edited.Note = "Unsaved";
        engine.PendingList.SetResult([original, CreateQso("qso-2", "K1NEW", Band._20M, Mode.Cw, 14_025_000, "CN87", "New")]);

        await refresh;
        Assert.Same(view, viewModel.View);
        Assert.True(view.IsEditingItem);
        view.CommitEdit();
        await WaitForConditionAsync(() => viewModel.VisibleItemCount == 2);

        Assert.Same(edited, viewModel.VisibleItems.Single(item => item.LocalId == "qso-1"));
        Assert.Equal("Unsaved", edited.Note);
        Assert.True(viewModel.HasPendingEdits);
    }

    [Fact]
    public async Task OlderRefreshCannotReplaceANewerResult()
    {
        var engine = new FakeEngineClient();
        var viewModel = new RecentQsoListViewModel(engine);
        var first = new TaskCompletionSource<IReadOnlyList<QsoRecord>>();
        var second = new TaskCompletionSource<IReadOnlyList<QsoRecord>>();
        engine.PendingList = first;
        var oldRefresh = viewModel.RefreshAsync();
        engine.PendingList = second;
        var newRefresh = viewModel.RefreshAsync();
        second.SetResult([CreateQso("new", "K1NEW", Band._20M, Mode.Cw, 14_025_000, "CN87", "New")]);
        await newRefresh;
        first.SetResult([CreateQso("old", "K1OLD", Band._20M, Mode.Cw, 14_025_000, "CN87", "Old")]);

        await oldRefresh;

        Assert.Equal("new", Assert.Single(viewModel.VisibleItems).LocalId);
    }

    [Fact]
    public async Task RefreshKeepsSelectionChangedWhileRequestIsPending()
    {
        var first = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "First");
        var second = CreateQso("qso-2", "K1NEW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Second");
        var engine = new FakeEngineClient { RecentQsos = [first, second] };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        viewModel.SelectedQso = viewModel.VisibleItems.Single(item => item.LocalId == "qso-1");
        engine.PendingList = new TaskCompletionSource<IReadOnlyList<QsoRecord>>();
        var refresh = viewModel.RefreshAsync();
        viewModel.SelectedQso = viewModel.VisibleItems.Single(item => item.LocalId == "qso-2");
        engine.PendingList.SetResult([first, second]);

        await refresh;

        Assert.Equal("qso-2", viewModel.SelectedQso?.LocalId);
    }

    [Fact]
    public async Task SortingDuringGridEditPreservesPendingChanges()
    {
        var engine = new FakeEngineClient { RecentQsos = [CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original")] };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        var item = viewModel.SelectedQso!;
        viewModel.View.EditItem(item);
        item.Note = "Changed";

        viewModel.ApplySort(RecentQsoSortColumn.Callsign);

        Assert.Equal("Changed", item.Note);
        Assert.Equal(1, viewModel.PendingEditCount);
    }

    [Fact]
    public async Task SavingGridEditPreservesTimestampPrecision()
    {
        var start = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 13, 22, 16, 37, TimeSpan.Zero).AddTicks(1234567));
        var end = Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 4, 13, 22, 18, 51, TimeSpan.Zero).AddTicks(7654321));
        var qso = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Original");
        qso.UtcTimestamp = start;
        qso.UtcEndTimestamp = end;
        var engine = new FakeEngineClient { RecentQsos = [qso] };
        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        viewModel.SelectedQso!.BeginEdit();
        viewModel.SelectedQso.Note = "Changed";
        viewModel.SelectedQso.EndEdit();

        await viewModel.SaveEditsCommand.ExecuteAsync(null);

        var saved = Assert.Single(engine.UpdatedQsos);
        Assert.Equal(start, saved.UtcTimestamp);
        Assert.Equal(end, saved.UtcEndTimestamp);
    }

    [Fact]
    public async Task RefreshAsyncLoadsDenseColumnsAndSelectsFirstItem()
    {
        var engine = new FakeEngineClient
        {
            RecentQsos =
            [
                CreateQso(
                    "qso-1",
                    "W1AW",
                    Band._40M,
                    Mode.Cw,
                    7_025_000,
                    "CN87",
                    "First recent QSO",
                    operatorName: "Alice",
                    state: "WA",
                    country: "United States",
                    dxcc: 291,
                    contestId: "CQ-WW",
                    exchangeReceived: "WA",
                    utcTimestamp: new DateTimeOffset(2026, 4, 13, 22, 16, 0, TimeSpan.Zero)),
                CreateQso(
                    "qso-2",
                    "K7RND",
                    Band._20M,
                    Mode.Ft8,
                    14_074_000,
                    "CN88",
                    "Second recent QSO",
                    operatorName: "Bob",
                    state: "BC",
                    country: "Canada",
                    dxcc: 1,
                    contestId: "POTA",
                    exchangeReceived: "BC",
                    utcTimestamp: new DateTimeOffset(2026, 4, 13, 22, 15, 0, TimeSpan.Zero),
                    syncStatus: SyncStatus.Synced)
            ]
        };

        var viewModel = new RecentQsoListViewModel(engine);

        await viewModel.RefreshAsync();

        Assert.True(viewModel.HasVisibleItems);
        Assert.Equal(2, viewModel.VisibleItems.Count);
        Assert.Equal("qso-1", viewModel.SelectedQso?.LocalId);
        Assert.Equal("40M", viewModel.VisibleItems[0].Band);
        Assert.Equal("CW", viewModel.VisibleItems[0].Mode);
        Assert.Equal("Alice", viewModel.VisibleItems[0].OperatorName);
        Assert.Equal("United States", viewModel.VisibleItems[0].Country);
        Assert.Equal("59/57", viewModel.VisibleItems[0].Rst);
        Assert.Equal("291", viewModel.VisibleItems[0].Dxcc);
        Assert.Equal("WA", viewModel.VisibleItems[0].Exchange);
        Assert.Equal("CQ-WW", viewModel.VisibleItems[0].Contest);
        Assert.Equal("K7RND", viewModel.VisibleItems[0].Station);
        Assert.Equal("Sort: UTC time desc", viewModel.SortStatusText);
        Assert.Equal("2 QSOs", viewModel.CountStatusText);
        Assert.Equal("No filter", viewModel.FilterStatusText);
        Assert.Equal("Sync local", viewModel.TopSyncIndicatorText);
        Assert.Equal(1, engine.ListQsosCallCount);
    }

    [Fact]
    public async Task RefreshAsyncLoadsMoreThanPreviousRowLimit()
    {
        var engine = new FakeEngineClient
        {
            RecentQsos = Enumerable.Range(1, 250)
                .Select(index => CreateQso(
                    $"qso-{index}",
                    $"K7{index:000}",
                    Band._20M,
                    Mode.Cw,
                    14_025_000,
                    "CN87",
                    $"QSO {index}"))
                .ToArray()
        };

        var viewModel = new RecentQsoListViewModel(engine);

        await viewModel.RefreshAsync();

        Assert.Equal(250, viewModel.VisibleItems.Count);
        Assert.Equal("250 QSOs", viewModel.CountStatusText);
    }

    [Fact]
    public async Task RefreshAsyncShowsStableWsjtxListRefreshDiagnosticWithoutUpdatingQso()
    {
        var importedAt = new DateTimeOffset(2026, 8, 8, 2, 51, 34, 75, TimeSpan.Zero);
        var qsoEnd = new DateTimeOffset(2026, 8, 8, 2, 51, 30, 250, TimeSpan.Zero);
        var firstListRefreshAt = new DateTimeOffset(2026, 8, 8, 2, 51, 40, 500, TimeSpan.Zero);
        var importDiagnostic =
            "QsoRipper WSJT-X import: imported_at_utc=2026-08-08T02:51:34.075Z, qso_end_to_import_ms=3825, source=udp_logged_adif, engine=rust";
        var qso = CreateQso(
            "wsjtx-1",
            "N7XAK",
            Band._20M,
            Mode.Ft8,
            14_076_297,
            "DM34",
            "POTA",
            notes: importDiagnostic,
            utcTimestamp: importedAt);
        qso.UtcEndTimestamp = Timestamp.FromDateTimeOffset(qsoEnd);
        qso.ExtraFields["APP_QSORIPPER_WSJTX_IMPORT"] = importDiagnostic;
        var engine = new FakeEngineClient { RecentQsos = [qso] };
        var timeProvider = new AdjustableTimeProvider(firstListRefreshAt);
        var viewModel = new RecentQsoListViewModel(engine, timeProvider);

        await viewModel.RefreshAsync();

        var item = Assert.Single(viewModel.VisibleItems);
        Assert.Equal(importDiagnostic, item.Note);
        Assert.Contains("first_list_refresh_at_utc=2026-08-08T02:51:40.500Z", item.DisplayNote, StringComparison.Ordinal);
        Assert.Contains("import_to_list_refresh_ms=6425", item.DisplayNote, StringComparison.Ordinal);
        Assert.Contains("qso_end_to_list_refresh_ms=10250", item.DisplayNote, StringComparison.Ordinal);
        Assert.Empty(engine.UpdatedQsos);

        timeProvider.UtcNow = firstListRefreshAt.AddMinutes(1);
        await viewModel.RefreshAsync();

        Assert.Equal(item.DisplayNote, Assert.Single(viewModel.VisibleItems).DisplayNote);
        Assert.Empty(engine.UpdatedQsos);
    }

    [Fact]
    public async Task SearchTextFiltersAcrossMultipleColumnsAndTracksTokens()
    {
        var engine = new FakeEngineClient
        {
            RecentQsos =
            [
                CreateQso(
                    "qso-1",
                    "W1AW",
                    Band._20M,
                    Mode.Ft8,
                    14_074_000,
                    "CN87",
                    "CQ test",
                    operatorName: "Alice",
                    state: "WA",
                    country: "United States",
                    contestId: "POTA",
                    exchangeReceived: "WA"),
                CreateQso(
                    "qso-2",
                    "VE7ABC",
                    Band._40M,
                    Mode.Ssb,
                    7_185_000,
                    "CN88",
                    "Morning ragchew",
                    operatorName: "Bob",
                    state: "BC",
                    country: "Canada",
                    contestId: "CQ-WW",
                    exchangeReceived: "BC")
            ]
        };

        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();

        viewModel.SearchText = "call:w1aw contest:pota wa";

        Assert.Single(viewModel.VisibleItems);
        Assert.Equal("qso-1", viewModel.VisibleItems[0].LocalId);
        Assert.Equal(2, viewModel.ActiveFilterTokens.Count);
        Assert.Equal("1 filtered", viewModel.FilterStatusText);
    }

    [Fact]
    public async Task SaveEditsAsyncUpdatesDirtyRowsAndClearsPendingEdits()
    {
        var original = CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Loaded", operatorName: "Alice", state: "WA", country: "United States");
        var updated = original.Clone();
        updated.Notes = "Updated note";

        var engine = new FakeEngineClient
        {
            RecentQsos = [original]
        };

        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();

        viewModel.SelectedQso!.BeginEdit();
        viewModel.SelectedQso.Note = "Updated note";
        viewModel.SelectedQso.EndEdit();

        Assert.Equal(1, viewModel.PendingEditCount);
        Assert.True(viewModel.RefreshCommand.CanExecute(null));

        engine.RecentQsos = [updated];
        await viewModel.SaveEditsCommand.ExecuteAsync(null);

        Assert.Single(engine.UpdatedQsos);
        Assert.Equal("Updated note", engine.UpdatedQsos[0].Notes);
        Assert.Equal(0, viewModel.PendingEditCount);
        Assert.Equal("No pending edits", viewModel.EditStatusText);
        Assert.Equal("Updated note", viewModel.SelectedQso?.Note);
    }

    [Fact]
    public async Task SaveEditsAsyncRejectsInvalidBandAndKeepsDirtyRow()
    {
        var engine = new FakeEngineClient
        {
            RecentQsos =
            [
                CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Loaded", operatorName: "Alice", state: "WA", country: "United States")
            ]
        };

        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();

        viewModel.SelectedQso!.BeginEdit();
        viewModel.SelectedQso.Band = "bogus";
        viewModel.SelectedQso.EndEdit();

        await viewModel.SaveEditsCommand.ExecuteAsync(null);

        Assert.Equal("Invalid band: bogus.", viewModel.ErrorMessage);
        Assert.Empty(engine.UpdatedQsos);
        Assert.Equal(1, viewModel.PendingEditCount);
        Assert.True(viewModel.SelectedQso?.IsDirty);
    }

    [Fact]
    public async Task RefreshAsyncKeepsPreviousRowsWhenEngineRefreshFails()
    {
        var engine = new FakeEngineClient
        {
            RecentQsos =
            [
                CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Loaded", operatorName: "Alice", state: "WA", country: "United States")
            ]
        };

        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();

        engine.RefreshException = new RpcException(new Status(StatusCode.Unavailable, "Engine unavailable"));
        await viewModel.RefreshAsync();

        Assert.Single(viewModel.VisibleItems);
        Assert.Equal("qso-1", viewModel.VisibleItems[0].LocalId);
        Assert.Equal("Engine unavailable", viewModel.ErrorMessage);
    }

    [Fact]
    public void MatchesSearchSupportsFieldTokensAgainstDenseColumns()
    {
        var item = RecentQsoItemViewModel.FromQso(
            CreateQso(
                "qso-1",
                "W1AW",
                Band._40M,
                Mode.Cw,
                7_025_000,
                "CN87",
                "Evening CW",
                operatorName: "Alice",
                state: "WA",
                country: "United States",
                contestId: "CQ-WW",
                exchangeReceived: "WA"));

        Assert.True(RecentQsoListViewModel.MatchesSearch(item, "call:w1aw band:40m contest:cq comment:evening"));
        Assert.False(RecentQsoListViewModel.MatchesSearch(item, "call:w1aw band:20m"));
    }

    [Fact]
    public async Task ApplySortOrdersByCallsignAndTogglesDirection()
    {
        var engine = new FakeEngineClient
        {
            RecentQsos =
            [
                CreateQso("qso-2", "VE7ABC", Band._40M, Mode.Ssb, 7_185_000, "CN88", "Second", operatorName: "Bob", state: "BC", country: "Canada"),
                CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "First", operatorName: "Alice", state: "WA", country: "United States")
            ]
        };

        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();

        viewModel.ApplySort(RecentQsoSortColumn.Callsign);
        Assert.Equal("VE7ABC", viewModel.VisibleItems[0].WorkedCallsign);
        Assert.Equal("Sort: callsign asc", viewModel.SortStatusText);

        viewModel.ApplySort(RecentQsoSortColumn.Callsign);
        Assert.Equal("W1AW", viewModel.VisibleItems[0].WorkedCallsign);
        Assert.Equal("Sort: callsign desc", viewModel.SortStatusText);
    }

    [Fact]
    public async Task ReverseCurrentSortDirectionReversesTheCurrentSort()
    {
        var engine = new FakeEngineClient
        {
            RecentQsos =
            [
                CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "First", operatorName: "Alice", state: "WA", country: "United States"),
                CreateQso("qso-2", "K7RND", Band._40M, Mode.Ssb, 7_185_000, "CN88", "Second", operatorName: "Bob", state: "BC", country: "Canada")
            ]
        };

        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();
        viewModel.ApplySort(RecentQsoSortColumn.Country);

        var firstAscending = viewModel.VisibleItems[0].Country;
        viewModel.ReverseCurrentSortDirection();

        Assert.NotEqual(firstAscending, viewModel.VisibleItems[0].Country);
    }

    [Fact]
    public async Task SyncSummaryReflectsMixedStatuses()
    {
        var engine = new FakeEngineClient
        {
            RecentQsos =
            [
                CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "First", syncStatus: SyncStatus.LocalOnly),
                CreateQso("qso-2", "K7RND", Band._40M, Mode.Ssb, 7_185_000, "CN88", "Second", syncStatus: SyncStatus.Modified),
                CreateQso("qso-3", "VE7ABC", Band._15M, Mode.Ft8, 21_074_000, "CN89", "Third", syncStatus: SyncStatus.Conflict),
                CreateQso("qso-4", "N0CALL", Band._10M, Mode.Ssb, 28_450_000, "EN34", "Fourth", syncStatus: SyncStatus.Synced),
            ]
        };

        var viewModel = new RecentQsoListViewModel(engine);
        await viewModel.RefreshAsync();

        Assert.Equal("Sync: 1 local | 1 modified | 1 conflict | 1 synced", viewModel.SyncSummaryText);
        Assert.Equal("Sync conflict", viewModel.TopSyncIndicatorText);
    }

    [Fact]
    public void CancelEditRestoresSnapshotAndClearsDirtyState()
    {
        var item = RecentQsoItemViewModel.FromQso(
            CreateQso("qso-1", "W1AW", Band._20M, Mode.Cw, 14_025_000, "CN87", "Loaded", operatorName: "Alice", state: "WA", country: "United States"));

        item.BeginEdit();
        item.WorkedCallsign = "VE7ABC";
        item.CancelEdit();

        Assert.Equal("W1AW", item.WorkedCallsign);
        Assert.False(item.IsDirty);
    }

    [Fact]
    public void AdjustZoomClampsFontSizeAndUpdatesStatus()
    {
        var viewModel = new RecentQsoListViewModel(new FakeEngineClient());

        Assert.Equal(12, viewModel.GridFontSize);
        Assert.Equal("Zoom 100%", viewModel.GridZoomStatusText);
        Assert.Equal(18, viewModel.GridRowHeight);
        Assert.Equal(20, viewModel.GridHeaderHeight);

        Assert.True(viewModel.AdjustZoom(1));
        Assert.Equal(13, viewModel.GridFontSize);
        Assert.Equal("Zoom 108%", viewModel.GridZoomStatusText);
        Assert.Equal(20, viewModel.GridRowHeight);
        Assert.Equal(22, viewModel.GridHeaderHeight);

        viewModel.ApplyPersistedGridFontSize(99);
        Assert.Equal(18, viewModel.GridFontSize);

        Assert.False(viewModel.AdjustZoom(1));

        viewModel.ResetGridZoom();
        Assert.Equal(12, viewModel.GridFontSize);
    }

    [Fact]
    public void GridDensityUsesCompactDefaultHeights()
    {
        var viewModel = new RecentQsoListViewModel(new FakeEngineClient());

        Assert.Equal(18, viewModel.GridRowHeight);
        Assert.Equal(20, viewModel.GridHeaderHeight);
    }

    private static QsoRecord CreateQso(
        string localId,
        string workedCallsign,
        Band band,
        Mode mode,
        ulong frequencyHz,
        string grid,
        string comment,
        string? operatorName = null,
        string? state = null,
        string? country = null,
        uint dxcc = 0,
        string? contestId = null,
        string? exchangeReceived = null,
        string? notes = null,
        DateTimeOffset? utcTimestamp = null,
        SyncStatus syncStatus = SyncStatus.LocalOnly)
    {
        return new QsoRecord
        {
            LocalId = localId,
            WorkedCallsign = workedCallsign,
            StationCallsign = "K7RND",
            UtcTimestamp = Timestamp.FromDateTimeOffset(utcTimestamp ?? new DateTimeOffset(2026, 4, 13, 22, 15, 0, TimeSpan.Zero)),
            Band = band,
            Mode = mode,
            FrequencyHz = frequencyHz,
            WorkedGrid = grid,
            Comment = comment,
            Notes = notes ?? string.Empty,
            ContestId = contestId ?? string.Empty,
            ExchangeReceived = exchangeReceived ?? string.Empty,
            WorkedOperatorName = operatorName ?? string.Empty,
            WorkedState = state ?? string.Empty,
            WorkedCountry = country ?? string.Empty,
            WorkedDxcc = dxcc,
            RstSent = new RstReport { Raw = "59" },
            RstReceived = new RstReport { Raw = "57" },
            SyncStatus = syncStatus
        };
    }

    private sealed class FakeEngineClient : IEngineClient
    {
        public IReadOnlyList<QsoRecord> RecentQsos { get; set; } = [];

        public RpcException? RefreshException { get; set; }

        public List<QsoRecord> UpdatedQsos { get; } = [];
        public int LegacyUpdateCalls { get; private set; }

        public List<QsoRecord> MergeBases { get; } = [];
        public QsoRecord? MergeResult { get; init; }
        public RpcException? MergeException { get; init; }
        public TaskCompletionSource<MergeQsoUpdateResponse>? PendingMerge { get; init; }
        public QsoMergeConflict? Conflict { get; init; }
        public QsoRecord? LastResolveBase { get; private set; }
        public QsoRecord? LastResolveDraft { get; private set; }
        public QsoRecord? LastResolveCurrent { get; private set; }
        public List<QsoMergeResolution> LastResolutions { get; } = [];

        public Task<MergeQsoUpdateResponse> MergeQsoUpdateAsync(QsoRecord baseQso, QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default)
        {
            MergeBases.Add(baseQso.Clone());
            UpdatedQsos.Add(qso.Clone());
            if (MergeException is not null)
            {
                throw MergeException;
            }
            if (PendingMerge is not null)
            {
                return PendingMerge.Task;
            }
            if (Conflict is not null)
            {
                return Task.FromResult(new MergeQsoUpdateResponse { Conflict = Conflict.Clone() });
            }
            var stored = (MergeResult ?? qso).Clone();
            if (MergeResult is not null)
            {
                RecentQsos = [stored];
            }
            return Task.FromResult(new MergeQsoUpdateResponse { Qso = stored });
        }

        public Task<MergeQsoUpdateResponse> ResolveQsoUpdateAsync(QsoRecord baseQso, QsoRecord qso, QsoRecord currentQso, IReadOnlyList<QsoMergeResolution> resolutions, bool syncToQrz = false, CancellationToken ct = default)
        {
            LastResolveBase = baseQso.Clone();
            LastResolveDraft = qso.Clone();
            LastResolveCurrent = currentQso.Clone();
            LastResolutions.AddRange(resolutions.Select(static resolution => resolution.Clone()));
            RecentQsos = [qso.Clone()];
            return Task.FromResult(new MergeQsoUpdateResponse { Qso = qso.Clone() });
        }

        public int ListQsosCallCount { get; private set; }

        public Task<IReadOnlyList<QsoRecord>> DeletedList { get; set; } = Task.FromResult<IReadOnlyList<QsoRecord>>([]);
        public Task<RestoreQsoResponse>? RestoreResult { get; set; }
        public List<string> RestoreRequests { get; } = [];

        public Task<IReadOnlyList<QsoRecord>> ListDeletedQsosAsync(CancellationToken ct = default) => DeletedList;

        public Task<RestoreQsoResponse> RestoreQsoAsync(string localId, CancellationToken ct = default)
        {
            RestoreRequests.Add(localId);
            return RestoreResult ?? throw new InvalidOperationException();
        }

        public TaskCompletionSource<IReadOnlyList<QsoRecord>>? PendingList { get; set; }

        public Task<GetSetupWizardStateResponse> GetWizardStateAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<ValidateSetupStepResponse> ValidateStepAsync(ValidateSetupStepRequest request, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<TestQrzCredentialsResponse> TestQrzCredentialsAsync(string username, string password, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<SaveSetupResponse> SaveSetupAsync(SaveSetupRequest request, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetSetupStatusResponse> GetSetupStatusAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<TestQrzLogbookCredentialsResponse> TestQrzLogbookCredentialsAsync(string apiKey, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<IReadOnlyList<QsoRecord>> ListQsosAsync(CancellationToken ct = default)
        {
            ListQsosCallCount++;
            if (RefreshException is not null)
            {
                throw RefreshException;
            }

            return PendingList?.Task ?? Task.FromResult(RecentQsos);
        }

        public Task<UpdateQsoResponse> UpdateQsoAsync(QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default)
        {
            LegacyUpdateCalls++;
            UpdatedQsos.Add(qso.Clone());
            return Task.FromResult(new UpdateQsoResponse { Success = true });
        }

        public Task<SyncWithQrzResponse> SyncWithQrzAsync(CancellationToken ct = default) =>
            Task.FromResult(new SyncWithQrzResponse());

        public Task<GetSyncStatusResponse> GetSyncStatusAsync(CancellationToken ct = default) =>
            Task.FromResult(new GetSyncStatusResponse());

        public Task<LookupResponse> LookupCallsignAsync(string callsign, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<DeleteQsoResponse> DeleteQsoAsync(string localId, bool deleteFromQrz = false, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<LogQsoResponse> LogQsoAsync(QsoRecord qso, bool syncToQrz = false, CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetRigSnapshotResponse> GetRigSnapshotAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetRigStatusResponse> GetRigStatusAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();

        public Task<GetCurrentSpaceWeatherResponse> GetCurrentSpaceWeatherAsync(CancellationToken ct = default) =>
            throw new NotImplementedException();
        public Task<ComputeGreatCircleResponse> ComputeGreatCircleAsync(ComputeGreatCircleRequest request, CancellationToken ct = default) => throw new NotImplementedException();
        public Task<GetActiveStationContextResponse> GetActiveStationContextAsync(CancellationToken ct = default) => throw new NotImplementedException();
        public Task<PurgeDeletedQsosResponse> PurgeDeletedQsosAsync(IReadOnlyList<string>? localIds = null, Timestamp? olderThan = null, bool includePendingRemoteDeletes = false, CancellationToken ct = default) => throw new NotImplementedException();
    }

    private sealed class AdjustableTimeProvider(DateTimeOffset utcNow) : TimeProvider
    {
        public DateTimeOffset UtcNow { get; set; } = utcNow;

        public override DateTimeOffset GetUtcNow() => UtcNow;
    }
}
