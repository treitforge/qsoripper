using System.Globalization;
using System.Text.Json;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using QsoRipper.Cli.Commands;
using QsoRipper.Domain;
using QsoRipper.Services;
using QsoRipper.Shared.Portable;

namespace QsoRipper.Cli.Tests;

public sealed class ActivationCommandTests
{
    private const string Visit = "79db4341-78da-47d8-98e0-aa6ee49353c1";
    private const string Other = "79db4341-78da-47d8-98e0-aa6ee49353c2";

    [Fact]
    public void StartKeepsThePrimaryParkAndRetryIdentity()
    {
        var args = CliArgumentParser.Parse(["activation", "start", "pota", "us-0015@us-md,US-0002", "us-0002",
            "--notes", "--help", "--operation-id", Other, "--json"]);
        Assert.True(args.JsonOutput);
        Assert.False(CliCommandMetadata.IsCommandHelp(args));
        var request = ActivationCommand.ParseStart(args.RemainingArgs[1], args.RemainingArgs[2..]);
        Assert.Equal(ActivityProgram.Pota, request.Program);
        Assert.Equal(["US-0015@US-MD", "US-0002"], request.References.ToArray());
        Assert.Equal("--help", request.Notes);
        Assert.Equal(Other, request.OperationId);
        var first = ActivationCommand.ParseStart("SOTA", ["w7o/cc-001"]);
        Assert.Equal("W7O/CC-001", Assert.Single(first.References));
        Assert.NotEqual(first.OperationId, ActivationCommand.ParseStart("sota", ["W7O/CC-001"]).OperationId);
    }

    [Theory]
    [InlineData("pota", "US-0001,W7O/CC-001")]
    [InlineData("sota", "W7O/CC-001,US-0001")]
    public void JointVisitPutsSelectedProgramFirst(string primary, string expected)
    {
        var request = ActivationCommand.ParseStart(primary, ["us-0001", "w7o/cc-001"]);
        Assert.Equal(expected, string.Join(',', request.References));
    }

    [Theory]
    [InlineData("sota", "US-0001")]
    [InlineData("sota", "W7O/CC-001,W7O/CC-002")]
    [InlineData("pota", "W7O/CC-001")]
    [InlineData("pota", "US-0001,,US-0002")]
    [InlineData("pota", "US-123")]
    [InlineData("pota", "--notes")]
    [InlineData("pota", "")]
    [InlineData("other", "US-0001")]
    public void RejectsInvalidStartsBeforeAnyRpc(string program, string value)
    {
        Assert.Throws<FormatException>(() => ActivationCommand.ParseStart(program, [value]));
    }

    [Fact]
    public void RejectsInvalidOperationIdsAndLimits()
    {
        Assert.Throws<FormatException>(() => ActivationCommand.ParseStart("pota", ["US-0001", "--operation-id", Guid.Empty.ToString("D")]));
        Assert.Throws<FormatException>(() => ActivationCommand.ParseStart("pota", ["US-0001", "--notes", new string('ü', 2049)]));
        Assert.Throws<FormatException>(() => ActivationCommand.ParseStart("pota", [.. Enumerable.Range(0, 33).Select(n => $"US-{n:D4}")]));
        Assert.Throws<FormatException>(() => ActivationCommand.ParseAssignment(["detach", "qso"]));
        Assert.Throws<FormatException>(() => ActivationCommand.ParseAssignment(["assign", "qso", Visit, "--from", "bad"]));
        Assert.Throws<FormatException>(() => ActivationCommand.ParseAssignment(["assign", "qso", Visit, "--force"]));
        Assert.Throws<FormatException>(() => ActivationCommand.ParseExport(["--format", "adif"]));
        Assert.Throws<FormatException>(() => ActivationCommand.ParseExport(["--format", "csv", "--output", "x"]));
        Assert.Equal("out.adi", ActivationCommand.ParseExport(["--format", "ADIF", "--output", "out.adi"]));
    }

    [Fact]
    public void LogAndUpdateKeepAllFourFieldsIndependent()
    {
        string[] args = ["20m", "CW", "--pota-ref", "us-0001,US-0002", "--pota-ref", "US-0003", "--my-pota-ref", "US-0015",
            "--sota-ref", "w7o/cc-001", "--my-sota-ref", "W7O/CC-002"];
        var parsed = CliArgumentParser.Parse(["log", "W1AW", .. args]);
        Assert.Equal(args, parsed.RemainingArgs);
        Assert.True(LogQsoCommand.TryBuildQso("W1AW", args, out var qso, out _, out var error), error);
        Assert.Equal("US-0001,US-0002,US-0003,W7O/CC-001", PortableEntry.Text(qso));
        Assert.Equal("US-0015,W7O/CC-002", PortableEntry.Text(qso, true));
        Assert.False(LogQsoCommand.TryFillLookupGrid(qso!, new() { GridSquare = "CN84FM" }));
        var enrich = false;
        Assert.True(UpdateQsoCommand.TryApplyUpdates(["--pota-ref", "US-0009", "--my-sota-ref", ""], qso!, ref enrich, out error), error);
        Assert.Equal("US-0009,W7O/CC-001", PortableEntry.Text(qso));
        Assert.Equal("US-0015", PortableEntry.Text(qso, true));
        Assert.True(UpdateQsoCommand.TryApplyUpdates(["--pota-ref", "", "--sota-ref", "", "--my-pota-ref", ""], qso!, ref enrich, out error), error);
        Assert.Empty(PortableEntry.Text(qso));
        Assert.Empty(PortableEntry.Text(qso, true));
    }

    [Theory]
    [InlineData("--pota-ref", "US-0001,")]
    [InlineData("--pota-ref", "W7O/CC-001")]
    [InlineData("--sota-ref", "US-0002")]
    [InlineData("--my-pota-ref", "???")]
    [InlineData("--my-sota-ref", "W7O/CC-001 W7O/CC-002")]
    public void WrongProgramAndMalformedReferencesFail(string option, string input)
    {
        Assert.False(LogQsoCommand.TryBuildQso("W1AW", ["20m", "CW", option, input], out _, out _, out var error));
        Assert.Contains(option, error, StringComparison.Ordinal);
        var enrich = false;
        Assert.False(UpdateQsoCommand.TryApplyUpdates([option], new(), ref enrich, out _));
    }

    [Fact]
    public async Task ExportPublishesOnlyACompleteNewFile()
    {
        var temp = Directory.CreateTempSubdirectory();
        try
        {
            var path = Path.Combine(temp.FullName, "visit.adi");
            await Assert.ThrowsAsync<InvalidDataException>(() => ActivityClient.SaveAdifAsync(path, Chunks(true), CancellationToken.None));
            Assert.Empty(temp.EnumerateFiles());
            await ActivityClient.SaveAdifAsync(path, Chunks(false), CancellationToken.None);
            await Assert.ThrowsAsync<IOException>(() => ActivityClient.SaveAdifAsync(path, Chunks(true), CancellationToken.None));
            Assert.Equal("<EOH><CALL:4>W1AW<EOR>", await File.ReadAllTextAsync(path));
        }
        finally
        { temp.Delete(recursive: true); }
    }

    private static async IAsyncEnumerable<ExportActivationAdifResponse> Chunks(bool broken)
    {
        yield return new() { Chunk = new() { Data = ByteString.CopyFromUtf8("<EOH>") } };
        await Task.Yield();
        yield return broken ? new() : new() { Chunk = new() { Data = ByteString.CopyFromUtf8("<CALL:4>W1AW<EOR>") } };
    }

    [Fact]
    public async Task CatalogRefreshReportsFailureEvenWhenTheCacheIsUsable()
    {
        var transport = new VisitCalls();
        var client = new ActivityClient(transport);
        transport.Catalog.LastError = "Source unavailable.";
        foreach (bool json in new[] { false, true })
        {
            Assert.Equal(1, await ActivationCommand.RunAsync(client, ["catalog", "refresh", "pota"], json, CancellationToken.None));
            Assert.Equal(0, await ActivationCommand.RunAsync(client, ["catalog", "status", "pota"], json, CancellationToken.None));
        }
        transport.Catalog.LocationCount = 0;
        Assert.Equal(1, await ActivationCommand.RunAsync(client, ["catalog", "refresh", "pota"], false, CancellationToken.None));
    }

    [Fact]
    public async Task OperatorCommandsUseExactSessionRevisionAndExpectedLink()
    {
        var transport = new VisitCalls();
        var client = new ActivityClient(transport);
        async Task<string> Run(bool json, params string[] args)
        {
            using var output = new StringWriter(CultureInfo.InvariantCulture);
            var original = Console.Out;
            try
            {
                Console.SetOut(output);
                Assert.Equal(0, await ActivationCommand.RunAsync(client, args, json, CancellationToken.None));
                return output.ToString();
            }
            finally
            { Console.SetOut(original); }
        }
        Assert.Contains("US-0001", await Run(false, "start", "pota", "US-0001"), StringComparison.Ordinal);
        Assert.Contains("QSOs: 251", await Run(false, "status"), StringComparison.Ordinal);
        Assert.Contains("US-0001", await Run(false, "list", "--limit", "1", "--offset", "0"), StringComparison.Ordinal);
        Assert.Contains("Acadia", await Run(false, "search", "pota", "Acadia"), StringComparison.Ordinal);
        Assert.Contains("sites", await Run(false, "catalog", "status", "pota"), StringComparison.Ordinal);
        Assert.Contains("POTA", await Run(true, "catalog", "refresh", "pota"), StringComparison.Ordinal);
        using var doc = JsonDocument.Parse(await Run(true, "show", Visit));
        Assert.Equal(Visit, doc.RootElement.GetProperty("session").GetProperty("sessionId").GetString());
        Assert.Equal(251, doc.RootElement.GetProperty("qsos").GetArrayLength());
        Assert.Contains("W1AW/P", await Run(false, "show", Visit), StringComparison.Ordinal);
        await Run(false, "stop");
        await Run(true, "resume", Visit);
        Assert.Contains("Assigned", await Run(false, "assign", "test", Visit, "--from", Other, "--replace-local"), StringComparison.Ordinal);
        Assert.Equal(Other, transport.Link!.ExpectedSessionId);
        Assert.Equal(Visit, transport.Link.SessionId);
        Assert.True(transport.Link.ReplaceLocalReferences);
        Assert.Contains("Detached", await Run(false, "detach", "test", Visit), StringComparison.Ordinal);
        Assert.False(transport.Link.HasSessionId);
        Assert.Equal(Visit, transport.Link.ExpectedSessionId);
        Assert.Equal(1, await ActivationCommand.RunAsync(client, ["list", "--limit", "501"], false, CancellationToken.None));
        Assert.Equal(2, await ActivationCommand.RunAsync(client, ["start", "pota", "US-0002"], false, CancellationToken.None));
    }

    private sealed class VisitCalls : CallInvoker
    {
        private readonly ActivationSession _session = new()
        {
            SessionId = Visit,
            Program = ActivityProgram.Pota,
            Status = ActivationStatus.Active,
            Revision = 4,
            References = { "US-0001" },
            StartedAt = Timestamp.FromDateTime(DateTime.UnixEpoch),
            Notes = "Two parks",
            StationSnapshot = new() { StationCallsign = "W1TEST", ActivityLocation = new() { DisplayName = "Acadia" } },
        };

        internal SetQsoActivationRequest? Link { get; private set; }
        internal ActivityCatalogStatus Catalog { get; } = new() { Program = ActivityProgram.Pota, LocationCount = 2 };

        public override AsyncUnaryCall<TResponse> AsyncUnaryCall<TRequest, TResponse>(Method<TRequest, TResponse> method,
            string? host, CallOptions options, TRequest request)
        {
            if (request is SetQsoActivationRequest assign)
            { Link = assign; }
            object result = request switch
            {
                StartActivationRequest start when start.References[0] == "US-0002" => throw new RpcException(new Status(StatusCode.AlreadyExists, "Active")),
                StartActivationRequest => new StartActivationResponse { Session = _session },
                GetActiveActivationRequest => new GetActiveActivationResponse { Session = _session, QsoCount = 251 },
                GetActivationRequest { SessionId: Visit } => new GetActivationResponse { Session = _session, QsoCount = 251 },
                ListActivationsRequest { Limit: 1, Offset: 0 } => new ListActivationsResponse { Sessions = { _session } },
                StopActivationRequest { SessionId: Visit, ExpectedRevision: 4 } => new StopActivationResponse { Session = _session },
                ResumeActivationRequest { SessionId: Visit, ExpectedRevision: 4 } => new ResumeActivationResponse { Session = _session },
                SetQsoActivationRequest link => new SetQsoActivationResponse { Qso = new() { LocalId = link.LocalId, ActivationSessionId = link.SessionId } },
                SearchActivitiesRequest => new SearchActivitiesResponse { Locations = { _session.StationSnapshot.ActivityLocation } },
                GetActivityCatalogStatusRequest => new GetActivityCatalogStatusResponse { Status = Catalog },
                RefreshActivityCatalogRequest => new RefreshActivityCatalogResponse { Status = Catalog },
                _ => throw new InvalidOperationException(method.Name),
            };
            if (request is SetQsoActivationRequest { HasSessionId: false })
            { ((SetQsoActivationResponse)result).Qso.ClearActivationSessionId(); }
            return new(Task.FromResult((TResponse)result), Task.FromResult(Metadata.Empty), () => Status.DefaultSuccess, () => Metadata.Empty, () => { });
        }

        public override AsyncServerStreamingCall<TResponse> AsyncServerStreamingCall<TRequest, TResponse>(
            Method<TRequest, TResponse> method, string? host, CallOptions options, TRequest request)
        {
            var page = Assert.IsType<ListActivationQsosRequest>(request);
            Assert.Equal(Visit, page.SessionId);
            var rows = Enumerable.Range((int)page.Offset, Math.Min(251 - (int)page.Offset, (int)page.Limit))
                .Select(n => (TResponse)(object)new ListActivationQsosResponse { Qso = new() { LocalId = $"q{n}", WorkedCallsign = "W1AW/P" } });
            return new(new Page<TResponse>(rows), Task.FromResult(Metadata.Empty), () => Status.DefaultSuccess, () => Metadata.Empty, () => { });
        }

        private sealed class Page<T>(IEnumerable<T> rows) : IAsyncStreamReader<T>
        {
            private readonly Queue<T> _records = new(rows);
            public T Current { get; private set; } = default!;
            public Task<bool> MoveNext(CancellationToken cancellationToken)
            {
                if (!_records.TryDequeue(out var value))
                { return Task.FromResult(false); }
                Current = value;
                return Task.FromResult(true);
            }
        }

        public override TResponse BlockingUnaryCall<TRequest, TResponse>(Method<TRequest, TResponse> method, string? host, CallOptions options, TRequest request) =>
            throw new NotSupportedException();
        public override AsyncClientStreamingCall<TRequest, TResponse> AsyncClientStreamingCall<TRequest, TResponse>(Method<TRequest, TResponse> method, string? host, CallOptions options) =>
            throw new NotSupportedException();
        public override AsyncDuplexStreamingCall<TRequest, TResponse> AsyncDuplexStreamingCall<TRequest, TResponse>(Method<TRequest, TResponse> method, string? host, CallOptions options) =>
            throw new NotSupportedException();
    }
}
