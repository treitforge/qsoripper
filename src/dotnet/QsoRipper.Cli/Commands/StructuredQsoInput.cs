using System.Globalization;
using System.Text;
using Google.Protobuf;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Cli.Commands;

internal sealed record StructuredQsoInput(QsoRecord? BaseQso, bool ReplaceExtraFields, Dictionary<string, string> ExtraFields,
    QsoMergeConflict? ReviewedConflict = null, IReadOnlyList<QsoMergeChoice>? Choices = null)
{
    private const int MaxBytes = 4 * 1024 * 1024;
    private const int MaxFields = 4096;
    private static readonly UTF8Encoding StrictUtf8 = new(false, true);

    public static async Task WriteSnapshotAsync(Stream output, QsoRecord qso)
    {
        using var buffer = new MemoryStream();
        void WriteLine(string value) => buffer.Write(Encoding.ASCII.GetBytes(value + "\n"));
        void WriteItem(string value)
        {
            var bytes = StrictUtf8.GetBytes(value);
            WriteLine(bytes.Length.ToString(CultureInfo.InvariantCulture));
            buffer.Write(bytes);
        }
        if (qso.ExtraFields.Count > MaxFields)
        {
            throw new FormatException("QSO has too many extra fields for this editor.");
        }
        WriteLine("QSR1");
        WriteItem(JsonFormatter.Default.Format(qso));
        WriteLine("R");
        WriteLine(qso.ExtraFields.Count.ToString(CultureInfo.InvariantCulture));
        foreach (var field in qso.ExtraFields.OrderBy(static field => field.Key, StringComparer.Ordinal))
        {
            WriteItem(field.Key);
            WriteItem(field.Value);
        }
        if (buffer.Length > MaxBytes)
        {
            throw new FormatException("QSO is too large for this editor.");
        }
        buffer.Position = 0;
        await buffer.CopyToAsync(output);
    }

    public static async Task<StructuredQsoInput> ReadAsync(Stream input, bool requireBase)
    {
        using var buffer = new MemoryStream();
        var chunk = new byte[8192];
        int count;
        while ((count = await input.ReadAsync(chunk)) != 0)
        {
            if (buffer.Length + count > MaxBytes)
            { throw new FormatException("Structured input is too large."); }
            buffer.Write(chunk, 0, count);
        }

        var data = buffer.ToArray();
        var position = 0;
        string ReadLine()
        {
            var start = position;
            while (position < data.Length && data[position] != (byte)'\n' && position - start < 16)
            { position++; }
            if (position >= data.Length || data[position] != (byte)'\n')
            { throw new FormatException("Invalid structured input."); }
            var line = Encoding.ASCII.GetString(data, start, position - start);
            position++;
            return line;
        }
        int ReadLength(int max)
        {
            var text = ReadLine();
            if (text.Length == 0 || text.Any(static c => c is < '0' or > '9') ||
                !int.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out var length) || length > max)
            { throw new FormatException("Invalid structured input length."); }
            return length;
        }
        string ReadItem()
        {
            var length = ReadLength(MaxBytes);
            if (length > data.Length - position)
            { throw new FormatException("Incomplete structured input."); }
            string value;
            try
            { value = StrictUtf8.GetString(data, position, length); }
            catch (DecoderFallbackException) { throw new FormatException("Structured input is not valid UTF-8."); }
            position += length;
            return value;
        }

        var version = ReadLine();
        if (version is not ("QSR1" or "QSR2") || (version == "QSR2" && !requireBase))
        { throw new FormatException("Unsupported structured input."); }
        var baseline = ReadItem();
        if (requireBase == (baseline.Length == 0))
        { throw new FormatException("Invalid QSO edit baseline."); }
        QsoRecord? baseQso = null;
        if (requireBase)
        {
            try
            { baseQso = JsonParser.Default.Parse<QsoRecord>(baseline); }
            catch (InvalidJsonException) { throw new FormatException("Invalid QSO edit baseline."); }
        }

        var mode = ReadLine();
        if (mode is not ("K" or "R") || (!requireBase && mode != "R"))
        { throw new FormatException("Invalid extra-field operation."); }
        var fields = new Dictionary<string, string>(StringComparer.Ordinal);
        if (mode == "R")
        {
            var fieldCount = ReadLength(MaxFields);
            for (var i = 0; i < fieldCount; i++)
            {
                var key = ReadItem();
                var value = ReadItem();
                if (!fields.TryAdd(key, value))
                { throw new FormatException("Invalid or duplicate extra-field key."); }
            }
        }
        QsoMergeConflict? conflict = null;
        List<QsoMergeChoice>? choices = null;
        if (version == "QSR2")
        {
            try
            { conflict = JsonParser.Default.Parse<QsoMergeConflict>(ReadItem()); }
            catch (InvalidJsonException) { throw new FormatException("Invalid conflict information."); }
            if (conflict.CurrentQso is null || conflict.Groups.Count == 0 || conflict.Groups.Count > MaxFields)
            { throw new FormatException("Invalid conflict information."); }
            var choiceCount = ReadLength(MaxFields);
            if (choiceCount != conflict.Groups.Count)
            { throw new FormatException("A choice is required for each conflict."); }
            choices = new List<QsoMergeChoice>(choiceCount);
            for (var i = 0; i < choiceCount; i++)
            {
                choices.Add(ReadLine() switch
                {
                    "mine" => QsoMergeChoice.Draft,
                    "theirs" => QsoMergeChoice.Current,
                    _ => throw new FormatException("Invalid conflict choice."),
                });
            }
        }
        if (position != data.Length)
        { throw new FormatException("Unexpected structured input data."); }
        return new StructuredQsoInput(baseQso, mode == "R", fields, conflict, choices);
    }
}
