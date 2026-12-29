using System.Reflection;
using Google.Protobuf.Reflection;
using QsoRipper.Domain;

namespace QsoRipper.DebugHost.Utilities;

internal static class ProtoEnumDisplay
{
    public static string ForBand(Band band) => FormatEnumValue(band, "BAND");

    public static string ForMode(Mode mode) => FormatEnumValue(mode, "MODE");

    public static string ForSpotSource(SpotSource source) => source switch
    {
        SpotSource.DxCluster => "DX cluster",
        SpotSource.DxWeb => "DX web",
        _ => FormatEnumValue(source, "SPOT_SOURCE"),
    };

    public static string ForFeedStatus(SpotFeedStatus status) => FormatEnumValue(status, "SPOT_FEED_STATUS");

    private static string FormatEnumValue<TEnum>(TEnum value, string prefix)
        where TEnum : struct, Enum
    {
        var field = typeof(TEnum).GetField(value.ToString());
        var originalName = field?.GetCustomAttribute<OriginalNameAttribute>()?.Name ?? value.ToString().ToUpperInvariant();

        if (originalName.StartsWith(prefix + "_", StringComparison.Ordinal))
        {
            originalName = originalName[(prefix.Length + 1)..];
        }

        return originalName.Replace('_', '.');
    }
}
