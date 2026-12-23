using System.Text;
using Google.Protobuf;
using QsoRipper.Cli.Commands;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Tests;

public sealed class StructuredQsoInputTests
{
    [Fact]
    public async Task ReadsExactBaselineAndMultilineFields()
    {
        var baseQso = new QsoRecord { LocalId = "q1", WorkedCallsign = "K1TEST" };
        baseQso.ExtraFields["APP_ORIGINAL"] = " original\nvalue ";
        var json = JsonFormatter.Default.Format(baseQso);
        using var input = Frame(json, [("APP_A", " line1\r\nline2=✓ "), ("APP_EMPTY", "")]);

        var parsed = await StructuredQsoInput.ReadAsync(input, requireBase: true);

        Assert.Equal(baseQso, parsed.BaseQso);
        Assert.True(parsed.ReplaceExtraFields);
        Assert.Equal(" line1\r\nline2=✓ ", parsed.ExtraFields["APP_A"]);
        Assert.Equal("", parsed.ExtraFields["APP_EMPTY"]);
    }

    [Fact]
    public async Task SnapshotOutputRoundTripsUtf8AndEmbeddedNul()
    {
        var original = new QsoRecord { LocalId = "q1", WorkedCallsign = "K1TEST" };
        original.ExtraFields["APP_A"] = "✓\0line\r\nnext";
        using var output = new MemoryStream();
        await StructuredQsoInput.WriteSnapshotAsync(output, original);
        output.Position = 0;
        var parsed = await StructuredQsoInput.ReadAsync(output, requireBase: true);
        Assert.Equal(original, parsed.BaseQso);
        Assert.Equal(original.ExtraFields["APP_A"], parsed.ExtraFields["APP_A"]);
    }

    [Fact]
    public async Task RejectsDuplicateKeysWithoutLosingBaseline()
    {
        var baseline = JsonFormatter.Default.Format(new QsoRecord { LocalId = "q1" });
        using var input = Frame(baseline, [("APP_A", "one"), ("APP_A", "two")]);
        await Assert.ThrowsAsync<FormatException>(() => StructuredQsoInput.ReadAsync(input, requireBase: true));
    }

    [Fact]
    public async Task PreservesLegacyKeysAndCaseDistinctEntries()
    {
        var baseline = JsonFormatter.Default.Format(new QsoRecord { LocalId = "q1" });
        using var input = Frame(baseline, [("OLD KEY=1", "before"), ("APP_A", "one"), ("app_a", "two"), ("", "empty")]);
        var parsed = await StructuredQsoInput.ReadAsync(input, requireBase: true);
        Assert.Equal("before", parsed.ExtraFields["OLD KEY=1"]);
        Assert.Equal("one", parsed.ExtraFields["APP_A"]);
        Assert.Equal("two", parsed.ExtraFields["app_a"]);
        Assert.Equal("empty", parsed.ExtraFields[""]);
    }

    [Fact]
    public void ProtectedUpdateUsesOriginalSnapshotAndPreservesUnchangedFields()
    {
        var original = new QsoRecord { LocalId = "q1", WorkedCallsign = "K1TEST", WorkedGrid = "CN87" };
        original.ExtraFields["APP_A"] = " before\nvalue ";
        var input = new StructuredQsoInput(original, true, new Dictionary<string, string> { ["APP_A"] = " after\nvalue " });

        var ok = UpdateQsoCommand.TryBuildProtectedUpdate("q1", ["--comment", "changed"], input,
            out var request, out var enrich, out var error);

        Assert.True(ok, error);
        Assert.False(enrich);
        Assert.Equal("CN87", request!.BaseQso.WorkedGrid);
        Assert.Equal(" before\nvalue ", request.BaseQso.ExtraFields["APP_A"]);
        Assert.Equal(" after\nvalue ", request.Qso.ExtraFields["APP_A"]);
        Assert.Equal("changed", request.Qso.Comment);
        Assert.Equal(" before\nvalue ", original.ExtraFields["APP_A"]);
    }

    [Fact]
    public void ProtectedUpdateRejectsWrongRecordIdentity()
    {
        var input = new StructuredQsoInput(new QsoRecord { LocalId = "different" }, false, []);
        var ok = UpdateQsoCommand.TryBuildProtectedUpdate("q1", ["--comment", "changed"], input,
            out _, out _, out var error);
        Assert.False(ok);
        Assert.Contains("baseline", error, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task ResolutionFrameCarriesReviewedSnapshotAndGroupChoices()
    {
        var original = new QsoRecord { LocalId = "q1", WorkedCallsign = "K1TEST" };
        var conflict = new QsoMergeConflict { CurrentQso = new QsoRecord { LocalId = "q1", Comment = "current" } };
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "comment" } });
        using var input = Frame(JsonFormatter.Default.Format(original), [], conflict, ["mine"]);
        var parsed = await StructuredQsoInput.ReadAsync(input, requireBase: true);
        var ok = UpdateQsoCommand.TryBuildProtectedUpdate("q1", ["--comment", "mine"], parsed,
            out var request, out _, out var error);
        Assert.True(ok, error);
        Assert.Equal("current", request!.ResolutionCurrent.Comment);
        Assert.Equal(QsoMergeChoice.Draft, Assert.Single(request.Resolutions).Choice);
        Assert.Equal("comment", Assert.Single(request.Resolutions[0].Group.FieldPaths));
    }

    [Fact]
    public async Task ResolutionFrameRejectsMissingChoices()
    {
        var original = new QsoRecord { LocalId = "q1" };
        var conflict = new QsoMergeConflict { CurrentQso = original.Clone() };
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "comment" } });
        using var input = Frame(JsonFormatter.Default.Format(original), [], conflict, []);
        await Assert.ThrowsAsync<FormatException>(() => StructuredQsoInput.ReadAsync(input, requireBase: true));
    }

    [Fact]
    public void ProtectedResponseFailsClosedWhenResultIsMissing()
    {
        using var output = new StringWriter();
        using var errors = new StringWriter();
        var code = UpdateQsoCommand.ReportProtectedResult("q1", new MergeQsoUpdateResponse(), output, errors);
        Assert.Equal(1, code);
        Assert.DoesNotContain("Updated QSO", output.ToString(), StringComparison.Ordinal);
    }

    [Fact]
    public void ProtectedResponseExposesConflictsWithoutReportingSuccess()
    {
        using var output = new StringWriter();
        using var errors = new StringWriter();
        var conflict = new QsoMergeConflict { CurrentQso = new QsoRecord { LocalId = "q1", Comment = "their value" } };
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "comment" } });
        var baseline = new QsoRecord { LocalId = "q1" };
        var draft = new QsoRecord { LocalId = "q1", Comment = "my value" };
        var code = UpdateQsoCommand.ReportProtectedResult("q1", new MergeQsoUpdateResponse { Conflict = conflict }, output, errors, baseline, draft);
        Assert.Equal(2, code);
        Assert.Contains("\"conflict\"", output.ToString(), StringComparison.Ordinal);
        Assert.Contains("their value", output.ToString(), StringComparison.Ordinal);
        Assert.Contains("my value", output.ToString(), StringComparison.Ordinal);
        Assert.Contains("(not set)", output.ToString(), StringComparison.Ordinal);
        Assert.DoesNotContain("Updated QSO", output.ToString(), StringComparison.Ordinal);
    }

    [Theory]
    [InlineData("QSR1\n1\n")] // truncated baseline
    [InlineData("QSR1\n0\nK\n")] // new contacts must explicitly supply a map
    [InlineData("QSR2\n0\nR\n0\n")]
    [InlineData("QSR1\n0\nR\n4097\n")]
    public async Task RejectsMalformedOrOversizedFrames(string frame)
    {
        using var input = new MemoryStream(Encoding.UTF8.GetBytes(frame));
        await Assert.ThrowsAsync<FormatException>(() => StructuredQsoInput.ReadAsync(input, requireBase: false));
    }

    private static MemoryStream Frame(string baseline, (string Key, string Value)[] rows,
        QsoMergeConflict? conflict = null, string[]? choices = null)
    {
        var stream = new MemoryStream();
        static void Line(Stream s, string value) => s.Write(Encoding.ASCII.GetBytes(value + "\n"));
        static void Item(Stream s, string value)
        {
            var bytes = Encoding.UTF8.GetBytes(value);
            Line(s, bytes.Length.ToString(System.Globalization.CultureInfo.InvariantCulture));
            s.Write(bytes);
        }
        Line(stream, conflict is null ? "QSR1" : "QSR2");
        Item(stream, baseline);
        Line(stream, "R");
        Line(stream, rows.Length.ToString(System.Globalization.CultureInfo.InvariantCulture));
        foreach (var (key, value) in rows)
        { Item(stream, key); Item(stream, value); }
        if (conflict is not null)
        {
            Item(stream, JsonFormatter.Default.Format(conflict));
            Line(stream, (choices?.Length ?? 0).ToString(System.Globalization.CultureInfo.InvariantCulture));
            foreach (var choice in choices ?? [])
            { Line(stream, choice); }
        }
        stream.Position = 0;
        return stream;
    }
}
