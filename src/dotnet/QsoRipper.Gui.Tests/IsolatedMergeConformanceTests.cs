using System.Net;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

internal sealed class IsolatedMergeFactAttribute : FactAttribute
{
    public IsolatedMergeFactAttribute()
    {
        if (string.IsNullOrEmpty(Environment.GetEnvironmentVariable("QSORIPPER_MERGE_TEST_ENDPOINT")))
        {
            Skip = "Requires the isolated engine conformance harness.";
        }
    }
}

public sealed class IsolatedMergeConformanceTests
{
    [IsolatedMergeFact]
    public async Task ProtectedUpdatesMergeAndRejectConflicts()
    {
        var endpoint = RequiredEnvironment("QSORIPPER_MERGE_TEST_ENDPOINT");
        var root = Path.GetFullPath(RequiredEnvironment("QSORIPPER_MERGE_TEST_ROOT"));
        var config = Path.GetFullPath(RequiredEnvironment("QSORIPPER_MERGE_TEST_CONFIG"));
        var storage = RequiredEnvironment("QSORIPPER_MERGE_TEST_STORAGE");
        var uri = new Uri(endpoint);
        Assert.True(IPAddress.TryParse(uri.Host, out var address) && IPAddress.IsLoopback(address));
        Assert.True(Path.IsPathFullyQualified(root));
        Assert.True(IsWithin(root, config));
        Assert.True(File.Exists(Path.Combine(root, ".merge-conformance-fixture")));

        using var channel = GrpcChannel.ForAddress(uri);
        var setup = new SetupService.SetupServiceClient(channel);
        var status = (await setup.GetSetupStatusAsync(new GetSetupStatusRequest())).Status;
        var runtime = (await new DeveloperControlService.DeveloperControlServiceClient(channel)
            .GetRuntimeConfigAsync(new GetRuntimeConfigRequest())).Snapshot;
        Assert.Equal(config, Path.GetFullPath(status.ConfigPath));
        Assert.Equal("K7TST", status.StationProfile.StationCallsign);
        Assert.Equal(storage, runtime.ActiveStorageBackend, ignoreCase: true);
        if (storage == "sqlite")
        {
            Assert.True(IsWithin(root, Path.GetFullPath(runtime.PersistenceLocation)));
        }

        var first = new LogbookService.LogbookServiceClient(channel);
        var second = new LogbookService.LogbookServiceClient(channel);
        var logged = await first.LogQsoAsync(new LogQsoRequest
        {
            Qso = new QsoRecord
            {
                WorkedCallsign = "K1MERGE",
                Band = Band._20M,
                Mode = Mode.Cw,
                FrequencyHz = 14_225_000,
                UtcTimestamp = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow),
                Comment = "initial",
                Notes = "initial notes",
                WorkedGrid = "FN31",
                ExtraFields = { ["APP_ALPHA"] = "original", ["APP_REMOVE"] = "remove" },
            },
        });
        var original = (await first.GetQsoAsync(new GetQsoRequest { LocalId = logged.LocalId })).Qso;
        await CheckContactValidation(first, original);

        var commentEdit = original.Clone();
        commentEdit.Comment = "first comment";
        await Merge(first, original, commentEdit);
        var gridEdit = original.Clone();
        gridEdit.WorkedGrid = "CN87";
        var merged = await Merge(second, original, gridEdit);
        Assert.Equal("first comment", merged.Comment);
        Assert.Equal("CN87", merged.WorkedGrid);
        Assert.Equal(merged, (await first.GetQsoAsync(new GetQsoRequest { LocalId = logged.LocalId })).Qso);

        var sameBase = merged.Clone();
        var firstNotes = sameBase.Clone();
        firstNotes.Notes = "first writer";
        await Merge(first, sameBase, firstNotes);
        var secondNotes = sameBase.Clone();
        secondNotes.Notes = "second writer";
        var conflict = await second.MergeQsoUpdateAsync(new MergeQsoUpdateRequest { BaseQso = sameBase, Qso = secondNotes });
        var conflictInfo = Assert.IsType<QsoMergeConflict>(conflict.Conflict);
        Assert.Equal("first writer", conflictInfo.CurrentQso.Notes);
        Assert.Contains(conflictInfo.Groups, group => group.FieldPaths.Contains("notes"));
        Assert.Equal("first writer", (await first.GetQsoAsync(new GetQsoRequest { LocalId = logged.LocalId })).Qso.Notes);

        var laterEdit = conflictInfo.CurrentQso.Clone();
        laterEdit.Notes = "later writer";
        await Merge(first, conflictInfo.CurrentQso, laterEdit);
        var resolution = new MergeQsoUpdateRequest
        {
            BaseQso = sameBase,
            Qso = secondNotes,
            ResolutionCurrent = conflictInfo.CurrentQso,
        };
        foreach (var group in conflictInfo.Groups)
        {
            resolution.Resolutions.Add(new QsoMergeResolution { Group = group.Clone(), Choice = QsoMergeChoice.Draft });
        }
        var staleResolution = await second.MergeQsoUpdateAsync(resolution);
        var currentConflict = Assert.IsType<QsoMergeConflict>(staleResolution.Conflict);
        Assert.Equal("later writer", currentConflict.CurrentQso.Notes);
        resolution.ResolutionCurrent = currentConflict.CurrentQso;
        resolution.Resolutions.Clear();
        foreach (var group in currentConflict.Groups)
        {
            resolution.Resolutions.Add(new QsoMergeResolution { Group = group.Clone(), Choice = QsoMergeChoice.Draft });
        }
        var resolved = await second.MergeQsoUpdateAsync(resolution);
        Assert.Equal("second writer", resolved.Qso.Notes);

        var mapBase = (await first.GetQsoAsync(new GetQsoRequest { LocalId = logged.LocalId })).Qso;
        var firstMap = mapBase.Clone();
        firstMap.ExtraFields["APP_ALPHA"] = "  unicode \u03a9\nK=V  ";
        await Merge(first, mapBase, firstMap);
        var secondMap = mapBase.Clone();
        secondMap.ExtraFields.Remove("APP_REMOVE");
        secondMap.ExtraFields["APP_EMPTY"] = string.Empty;
        var mapMerged = await Merge(second, mapBase, secondMap);
        Assert.Equal("  unicode \u03a9\nK=V  ", mapMerged.ExtraFields["APP_ALPHA"]);
        Assert.False(mapMerged.ExtraFields.ContainsKey("APP_REMOVE"));
        Assert.Equal(string.Empty, mapMerged.ExtraFields["APP_EMPTY"]);

        var conflictMap = mapMerged.Clone();
        conflictMap.ExtraFields["APP_ALPHA"] = "changed again";
        await Merge(first, mapMerged, conflictMap);
        var conflictingMap = mapMerged.Clone();
        conflictingMap.ExtraFields["APP_ALPHA"] = "other";
        conflict = await second.MergeQsoUpdateAsync(new MergeQsoUpdateRequest { BaseQso = mapMerged, Qso = conflictingMap });
        Assert.NotNull(conflict.Conflict);
        Assert.Contains(conflict.Conflict.Groups, group => group.ExtraFieldKeys.Contains("APP_ALPHA"));

        var convergentBase = (await first.GetQsoAsync(new GetQsoRequest { LocalId = logged.LocalId })).Qso;
        var convergent = convergentBase.Clone();
        convergent.Comment = "same value";
        await Merge(first, convergentBase, convergent);
        var convergentResult = await Merge(second, convergentBase, convergent.Clone());
        Assert.Equal("same value", convergentResult.Comment);

        var clearBase = (await first.GetQsoAsync(new GetQsoRequest { LocalId = logged.LocalId })).Qso;
        var clearNotes = clearBase.Clone();
        clearNotes.ClearNotes();
        await Merge(first, clearBase, clearNotes);
        var separateComment = clearBase.Clone();
        separateComment.Comment = "comment after clear";
        var cleared = await Merge(second, clearBase, separateComment);
        Assert.False(cleared.HasNotes);
        Assert.Equal("comment after clear", cleared.Comment);

        var bandBase = cleared.Clone();
        var bandEdit = bandBase.Clone();
        bandEdit.Band = Band._40M;
        bandEdit.FrequencyHz = 7_031_000;
        await Merge(first, bandBase, bandEdit);
        var frequencyEdit = bandBase.Clone();
        frequencyEdit.FrequencyHz = 14_210_000;
        conflict = await second.MergeQsoUpdateAsync(new MergeQsoUpdateRequest { BaseQso = bandBase, Qso = frequencyEdit });
        Assert.NotNull(conflict.Conflict);

        var raceBase = (await first.GetQsoAsync(new GetQsoRequest { LocalId = logged.LocalId })).Qso;
        var raceComment = raceBase.Clone();
        raceComment.Comment = "concurrent comment";
        var raceNotes = raceBase.Clone();
        raceNotes.Notes = "concurrent notes";
        await Task.WhenAll(Merge(first, raceBase, raceComment), Merge(second, raceBase, raceNotes));
        var afterRace = (await first.GetQsoAsync(new GetQsoRequest { LocalId = logged.LocalId })).Qso;
        Assert.Equal("concurrent comment", afterRace.Comment);
        Assert.Equal("concurrent notes", afterRace.Notes);

        var legacy = afterRace.Clone();
        legacy.Comment = "legacy update";
        await first.UpdateQsoAsync(new UpdateQsoRequest { Qso = legacy });
        Assert.Equal("legacy update", (await first.GetQsoAsync(new GetQsoRequest { LocalId = logged.LocalId })).Qso.Comment);
    }

    private static async Task CheckContactValidation(LogbookService.LogbookServiceClient client, QsoRecord original)
    {
        var invalid = original.Clone();
        invalid.BandRx = Band._2M;
        invalid.FrequencyRxHz = 435_000_000;
        var failure = await Assert.ThrowsAsync<RpcException>(() =>
            client.LogQsoAsync(new LogQsoRequest { Qso = invalid }).ResponseAsync);
        Assert.Equal(StatusCode.InvalidArgument, failure.StatusCode);
        Assert.Contains("frequency_rx_hz", failure.Status.Detail, StringComparison.Ordinal);
        invalid.FrequencyRxHz = 145_900_000;
        invalid.UtcEndTimestamp = invalid.UtcTimestamp.Clone();
        invalid.UtcEndTimestamp.Seconds--;
        failure = await Assert.ThrowsAsync<RpcException>(() =>
            client.UpdateQsoAsync(new UpdateQsoRequest { Qso = invalid }).ResponseAsync);
        Assert.Equal(StatusCode.InvalidArgument, failure.StatusCode);
        Assert.Contains("utc_end_timestamp", failure.Status.Detail, StringComparison.Ordinal);
        invalid.UtcEndTimestamp = invalid.UtcTimestamp.Clone();
        invalid.FrequencyHz = 7_100_001;
        failure = await Assert.ThrowsAsync<RpcException>(() => Merge(client, original, invalid));
        Assert.Equal(StatusCode.InvalidArgument, failure.StatusCode);
        Assert.Contains("frequency_hz", failure.Status.Detail, StringComparison.Ordinal);
        Assert.Equal(original, (await client.GetQsoAsync(new GetQsoRequest { LocalId = original.LocalId })).Qso);
    }

    private static async Task<QsoRecord> Merge(LogbookService.LogbookServiceClient client, QsoRecord baseline, QsoRecord desired)
    {
        var response = await client.MergeQsoUpdateAsync(new MergeQsoUpdateRequest { BaseQso = baseline, Qso = desired });
        Assert.NotNull(response.Qso);
        return response.Qso;
    }

    private static string RequiredEnvironment(string name) =>
        Environment.GetEnvironmentVariable(name) ?? throw new InvalidOperationException($"Missing {name}.");

    private static bool IsWithin(string root, string path)
    {
        var relative = Path.GetRelativePath(root, path);
        return !Path.IsPathRooted(relative) && relative != ".." && !relative.StartsWith($"..{Path.DirectorySeparatorChar}", StringComparison.Ordinal);
    }
}
