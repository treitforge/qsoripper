using Grpc.Core;
using Grpc.Net.Client;
using QsoRipper.Services;

namespace QsoRipper.Cli.Commands;

internal static class LotwSyncCommand
{
    public static async Task<int> RunAsync(
        GrpcChannel channel,
        CliArguments arguments,
        CancellationToken cancellationToken)
    {
        var request = Parse(arguments);
        if (request is null)
        {
            Console.Error.WriteLine(CliHelpText.GetCommandHelp("lotw-sync"));
            return 1;
        }

        var client = new LogbookService.LogbookServiceClient(channel);
        using var call = client.SyncWithLotw(request, cancellationToken: cancellationToken);
        return await ConsumeAsync(call.ResponseStream, arguments.JsonOutput, cancellationToken);
    }

    internal static SyncWithLotwRequest? Parse(CliArguments args)
    {
        if (args.Force || args.SkipCache || args.Refresh || args.SetupStatus || args.SetupFromEnv)
        {
            return null;
        }

        // An omitted phase defaults to true in the RPC. A download must never start TQSL.
        var request = new SyncWithLotwRequest { Upload = false, Download = false };
        foreach (var option in args.RemainingArgs)
        {
            switch (option)
            {
                case "--upload" when !request.Upload:
                    request.Upload = true;
                    break;
                case "--download" when !request.Download:
                    request.Download = true;
                    break;
                case "--full" when !request.FullSync:
                    request.FullSync = true;
                    break;
                default:
                    return null;
            }
        }

        return request.Download || (request.Upload && !request.FullSync) ? request : null;
    }

    internal static async Task<int> ConsumeAsync(
        IAsyncStreamReader<SyncWithLotwResponse> stream,
        bool jsonOutput,
        CancellationToken cancellationToken)
    {
        SyncWithLotwResponse? summary = null;
        while (await stream.MoveNext(cancellationToken))
        {
            if (summary is not null)
            {
                Console.Error.WriteLine("The engine sent data after the final LoTW result.");
                return 1;
            }

            if (stream.Current.Complete)
            {
                summary = stream.Current;
            }
        }

        if (summary is null)
        {
            Console.Error.WriteLine("The engine did not send a final LoTW result. Check upload-review-list before you retry.");
            return 1;
        }

        if (jsonOutput)
        {
            JsonOutput.Print(summary);
        }
        else
        {
            Console.WriteLine($"Uploaded {summary.UploadedRecords}, confirmed {summary.ConfirmedRecords}, unmatched {summary.UnmatchedRecords}, conflicts {summary.ConflictRecords}, errors {summary.ErrorRecords}.");
            if (!string.IsNullOrWhiteSpace(summary.Error))
            {
                Console.Error.WriteLine(summary.Error);
            }
        }

        return summary.ErrorRecords == 0 && string.IsNullOrWhiteSpace(summary.Error) ? 0 : 1;
    }
}
