using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;

namespace QsoRipper.Engine.DotNet.Tests;

public sealed class CanonicalQsoDigestTests
{
    [Fact]
    public void CrossEngineVectorMatches()
    {
        var qso = new QsoRecord
        {
            WorkedCallsign = "W1AW/8",
            WorkedCqZone = 0,
            UtcTimestamp = new Timestamp { Seconds = -1, Nanos = 123 },
            StationSnapshot = new StationSnapshot { ProfileName = "東京" },
            RstSent = new RstReport { Raw = "-10" },
        };
        qso.ExtraFields["A"] = "";
        qso.ExtraFields["B"] = "01234567890123456789";
        qso.ExtraFields["Z"] = "line\n二";

        Assert.Equal("d10eea0fedc801cb3d45ff05977477693bf9ce8aebe8cacd216a2dd168e5ffb4",
            Convert.ToHexStringLower(CanonicalQsoDigest.Compute(qso, true, false)));
    }

    [Fact]
    public void EquivalentMapsHaveSameDigestRegardlessOfInsertionOrder()
    {
        var first = new QsoRecord { WorkedCallsign = "K1TEST" };
        first.ExtraFields.Add("APP_B", "line one\nline two");
        first.ExtraFields.Add("APP_A", "");
        var second = new QsoRecord { WorkedCallsign = "K1TEST" };
        second.ExtraFields.Add("APP_A", "");
        second.ExtraFields.Add("APP_B", "line one\nline two");

        Assert.Equal(CanonicalQsoDigest.Compute(first, false, true), CanonicalQsoDigest.Compute(second, false, true));
    }

    [Fact]
    public void OptionalPresenceAndSyncFlagsChangeDigest()
    {
        var absent = new QsoRecord { WorkedCallsign = "K1TEST" };
        var present = absent.Clone();
        present.WorkedCqZone = 0;

        Assert.NotEqual(CanonicalQsoDigest.Compute(absent, false, false), CanonicalQsoDigest.Compute(present, false, false));
        Assert.NotEqual(CanonicalQsoDigest.Compute(absent, false, false), CanonicalQsoDigest.Compute(absent, true, false));
    }
}
