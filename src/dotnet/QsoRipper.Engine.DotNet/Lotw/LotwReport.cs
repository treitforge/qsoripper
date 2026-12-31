using System.Globalization;
using QsoRipper.Domain;

namespace QsoRipper.Engine.DotNet.Lotw;

internal sealed record LotwReport(IReadOnlyList<QsoRecord> Confirmations, string? HighWater)
{
    internal static bool ValidWatermark(string? value) =>
        DateTime.TryParseExact(value, "yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture, DateTimeStyles.None, out _);

    public static LotwReport Parse(string text)
    {
        const string invalid = "Incomplete or invalid LoTW confirmation report.";
        var header = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        List<Dictionary<string, string>> records;
        try
        {
            records = ManagedAdifCodec.ParseRecords(text, header);
        }
        catch (InvalidOperationException)
        {
            // Parser messages can contain data from the report.
            throw new InvalidOperationException(invalid);
        }
        var highWater = header.GetValueOrDefault("APP_LOTW_LASTQSL")?.Trim();
        if (!int.TryParse(header.GetValueOrDefault("APP_LOTW_NUMREC")?.Trim(), NumberStyles.None,
                CultureInfo.InvariantCulture, out var expected) || expected != records.Count ||
            (highWater is not null && !ValidWatermark(highWater)))
        {
            throw new InvalidOperationException(invalid);
        }

        var confirmations = new List<QsoRecord>(records.Count);
        foreach (var record in records)
        {
            // The operator can differ from the station that signed the contact.
            record.Remove("OPERATOR");
            if (record.TryGetValue("APP_LOTW_MODE", out var mode))
            {
                record.TryAdd("MODE", mode);
            }
            if (string.IsNullOrWhiteSpace(record.GetValueOrDefault("CALL")) ||
                string.IsNullOrWhiteSpace(record.GetValueOrDefault("QSO_DATE")) ||
                string.IsNullOrWhiteSpace(record.GetValueOrDefault("TIME_ON")) ||
                string.IsNullOrWhiteSpace(record.GetValueOrDefault("BAND")) ||
                string.IsNullOrWhiteSpace(record.GetValueOrDefault("MODE")))
            {
                throw new InvalidOperationException(invalid);
            }
            var confirmation = ManagedAdifCodec.RecordToQso(record);
            if (confirmation.UtcTimestamp is null ||
                (record.ContainsKey("QSL_RCVD") && confirmation.QslReceivedStatus != QslStatus.Yes) ||
                (record.ContainsKey("LOTW_QSL_RCVD") && confirmation.LotwReceivedStatus != QslStatus.Yes) ||
                (record.ContainsKey("QSLRDATE") && confirmation.QslReceivedDate is null) ||
                (record.ContainsKey("LOTW_QSLRDATE") && confirmation.LotwReceivedDate is null))
            {
                throw new InvalidOperationException(invalid);
            }
            confirmations.Add(confirmation);
        }
        return new LotwReport(confirmations, highWater);
    }
}
