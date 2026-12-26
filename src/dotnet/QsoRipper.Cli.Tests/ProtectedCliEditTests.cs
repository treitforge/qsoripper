using System.Buffers.Binary;
using System.Net;
using System.Net.Http.Headers;
using Google.Protobuf;
using Grpc.Net.Client;
using QsoRipper.Cli.Commands;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Tests;

[Collection("ConsoleCapture")]
public sealed class ProtectedCliEditTests
{
    [Theory]
    [InlineData("W1AW/8", null)]
    [InlineData("DX/W1AW", null)]
    [InlineData("W1AW", "FN31")]
    public async Task NewContactUsesLookupGridOnlyForUnambiguousCall(string callsign, string? expectedGrid)
    {
        using var handler = new LogbookHandler();
        using var channel = handler.CreateChannel();
        Assert.Equal(0, await LogQsoCommand.RunAsync(channel, callsign, ["20m", "CW"]));
        Assert.Equal(expectedGrid, handler.Saved!.HasWorkedGrid ? handler.Saved.WorkedGrid : null);
        Assert.Equal("USA", handler.Saved.WorkedCountry);
    }

    [Theory]
    [InlineData("W1AW/P", null)]
    [InlineData("W1AW/M", "EN80")]
    [InlineData("W1AW", "CN87")]
    public async Task EnrichmentKeepsExistingGridAndNeverGuessesPortableGrid(string callsign, string? grid)
    {
        using var handler = new LogbookHandler();
        handler.Original.WorkedCallsign = callsign;
        if (grid is not null)
        {
            handler.Original.WorkedGrid = grid;
        }
        using var channel = handler.CreateChannel();
        Assert.Equal(0, await UpdateQsoCommand.RunAsync(channel, "id", ["--enrich"]));
        Assert.Equal(grid, handler.Saved!.HasWorkedGrid ? handler.Saved.WorkedGrid : null);
        Assert.Equal("USA", handler.Saved.WorkedCountry);
        Assert.Equal(handler.Original, handler.Baseline);
    }

    [Theory]
    [InlineData(0)]
    [InlineData(1)]
    [InlineData(2)]
    public async Task PlainUpdateUsesOriginalRecordAndNeverFallsBackToFullReplacement(int expectedExit)
    {
        using var handler = new LogbookHandler { Conflict = expectedExit == 2, Unsupported = expectedExit == 1 };
        using var channel = handler.CreateChannel();
        int result = await UpdateQsoCommand.RunAsync(channel, "id", ["--comment", "correction"]);
        Assert.Equal(expectedExit, result);
        Assert.False(handler.UnprotectedWrite);
        Assert.Equal(handler.Original, handler.Baseline);
        Assert.Equal("correction", handler.Saved!.Comment);
    }

    [Fact]
    public async Task LostMergeResponseDoesNotTriggerAnUnprotectedRetry()
    {
        using var handler = new LogbookHandler { LostResponse = true };
        using var channel = handler.CreateChannel();
        Assert.Equal(1, await UpdateQsoCommand.RunAsync(channel, "id", ["--comment", "correction", "--enrich"]));
        Assert.Equal(["GetQso", "Lookup", "MergeQsoUpdate"], handler.BoundedCalls);
        Assert.False(handler.UnprotectedWrite);
    }

    [Fact]
    public async Task Win32JsonLookupCannotReturnAnotherCallsignsData()
    {
        using var handler = new LogbookHandler { Echo = "K1OTHER" };
        using var channel = handler.CreateChannel();
        Assert.Equal(1, await LookupCommand.RunAsync(channel, "W1AW", skipCache: false, jsonOutput: true));
    }

    [Fact]
    public async Task LookupForADifferentCallDoesNotChangeTheSavedContact()
    {
        using var handler = new LogbookHandler { Echo = "K1OTHER" };
        using var channel = handler.CreateChannel();
        Assert.Equal(0, await LogQsoCommand.RunAsync(channel, "W1AW", ["20m", "CW"]));
        Assert.False(handler.Saved!.HasWorkedCountry);
        Assert.False(handler.Saved.HasWorkedGrid);
        Assert.Equal(0, await UpdateQsoCommand.RunAsync(channel, "id", ["--comment", "later", "--enrich"]));
        Assert.False(handler.Saved.HasWorkedCountry);
        Assert.False(handler.Saved.HasWorkedGrid);
        Assert.Equal("later", handler.Saved.Comment);
    }

    [Fact]
    public async Task LookupKeepsManualValuesAndExplicitClears()
    {
        using var handler = new LogbookHandler();
        using var channel = handler.CreateChannel();
        Assert.Equal(0, await UpdateQsoCommand.RunAsync(channel, "id", ["--country", "Canada", "--state", "", "--enrich"]));
        Assert.Equal("Canada", handler.Saved!.WorkedCountry);
        Assert.True(handler.Saved.HasWorkedState);
        Assert.Empty(handler.Saved.WorkedState);
        Assert.Equal("FN31", handler.Saved.WorkedGrid);
    }

    [Fact]
    public async Task CabrilloFallbackDoesNotMergeAnotherCallsignsLookup()
    {
        using var handler = new LogbookHandler { Echo = "K1OTHER" };
        using var channel = handler.CreateChannel();
        var conversion = new CabrilloConversionResult([], 1, [], DateTimeOffset.UnixEpoch, DateTimeOffset.UnixEpoch, "");
        int result = await ImportCabrilloCommand.EnrichCompatibleEngineAsync(channel, conversion, CancellationToken.None);
        Assert.Null(handler.Saved);
        Assert.Equal(1, result);
    }

    [Fact]
    public async Task CabrilloFallbackDoesNotGuessPortableGridOrReplaceAConcurrentEdit()
    {
        using var handler = new LogbookHandler { Conflict = true };
        handler.Original.WorkedCallsign = "W1AW/8";
        using var channel = handler.CreateChannel();
        var conversion = new CabrilloConversionResult([], 1, [], DateTimeOffset.UnixEpoch, DateTimeOffset.UnixEpoch, "");
        int result = await ImportCabrilloCommand.EnrichCompatibleEngineAsync(channel, conversion, CancellationToken.None);
        Assert.False(handler.Saved!.HasWorkedGrid);
        Assert.Equal("USA", handler.Saved.WorkedCountry);
        Assert.Equal(handler.Original, handler.Baseline);
        Assert.False(handler.UnprotectedWrite);
        Assert.Contains("MergeQsoUpdate", handler.BoundedCalls);
        Assert.Contains("Lookup", handler.BoundedCalls);
        Assert.NotEqual(0, result);
    }

    [Fact]
    public void ChangedModeOnlyKeepsAnExplicitSubmode()
    {
        var qso = new QsoRecord { Mode = Mode.Mfsk, Submode = "FT4" };
        var enrich = false;
        Assert.True(UpdateQsoCommand.TryApplyUpdates(["--mode", "MFSK"], qso, ref enrich, out _));
        Assert.Equal("FT4", qso.Submode);
        Assert.True(UpdateQsoCommand.TryApplyUpdates(["--mode", "CW"], qso, ref enrich, out _));
        Assert.False(qso.HasSubmode);
        Assert.True(UpdateQsoCommand.TryApplyUpdates(["--submode", "USB", "--mode", "SSB"], qso, ref enrich, out _));
        Assert.Equal("USB", qso.Submode);
    }

    // Exercise the production gRPC clients with synthetic responses and no network connection.
    private sealed class LogbookHandler : HttpMessageHandler
    {
        internal QsoRecord Original { get; } = new() { LocalId = "id", WorkedCallsign = "W1AW", Band = Band._20M, Mode = Mode.Cw };
        internal QsoRecord? Baseline { get; private set; }
        internal QsoRecord? Saved { get; private set; }
        internal bool Conflict { get; init; }
        internal bool Unsupported { get; init; }
        internal bool LostResponse { get; init; }
        internal List<string> BoundedCalls { get; } = [];
        internal string? Echo { get; init; }
        internal bool UnprotectedWrite { get; private set; }

        internal GrpcChannel CreateChannel() => GrpcChannel.ForAddress("http://localhost", new GrpcChannelOptions { HttpHandler = this });

        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            var frame = await request.Content!.ReadAsByteArrayAsync(cancellationToken);
            if (request.Headers.Contains("grpc-timeout"))
            {
                BoundedCalls.Add(request.RequestUri!.Segments[^1]);
            }
            switch (request.RequestUri!.Segments[^1])
            {
                case "GetQso":
                    return Reply(new GetQsoResponse { Qso = Original });
                case "ListQsos":
                    return Reply(new ListQsosResponse { Qso = Original });
                case "Lookup":
                    return Reply(new LookupResponse
                    {
                        Result = new LookupResult
                        {
                            State = LookupState.Found,
                            QueriedCallsign = Echo ?? LookupRequest.Parser.ParseFrom(frame.AsSpan(5)).Callsign,
                            Record = new CallsignRecord { Callsign = "W1AW", GridSquare = "FN31", Country = "USA", State = "CT" },
                        },
                    });
                case "LogQso":
                    Saved = LogQsoRequest.Parser.ParseFrom(frame.AsSpan(5)).Qso;
                    return Reply(new LogQsoResponse { LocalId = "id" });
                case "UpdateQso":
                    UnprotectedWrite = true;
                    Saved = UpdateQsoRequest.Parser.ParseFrom(frame.AsSpan(5)).Qso;
                    return Reply(new UpdateQsoResponse { Success = true });
                case "MergeQsoUpdate":
                    var merge = MergeQsoUpdateRequest.Parser.ParseFrom(frame.AsSpan(5));
                    Baseline = merge.BaseQso;
                    Saved = merge.Qso;
                    if (Unsupported)
                    {
                        return Reply(null);
                    }
                    if (LostResponse)
                    {
                        return Reply(null, "4");
                    }
                    return Reply(Conflict
                        ? new MergeQsoUpdateResponse { Conflict = new QsoMergeConflict { CurrentQso = Original } }
                        : new MergeQsoUpdateResponse { Qso = Saved });
                default:
                    throw new InvalidOperationException("Unexpected RPC.");
            }
        }

        private static HttpResponseMessage Reply(IMessage? message, string errorStatus = "12")
        {
            byte[] frame = [];
            if (message is not null)
            {
                frame = new byte[5 + message.CalculateSize()];
                BinaryPrimitives.WriteInt32BigEndian(frame.AsSpan(1), frame.Length - 5);
                message.WriteTo(frame.AsSpan(5));
            }
            var response = new HttpResponseMessage(HttpStatusCode.OK)
            {
                Version = HttpVersion.Version20,
                Content = new ByteArrayContent(frame),
            };
            response.Content.Headers.ContentType = new MediaTypeHeaderValue("application/grpc");
            response.TrailingHeaders.Add("grpc-status", message is null ? errorStatus : "0");
            return response;
        }
    }
}
