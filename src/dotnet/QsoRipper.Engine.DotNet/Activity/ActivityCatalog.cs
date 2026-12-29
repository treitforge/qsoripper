using QsoRipper.Domain;

namespace QsoRipper.Engine.DotNet;

internal sealed class ActivityCatalog : IDisposable
{
    internal ActivityCache Parks { get; }
    internal ActivityCache Summits { get; }
    internal SemaphoreSlim Queries { get; } = new(4, 4);

    internal ActivityCatalog(ActivityCache parks, ActivityCache summits)
    {
        Parks = parks;
        Summits = summits;
    }

    internal ActivityCatalog(string configPath)
    {
        var directory = Environment.GetEnvironmentVariable("QSORIPPER_ACTIVITY_CACHE_DIR");
        if (string.IsNullOrEmpty(directory))
        {
            directory = Path.Combine(Path.GetDirectoryName(configPath) ?? "", "activity-catalog");
        }
        Parks = new(ActivityProgram.Pota, directory, Environment.GetEnvironmentVariable("QSORIPPER_POTA_CATALOG_FILE"));
        Summits = new(ActivityProgram.Sota, directory, Environment.GetEnvironmentVariable("QSORIPPER_SOTA_CATALOG_FILE"));
    }

    public void Dispose() => Queries.Dispose();
}
