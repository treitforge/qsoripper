using System.Text;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Engine.Storage.Memory;
using QsoRipper.Engine.Storage.Sqlite;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class ActivityReferenceTests
{
    private static byte[] Fixture() => File.ReadAllBytes(Path.Combine(AppContext.BaseDirectory, "activity_references.adi"));

    private static void CheckFixture(IReadOnlyList<QsoRecord> contacts)
    {
        Assert.Equal(4, contacts.Count);
        var map = contacts.ToDictionary(qso => qso.WorkedCallsign, StringComparer.Ordinal);
        var activator = map["W1ACT"];
        Assert.Equal("US-0001", Assert.Single(activator.MyPotaRefs));
        Assert.Equal("W7O/CC-001", activator.MySotaRef);
        Assert.Equal("  Local = extra  ", activator.ExtraFields["MY_SIG_INFO"]);
        Assert.Empty(activator.PotaRefs);
        var hunter = map["W1HNT"];
        Assert.Equal("8P-0012", Assert.Single(hunter.PotaRefs));
        Assert.Equal("G/LD-003", hunter.SotaRef);
        Assert.Equal("  Other info  ", hunter.ExtraFields["SIG_INFO"]);
        Assert.Empty(hunter.MyPotaRefs);
        var p2p = map["W1P2P"];
        Assert.Equal(["VE-5082@CA-AB", "K-0059"], p2p.MyPotaRefs.ToArray());
        Assert.Equal(["US-10000", "US-0009"], p2p.PotaRefs.ToArray());
        Assert.Equal("Other", p2p.ExtraFields["MY_SIG"]);
        Assert.Equal("SOTA", p2p.ExtraFields["SIG"]);
        Assert.DoesNotContain("MY_POTA_REF", p2p.ExtraFields.Keys);
        Assert.DoesNotContain("POTA_REF", p2p.ExtraFields.Keys);
        Assert.False(p2p.HasContestId);
        var bad = map["W1BAD"];
        Assert.Empty(bad.PotaRefs);
        Assert.Empty(bad.MyPotaRefs);
        Assert.False(bad.HasSotaRef);
        Assert.False(bad.HasMySotaRef);
        Assert.Equal("US-0001,,US-0002", bad.ExtraFields["MY_POTA_REF"]);
        Assert.Equal("  BAD, US-0001  ", bad.ExtraFields["POTA_REF"]);
        Assert.Equal("W7O/CC-001,G/LD-003", bad.ExtraFields["MY_SOTA_REF"]);
        Assert.Equal("W1???", bad.ExtraFields["SOTA_REF"]);
        Assert.Equal("  US-1234  ", bad.ExtraFields["SIG_INFO"]);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void RoundTripPreservesEachPhysicalContact(bool sqlite)
    {
        using var database = sqlite ? new SqliteStorageBuilder().InMemory().Build() : null;
        IEngineStorage storage = database is null ? new MemoryStorage() : database;
        var engine = new ManagedEngineState(Path.Combine(Path.GetTempPath(), $"qsoripper-activity-{Guid.NewGuid():N}", "config.toml"), storage);
        Assert.Equal(4u, engine.ImportAdif(Fixture(), false).RecordsImported);
        var saved = engine.ListQsos(new ListQsosRequest());
        CheckFixture(saved);
        var id = saved.Single(q => q.WorkedCallsign == "W1P2P").LocalId;
        var edited = Assert.IsType<QsoRecord>(engine.GetQso(id));
        edited.Comment = "same contact";
        edited.ExtraFields["pota_ref"] = "K-9999";
        var adif = Encoding.UTF8.GetString(ManagedAdifCodec.SerializeAdiQsos([edited], false));
        Assert.DoesNotContain("K-9999", adif, StringComparison.Ordinal);
        Assert.Equal(2, adif.Split("<POTA_REF:", StringSplitOptions.None).Length);
        engine.UpdateQso(new UpdateQsoRequest { Qso = edited });
        var updated = engine.ListQsos(new ListQsosRequest());
        CheckFixture(updated);
        Assert.DoesNotContain("pota_ref", engine.GetQso(id)!.ExtraFields.Keys);
        var export = ManagedAdifCodec.SerializeAdiQsos(updated, true);
        CheckFixture(ManagedAdifCodec.ParseAdiQsos(export));
        Assert.Equal(0u, engine.ImportAdif(export, false).RecordsImported);
        var update = Encoding.UTF8.GetString(Fixture()).Replace("US-10000,US-0009,US-10000", "US-0001,US-0002,US-0003  ", StringComparison.Ordinal)
            .Replace("<MY_SOTA_REF:10>W7W/KG-001", "", StringComparison.Ordinal);
        Assert.Equal(1u, engine.ImportAdif(Encoding.UTF8.GetBytes(update), true).RecordsUpdated);
        var changed = Assert.IsType<QsoRecord>(engine.GetQso(id));
        Assert.Equal(["US-0001", "US-0002", "US-0003"], changed.PotaRefs.ToArray());
        Assert.Equal("W7W/KG-001", changed.MySotaRef);
        edited.PotaRefs.Add("INVALID");
        Assert.Throws<InvalidOperationException>(() => engine.UpdateQso(new UpdateQsoRequest { Qso = edited }));
    }

    [Fact]
    public async Task LegacyReferencesMigrateOnReadAndStayClearedOnRestart()
    {
        var builder = new SqliteStorageBuilder().Path(Path.Combine(Path.GetTempPath(), $"qsoripper-activity-{Guid.NewGuid():N}", "test.db"));
        var legacy = ManagedAdifCodec.ParseAdiQsos(Fixture())[0];
        legacy.MyPotaRefs.Clear();
        legacy.ClearMySotaRef();
        legacy.ExtraFields["MY_POTA_REF"] = "K-1234,us-0001";
        legacy.ExtraFields["SOTA_REF"] = "G/LD-003";
        using (var storage = builder.Build())
        {
            await storage.Logbook.InsertQsoAsync(legacy);
        }
        using (var storage = builder.Build())
        {
            var saved = Assert.IsType<QsoRecord>(await storage.Logbook.GetQsoAsync(legacy.LocalId));
            Assert.Equal(["K-1234", "US-0001"], saved.MyPotaRefs.ToArray());
            Assert.Equal("G/LD-003", saved.SotaRef);
            Assert.DoesNotContain("MY_POTA_REF", saved.ExtraFields.Keys);
            var change = saved.Clone();
            change.MyPotaRefs.Clear();
            Assert.True(await storage.Logbook.UpdateQsoIfUnchangedAsync(saved, change));
        }
        using var reopened = builder.Build();
        Assert.Empty((await reopened.Logbook.GetQsoAsync(legacy.LocalId))!.MyPotaRefs);
    }

    [Fact]
    public void PreserveMalformedShadowsAndEmitEachTagOnce()
    {
        var qso = new QsoRecord
        {
            MySotaRef = "G/LD-003",
            MyPotaRefs = { "US-4321" },
            ExtraFields =
            {
                ["pota_ref"] = "US-0002",
                ["POTA_REF"] = "US-0001",
                ["MY_POTA_REF"] = " US-4321,, ",
                ["MY_SOTA_REF"] = "bad",
                ["sota_ref"] = "duplicate",
                ["SOTA_REF"] = "unknown",
            },
        };
        ActivityReferences.Normalize(qso);
        Assert.Equal("US-0001", Assert.Single(qso.PotaRefs));
        Assert.Equal(4, qso.ExtraFields.Count);
        Assert.Equal(" US-4321,, ", qso.ExtraFields["MY_POTA_REF"]);
        Assert.Equal("bad", qso.ExtraFields["MY_SOTA_REF"]);
        var export = Encoding.UTF8.GetString(ManagedAdifCodec.SerializeAdiQsos([qso], false));
        Assert.Contains("<POTA_REF:7>US-0001", export, StringComparison.Ordinal);
        Assert.Contains("<MY_POTA_REF:7>US-4321", export, StringComparison.Ordinal);
        Assert.Contains("<MY_SOTA_REF:8>G/LD-003", export, StringComparison.Ordinal);
        Assert.Contains("<SOTA_REF:7>unknown", export, StringComparison.Ordinal);
        foreach (string tag in new[] { "POTA_REF", "MY_POTA_REF", "SOTA_REF", "MY_SOTA_REF" })
        {
            Assert.Equal(2, export.ToUpperInvariant().Split($"<{tag}:", StringSplitOptions.None).Length);
        }
    }

    [Fact]
    public void DirectValuesKeepOrderAndMergeIndependently()
    {
        var original = new QsoRecord { LocalId = "test-qso", WorkedCallsign = "W1ACT" };
        var changed = original.Clone();
        changed.PotaRefs.AddRange([" k-0059 ", "K-0059", "k-0059@us-ca"]);
        changed.MySotaRef = " g/ld-003 ";
        ActivityReferences.Normalize(changed);
        Assert.Equal(["K-0059", "K-0059@US-CA"], changed.PotaRefs.ToArray());
        Assert.Equal("G/LD-003", changed.MySotaRef);
        Assert.Null(ActivityReferences.ValidationError(changed));
        var current = original.Clone();
        current.MyPotaRefs.Add("US-4321");
        var merged = ManagedQsoMerge.Merge(original, changed, current);
        Assert.Equal(changed.PotaRefs, merged.PotaRefs);
        Assert.Equal(current.MyPotaRefs, merged.MyPotaRefs);
        current.WorkedCallsign = "W1NEW";
        Assert.Throws<QsoMergeConflictException>(() => ManagedQsoMerge.Merge(original, changed, current));
        var reversed = changed.Clone();
        reversed.PotaRefs.Clear();
        reversed.PotaRefs.AddRange(changed.PotaRefs.Reverse());
        Assert.NotEqual(CanonicalQsoDigest.Compute(changed, false, false), CanonicalQsoDigest.Compute(reversed, false, false));
    }

    [Fact]
    public void ValidateAdifReferenceShapes()
    {
        Assert.True(ActivityReferences.IsPark("AB12-12345@GB-A12"));
        Assert.True(ActivityReferences.IsSummit("3B8/MU-001"));
        foreach (string bad in new[] { "US-123", "P-0001@", "K-1000@US", "K-0234@1S-AB", "K-0059@US-A@A", "K-00000x", "ABCD5-0001", "K-1٢34" })
        {
            Assert.False(ActivityReferences.IsPark(bad));
            Assert.NotNull(ActivityReferences.ValidationError(new QsoRecord { MyPotaRefs = { bad } }));
        }
        foreach (string bad in new[] { "G/LD-0", "G/L D-001", "/LD-010", "G/-010", "G/LD001", "G/LD-0A1" })
        {
            Assert.False(ActivityReferences.IsSummit(bad));
            Assert.NotNull(ActivityReferences.ValidationError(new QsoRecord { MySotaRef = bad }));
            Assert.NotNull(ActivityReferences.ValidationError(new QsoRecord { SotaRef = bad }));
        }
    }
}
