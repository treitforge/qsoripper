using System.Text;
using System.Text.Json;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Cli;
using QsoRipper.Cli.Commands;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Tests;

public sealed class UploadReviewCommandTests
{
    [Fact]
    public void ListPreservesIdentityAndEscapesAttemptContext()
    {
        var response = new ListUnresolvedUploadsResponse();
        response.Uploads.Add(new UnresolvedUpload
        {
            LocalId = "q-1",
            Revision = "rev\"1",
            Provider = RemoteUploadProvider.Qrz,
            State = UnresolvedUploadState.Unknown,
            AttemptedQso = new QsoRecord
            {
                WorkedCallsign = "W1ABC",
                Band = Band._20M,
                Mode = Mode.Ft8,
                FrequencyHz = 14_074_123,
                UtcTimestamp = Timestamp.FromDateTime(DateTime.UnixEpoch),
            },
        });
        using var stream = new MemoryStream();
        UploadReviewCommand.WriteList(stream, "book-1", response);
        using var document = JsonDocument.Parse(stream.ToArray());
        var item = Assert.Single(document.RootElement.EnumerateArray());
        Assert.Equal("book-1", item.GetProperty("logbookId").GetString());
        Assert.Equal("rev\"1", item.GetProperty("revision").GetString());
        Assert.Equal("qrz", item.GetProperty("provider").GetString());
        Assert.Equal("unknown", item.GetProperty("state").GetString());
        Assert.Equal("20M", item.GetProperty("band").GetString());
        Assert.Equal("FT8", item.GetProperty("mode").GetString());
        Assert.Equal(14_074_123UL, item.GetProperty("frequencyHz").GetUInt64());
    }

    [Fact]
    public void ResolutionRequiresTheVerifiedQrzIdOnlyWhenNeeded()
    {
        var request = UploadReviewCommand.ParseRequest(["book", "qso", "qrz", "revision", "uploaded", "--logid-stdin"]);
        Assert.Equal(UploadReconciliationAction.AlreadyUploaded, request.Action);
        Assert.Equal("revision", request.ExpectedRevision);
        Assert.Throws<FormatException>(() => UploadReviewCommand.ParseRequest(["book", "qso", "qrz", "revision", "uploaded"]));
        Assert.Throws<FormatException>(() => UploadReviewCommand.ParseRequest(["book", "qso", "lotw", "revision", "uploaded", "--logid-stdin"]));
        Assert.Equal(UploadReconciliationAction.VerifiedNotUploadedAllowRetry,
            UploadReviewCommand.ParseRequest(["book", "qso", "lotw", "revision", "not-uploaded"]).Action);
    }

    [Fact]
    public void ArgumentParserKeepsOpaqueRevisionAndInputFlag()
    {
        var parsed = CliArgumentParser.Parse(["upload-review-resolve", "book", "qso", "qrz", "rev-AbC", "uploaded", "--logid-stdin"]);
        Assert.Equal("upload-review-resolve", parsed.Command);
        var request = UploadReviewCommand.ParseRequest(parsed.RemainingArgs);
        Assert.Equal("rev-AbC", request.ExpectedRevision);
        Assert.Equal("book", request.ExpectedLogbookId);
    }

    [Theory]
    [InlineData("QSU1\n3\nabc", "abc")]
    [InlineData("QSU1\n3\n✓", "✓")]
    public async Task ReadLogIdUsesFramedUtf8(string frame, string expected)
    {
        using var input = new MemoryStream(Encoding.UTF8.GetBytes(frame));
        Assert.Equal(expected, await UploadReviewCommand.ReadLogIdAsync(input));
    }

    [Theory]
    [InlineData("QSU1\n3\nab")]
    [InlineData("QSU1\n3\nabcx")]
    [InlineData("QSU1\n0\n")]
    [InlineData("QSU2\n3\nabc")]
    public async Task ReadLogIdRejectsInvalidFrames(string frame)
    {
        using var input = new MemoryStream(Encoding.UTF8.GetBytes(frame));
        await Assert.ThrowsAsync<FormatException>(() => UploadReviewCommand.ReadLogIdAsync(input));
    }
}
