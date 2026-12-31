using Grpc.Core;
using QsoRipper.Domain;
using QsoRipper.Gui.Services;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

internal sealed class OfflineSpotFactAttribute : FactAttribute
{
    public OfflineSpotFactAttribute()
    {
        if (Environment.GetEnvironmentVariable("QSORIPPER_TEST_OFFLINE_SPOTS") != "1")
        {
            Skip = "Requires the isolated engine with local POTA and SOTA spot files.";
        }
    }
}

public sealed partial class IsolatedActivityConformanceTests
{
    [OfflineSpotFact]
    public async Task HunterAndChaserUseLocalFeedsWithoutAnActivation()
    {
        using var channel = ConnectToFixture(out var root);
        await VerifyFixture(channel, root);
        using var engine = new EngineGrpcService(channel);
        var station = (await engine.GetActiveStationContextAsync()).Context;
        Assert.False(station.HasActivationSessionId);
        Assert.Null(station.ActivityLocation);
        var logger = new QsoLoggerViewModel(engine, null,
            new PendingQsoOperations(engine, Path.Combine(root, $"spot-pending-{Guid.NewGuid():N}")));
        var log = new LogbookService.LogbookServiceClient(channel);
        if (Required("QSORIPPER_ONCE_TEST_PHASE") == "seed")
        {
            logger.Callsign = "IW9FFI";
            logger.FrequencyMhz = "14.251";
            await logger.Spot.CheckCommand.ExecuteAsync(null);
            Assert.Empty(logger.WorkedSites);
            logger.FrequencyMhz = "14.250";
            await logger.Spot.CheckCommand.ExecuteAsync(null);
            Assert.True(logger.WorkedSites == "IT-1128", logger.Spot.Status);
            await logger.LogQsoCommand.ExecuteAsync(null);
            Assert.True(logger.WorkedSites.Length == 0, logger.LogStatusText);

            logger.Callsign = "K1TST/P";
            logger.FrequencyMhz = "14.250";
            using var card = FullQsoCardViewModel.ForNew(engine, logger, station.EffectiveActiveProfile);
            await card.Spot.CheckSotaCommand.ExecuteAsync(null);
            Assert.True(card.WorkedSites == "W7O/CC-002", card.Spot.Status);
            card.Comment = "TEST ONLY";
            await card.SaveCommand.ExecuteAsync(null);
            Assert.StartsWith("Logged K1TST/P", card.StatusText, StringComparison.Ordinal);
        }
        Assert.Equal("IT-1128", Assert.Single((await ReadAsync("IW9FFI")).PotaRefs));
        var row = await ReadAsync("K1TST/P");
        Assert.Equal("W7O/CC-002", row.SotaRef);
        Assert.Equal("TEST ONLY", row.Comment);
        if (Required("QSORIPPER_ONCE_TEST_PHASE") == "replay")
        {
            logger.Callsign = "K1TST/P";
            logger.FrequencyMhz = "14.250";
            await logger.Spot.CheckSotaCommand.ExecuteAsync(null);
            Assert.Contains("unavailable", logger.Spot.Status, StringComparison.Ordinal);
            Assert.Empty(logger.WorkedSites);
            logger.Callsign = "IW9FFI";
            await logger.Spot.CheckCommand.ExecuteAsync(null);
            Assert.Contains("unavailable", logger.Spot.Status, StringComparison.Ordinal);
            Assert.Empty(logger.WorkedSites);
            using var edit = FullQsoCardViewModel.ForEdit(engine, row);
            edit.WorkedSites = "W7O/CC-003";
            await edit.SaveCommand.ExecuteAsync(null);
            Assert.True(edit.LastCommittedQso is not null, edit.StatusText);
            Assert.Equal("W7O/CC-003", (await ReadAsync("K1TST/P")).SotaRef);
        }

        async Task<QsoRecord> ReadAsync(string call)
        {
            using var list = log.ListQsos(new ListQsosRequest { CallsignFilter = call });
            var rows = new List<QsoRecord>();
            await foreach (var item in list.ResponseStream.ReadAllAsync())
            {
                rows.Add(item.Qso);
            }
            var contact = Assert.Single(rows);
            Assert.False(contact.HasActivationSessionId);
            Assert.False(contact.HasMySotaRef);
            Assert.Empty(contact.MyPotaRefs);
            Assert.Equal(14_250_000UL, contact.FrequencyHz);
            return contact;
        }
    }
}
