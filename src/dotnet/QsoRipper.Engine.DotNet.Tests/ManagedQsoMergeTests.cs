using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Engine.DotNet;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Engine.Storage.Sqlite;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class ManagedQsoMergeTests
{
    private static QsoRecord Original() => new()
    {
        LocalId = "test-qso",
        StationCallsign = "K7TST",
        WorkedCallsign = "W1AW",
        UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.Parse("2026-01-01T00:00:00Z", System.Globalization.CultureInfo.InvariantCulture)),
        Band = Band._20M,
        Mode = Mode.Cw,
        FrequencyHz = 14_025_000,
    };

    [Fact]
    public void IndependentFieldsAndMapKeysMerge()
    {
        var original = Original();
        original.ExtraFields["A"] = "old";
        var desired = original.Clone();
        desired.Comment = "operator comment";
        desired.ExtraFields["A"] = "new";
        var current = original.Clone();
        current.WorkedGrid = "CN87";
        current.ExtraFields["B"] = "another client";
        var merged = ManagedQsoMerge.Merge(original, desired, current);
        Assert.Equal("operator comment", merged.Comment);
        Assert.Equal("CN87", merged.WorkedGrid);
        Assert.Equal("new", merged.ExtraFields["A"]);
        Assert.Equal("another client", merged.ExtraFields["B"]);
    }

    [Fact]
    public void SameFieldConflictAndConvergentChange()
    {
        var original = Original();
        var desired = original.Clone();
        var current = original.Clone();
        desired.Comment = "one";
        current.Comment = "two";
        Assert.Throws<QsoMergeConflictException>(() => ManagedQsoMerge.Merge(original, desired, current));
        current.Comment = "one";
        Assert.Equal("one", ManagedQsoMerge.Merge(original, desired, current).Comment);
    }

    [Fact]
    public void PresenceAndMapDeleteArePreserved()
    {
        var original = Original();
        original.Comment = "";
        original.ExtraFields["A"] = "";
        var desired = original.Clone();
        desired.ClearComment();
        desired.ExtraFields.Remove("A");
        var merged = ManagedQsoMerge.Merge(original, desired, original.Clone());
        Assert.False(merged.HasComment);
        Assert.Empty(merged.ExtraFields);
    }

    [Fact]
    public void ConflictingMapAndCoupledFrequencyEditsAreRejected()
    {
        var original = Original();
        original.ExtraFields["A"] = "x";
        var desired = original.Clone();
        desired.ExtraFields.Remove("A");
        var current = original.Clone();
        current.ExtraFields["A"] = "y";
        Assert.Throws<QsoMergeConflictException>(() => ManagedQsoMerge.Merge(original, desired, current));
        desired = original.Clone();
        desired.Band = Band._40M;
        current = original.Clone();
        current.FrequencyHz = 14_026_000;
        Assert.Throws<QsoMergeConflictException>(() => ManagedQsoMerge.Merge(original, desired, current));
    }

    [Fact]
    public void WorkedCallDependencyRejectsStaleEnrichmentButAllowsIndependentDetails()
    {
        var original = Original();
        var desired = original.Clone();
        desired.WorkedCallsign = "K1ABC";
        var current = original.Clone();
        current.WorkedGrid = "CN87";
        Assert.Throws<QsoMergeConflictException>(() => ManagedQsoMerge.Merge(original, desired, current));

        desired = original.Clone();
        desired.WorkedCountry = "United States";
        var merged = ManagedQsoMerge.Merge(original, desired, current);
        Assert.Equal("CN87", merged.WorkedGrid);
        Assert.Equal("United States", merged.WorkedCountry);

        desired.WorkedCallsign = "K1ABC";
        current.WorkedCallsign = "K1ABC";
        merged = ManagedQsoMerge.Merge(original, desired, current);
        Assert.Equal("CN87", merged.WorkedGrid);
        Assert.Equal("United States", merged.WorkedCountry);
    }

    [Fact]
    public void EngineOwnedValuesComeFromCurrent()
    {
        var original = Original();
        var desired = original.Clone();
        desired.StationCallsign = "NOT-OWNER";
        desired.Comment = "edited";
        var current = original.Clone();
        current.QrzLogid = "new-link";
        current.SyncStatus = SyncStatus.Synced;
        var merged = ManagedQsoMerge.Merge(original, desired, current);
        Assert.Equal("K7TST", merged.StationCallsign);
        Assert.Equal("new-link", merged.QrzLogid);
        Assert.Equal(SyncStatus.Synced, merged.SyncStatus);
    }

    [Fact]
    public void DifferentOriginalIdentityIsRejected()
    {
        var original = Original();
        var desired = original.Clone();
        desired.LocalId = "another";
        Assert.Throws<ArgumentException>(() => ManagedQsoMerge.Merge(original, desired, original));
    }

    [Fact]
    public void ConcurrentModeAndSubmodeOrStartAndEndChangesConflict()
    {
        var original = Original();
        var desired = original.Clone();
        desired.Mode = Mode.Ssb;
        var current = original.Clone();
        current.Submode = "FT4";
        Assert.Throws<QsoMergeConflictException>(() => ManagedQsoMerge.Merge(original, desired, current));

        desired = original.Clone();
        desired.UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.Parse("2026-01-01T01:00:00Z", System.Globalization.CultureInfo.InvariantCulture));
        current = original.Clone();
        current.UtcEndTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.Parse("2026-01-01T00:30:00Z", System.Globalization.CultureInfo.InvariantCulture));
        Assert.Throws<QsoMergeConflictException>(() => ManagedQsoMerge.Merge(original, desired, current));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task RpcPreservesNewerEditAndReportsConflict(bool useSqlite)
    {
        using var sqlite = useSqlite ? new SqliteStorageBuilder().InMemory().Build() : null;
        IEngineStorage storage = (IEngineStorage?)sqlite ?? new MemoryStorage();
        var original = Original();
        await storage.Logbook.InsertQsoAsync(original);
        var state = new ManagedEngineState(Path.Combine(Path.GetTempPath(), $"qso-merge-{Guid.NewGuid():N}", "config.toml"), storage);
        var current = original.Clone();
        current.WorkedGrid = "CN87";
        await storage.Logbook.UpdateQsoAsync(current);
        var desired = original.Clone();
        desired.Comment = "independent";
        var service = new ManagedLogbookGrpcService(state);
        var response = await service.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = original, Qso = desired }, null!);
        Assert.Equal("CN87", response.Qso.WorkedGrid);
        Assert.Equal("independent", response.Qso.Comment);
        desired.WorkedGrid = "FN31";
        var conflict = await service.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = original, Qso = desired }, null!);
        Assert.NotNull(conflict.Conflict);
        Assert.Equal("CN87", conflict.Conflict.CurrentQso.WorkedGrid);
        Assert.Equal("worked_grid", Assert.Single(Assert.Single(conflict.Conflict.Groups).FieldPaths));
        var saved = await storage.Logbook.GetQsoAsync(original.LocalId);
        Assert.Equal("CN87", saved!.WorkedGrid);
    }

    [Theory]
    [InlineData(QsoMergeChoice.Current, "CN87")]
    [InlineData(QsoMergeChoice.Draft, "FN31")]
    public async Task ConflictChoiceAppliesOnlyToExactSnapshot(QsoMergeChoice choice, string expectedGrid)
    {
        var storage = new MemoryStorage();
        var original = Original();
        original.ExtraFields["APP_X"] = "old";
        await storage.Logbook.InsertQsoAsync(original);
        var current = original.Clone();
        current.WorkedGrid = "CN87";
        current.Notes = "other client";
        await storage.Logbook.UpdateQsoAsync(current);
        var desired = original.Clone();
        desired.WorkedGrid = "FN31";
        desired.Comment = "my comment";
        var state = new ManagedEngineState(Path.Combine(Path.GetTempPath(), $"qso-resolution-{Guid.NewGuid():N}", "config.toml"), storage);

        var conflict = state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = original, Qso = desired }).Conflict;
        Assert.NotNull(conflict);
        var request = new MergeQsoUpdateRequest { BaseQso = original, Qso = desired, ResolutionCurrent = conflict.CurrentQso.Clone() };
        request.Resolutions.Add(new QsoMergeResolution { Group = conflict.Groups[0].Clone(), Choice = choice });
        var response = state.MergeQsoUpdate(request);
        Assert.NotNull(response.Qso);
        Assert.Equal(expectedGrid, response.Qso.WorkedGrid);
        Assert.Equal("my comment", response.Qso.Comment);
        Assert.Equal("other client", response.Qso.Notes);
    }

    [Fact]
    public async Task StaleConflictChoicesReturnFreshSnapshotWithoutWriting()
    {
        var storage = new MemoryStorage();
        var original = Original();
        await storage.Logbook.InsertQsoAsync(original);
        var current = original.Clone();
        current.Comment = "other";
        await storage.Logbook.UpdateQsoAsync(current);
        var desired = original.Clone();
        desired.Comment = "mine";
        var state = new ManagedEngineState(Path.Combine(Path.GetTempPath(), $"qso-stale-{Guid.NewGuid():N}", "config.toml"), storage);
        var conflict = state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = original, Qso = desired }).Conflict;
        var request = new MergeQsoUpdateRequest { BaseQso = original, Qso = desired, ResolutionCurrent = conflict.CurrentQso.Clone() };
        request.Resolutions.Add(new QsoMergeResolution { Group = conflict.Groups[0].Clone(), Choice = QsoMergeChoice.Draft });

        current.Notes = "later edit";
        await storage.Logbook.UpdateQsoAsync(current);
        var retry = state.MergeQsoUpdate(request);
        Assert.NotNull(retry.Conflict);
        Assert.Equal("later edit", retry.Conflict.CurrentQso.Notes);
        Assert.Equal("other", (await storage.Logbook.GetQsoAsync(original.LocalId))!.Comment);
    }

    [Fact]
    public async Task MalformedOrDuplicateChoicesCannotAlterEngineFields()
    {
        var storage = new MemoryStorage();
        var original = Original();
        await storage.Logbook.InsertQsoAsync(original);
        var current = original.Clone();
        current.Comment = "other";
        await storage.Logbook.UpdateQsoAsync(current);
        var desired = original.Clone();
        desired.Comment = "mine";
        var state = new ManagedEngineState(Path.Combine(Path.GetTempPath(), $"qso-malformed-{Guid.NewGuid():N}", "config.toml"), storage);
        var conflict = state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = original, Qso = desired }).Conflict;
        var request = new MergeQsoUpdateRequest { BaseQso = original, Qso = desired, ResolutionCurrent = conflict.CurrentQso.Clone() };
        request.Resolutions.Add(new QsoMergeResolution { Group = new QsoMergeConflictGroup { FieldPaths = { "station_callsign" } }, Choice = QsoMergeChoice.Draft });
        Assert.Throws<ArgumentException>(() => state.MergeQsoUpdate(request));
        request.Resolutions.Clear();
        request.Resolutions.Add(new QsoMergeResolution { Group = conflict.Groups[0].Clone(), Choice = QsoMergeChoice.Draft });
        request.Resolutions.Add(request.Resolutions[0].Clone());
        Assert.Throws<ArgumentException>(() => state.MergeQsoUpdate(request));
        Assert.Equal("other", (await storage.Logbook.GetQsoAsync(original.LocalId))!.Comment);
    }

    [Fact]
    public async Task MapConflictsResolvePerKeyAndKeepIndependentEdits()
    {
        var storage = new MemoryStorage();
        var original = Original();
        original.ExtraFields["A"] = "old-a";
        original.ExtraFields["B"] = "old-b";
        await storage.Logbook.InsertQsoAsync(original);
        var current = original.Clone();
        current.ExtraFields["A"] = "current-a";
        current.ExtraFields["B"] = "current-b";
        current.Notes = "keep current";
        await storage.Logbook.UpdateQsoAsync(current);
        var desired = original.Clone();
        desired.ExtraFields["A"] = "draft-a";
        desired.ExtraFields.Remove("B");
        desired.Comment = "keep draft";
        var state = new ManagedEngineState(Path.Combine(Path.GetTempPath(), $"qso-map-{Guid.NewGuid():N}", "config.toml"), storage);
        var conflict = state.MergeQsoUpdate(new MergeQsoUpdateRequest { BaseQso = original, Qso = desired }).Conflict;
        Assert.Equal(2, conflict.Groups.Count);
        var request = new MergeQsoUpdateRequest { BaseQso = original, Qso = desired, ResolutionCurrent = conflict.CurrentQso.Clone() };
        foreach (var group in conflict.Groups)
        {
            request.Resolutions.Add(new QsoMergeResolution
            {
                Group = group.Clone(),
                Choice = group.ExtraFieldKeys[0] == "A" ? QsoMergeChoice.Current : QsoMergeChoice.Draft,
            });
        }
        var response = state.MergeQsoUpdate(request);
        Assert.Equal("current-a", response.Qso.ExtraFields["A"]);
        Assert.False(response.Qso.ExtraFields.ContainsKey("B"));
        Assert.Equal("keep current", response.Qso.Notes);
        Assert.Equal("keep draft", response.Qso.Comment);
    }
}
