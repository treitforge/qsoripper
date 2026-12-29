using Google.Protobuf;
using Google.Protobuf.Reflection;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

/// <summary>Combines independent changes to a QSO against its original record.</summary>
internal static class ManagedQsoMerge
{
    private static readonly HashSet<int> EngineFields =
        [1, 2, 3, 10, 17, 32, 33, 70, 71, 72, 73, 74, 118, 119, 120, 121, 122, 137];
    private static readonly int[][] CoupledFields =
    [
        [13, 116, 15], // band and transmit frequency
        [14, 16], // mode and submode
        [105, 117, 104], // receive band and frequency
        [12, 18], // start and end
    ];
    private static readonly int[] WorkedDetails =
        [38, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 58, 59, 100, 101, 102, 103, 134, 136];

    internal sealed record Analysis(QsoRecord Merged, List<QsoMergeConflictGroup> Groups);

    public static Analysis Analyze(QsoRecord original, QsoRecord desired, QsoRecord current)
    {
        if (string.IsNullOrWhiteSpace(original.LocalId) ||
            !string.Equals(original.LocalId, desired.LocalId, StringComparison.Ordinal) ||
            !string.Equals(original.LocalId, current.LocalId, StringComparison.Ordinal))
        {
            throw new ArgumentException("The original and edited QSO IDs must match.");
        }

        var fields = QsoRecord.Descriptor.Fields.InFieldNumberOrder().ToDictionary(f => f.FieldNumber);
        var result = current.Clone();
        var conflicts = new List<QsoMergeConflictGroup>();
        var grouped = new HashSet<int>();
        foreach (var numbers in CoupledFields)
        {
            var group = numbers.Select(number => fields[number]).ToArray();
            grouped.UnionWith(numbers);
            MergeGroup(group, original, desired, current, result, conflicts);
        }

        var call = fields[11];
        bool editedCall = !Same(call, original, desired);
        bool currentCallChanged = !Same(call, original, current);
        bool editedDetails = WorkedDetails.Any(number => !Same(fields[number], original, desired));
        bool currentDetailsChanged = WorkedDetails.Any(number => !Same(fields[number], original, current));
        bool stationConflict = !Same(call, desired, current) &&
            ((editedCall && currentDetailsChanged) || (currentCallChanged && editedDetails));
        if (stationConflict)
        {
            int[] stationFields = [11, .. WorkedDetails];
            var group = new QsoMergeConflictGroup();
            group.FieldPaths.Add(stationFields.Select(number => fields[number].Name));
            conflicts.Add(group);
            grouped.UnionWith(stationFields);
        }

        foreach (var field in fields.Values)
        {
            if (EngineFields.Contains(field.FieldNumber) || grouped.Contains(field.FieldNumber) || field.FieldNumber == 80)
            {
                continue;
            }

            MergeGroup([field], original, desired, current, result, conflicts);
        }
        MergeExtraFields(original, desired, current, result, conflicts);
        conflicts.Sort(CompareGroups);
        return new Analysis(result, conflicts);
    }

    public static QsoRecord Merge(QsoRecord original, QsoRecord desired, QsoRecord current)
    {
        var analysis = Analyze(original, desired, current);
        if (analysis.Groups.Count != 0)
        {
            throw new QsoMergeConflictException("The QSO changed in another client.");
        }
        return analysis.Merged;
    }

    public static QsoRecord Resolve(Analysis analysis, QsoRecord desired, IEnumerable<QsoMergeResolution> resolutions)
    {
        var remaining = new List<QsoMergeConflictGroup>(analysis.Groups);
        var fields = QsoRecord.Descriptor.Fields.InFieldNumberOrder().ToDictionary(f => f.Name, StringComparer.Ordinal);
        foreach (var resolution in resolutions)
        {
            if (resolution.Group is null || resolution.Choice is not (QsoMergeChoice.Current or QsoMergeChoice.Draft))
            {
                throw new ArgumentException("Each conflict requires a valid choice.");
            }
            int index = remaining.FindIndex(group => group.Equals(resolution.Group));
            if (index < 0)
            {
                throw new ArgumentException("Conflict choices must match the reported groups exactly.");
            }
            remaining.RemoveAt(index);
            if (resolution.Choice == QsoMergeChoice.Current)
            {
                continue;
            }

            foreach (string path in resolution.Group.FieldPaths)
            {
                if (path == "extra_fields")
                {
                    foreach (string key in resolution.Group.ExtraFieldKeys)
                    {
                        if (desired.ExtraFields.TryGetValue(key, out var value))
                        {
                            analysis.Merged.ExtraFields[key] = value;
                        }
                        else
                        {
                            analysis.Merged.ExtraFields.Remove(key);
                        }
                    }
                }
                else
                {
                    CopyField(fields[path], desired, analysis.Merged);
                }
            }
        }
        if (remaining.Count != 0)
        {
            throw new ArgumentException("Every conflict group requires a choice.");
        }
        return analysis.Merged;
    }

    private static void MergeGroup(FieldDescriptor[] fields, QsoRecord original, QsoRecord desired,
        QsoRecord current, QsoRecord result, List<QsoMergeConflictGroup> conflicts)
    {
        if (fields.All(field => Same(field, original, desired)))
        {
            return;
        }

        if (fields.Any(field => !Same(field, original, current)) && fields.Any(field => !Same(field, desired, current)))
        {
            var conflict = new QsoMergeConflictGroup();
            conflict.FieldPaths.Add(fields.Select(field => field.Name));
            conflicts.Add(conflict);
            return;
        }
        foreach (var field in fields)
        {
            CopyField(field, desired, result);
        }
    }

    private static void CopyField(FieldDescriptor field, QsoRecord source, QsoRecord target)
    {
        if (field.IsRepeated)
        {
            var items = (System.Collections.IList)field.Accessor.GetValue(target);
            items.Clear();
            foreach (var item in (System.Collections.IList)field.Accessor.GetValue(source))
            {
                items.Add(item);
            }
            return;
        }
        if (field.HasPresence && !field.Accessor.HasValue(source))
        {
            field.Accessor.Clear(target);
        }
        else
        {
            object value = field.Accessor.GetValue(source);
            if (value is IMessage message)
            {
                value = field.MessageType.Parser.ParseFrom(message.ToByteArray());
            }

            field.Accessor.SetValue(target, value);
        }
    }

    private static bool Same(FieldDescriptor field, QsoRecord left, QsoRecord right)
    {
        if (field.HasPresence && field.Accessor.HasValue(left) != field.Accessor.HasValue(right))
        {
            return false;
        }

        var leftValue = field.Accessor.GetValue(left);
        var rightValue = field.Accessor.GetValue(right);
        if (leftValue is double leftDouble && rightValue is double rightDouble)
        {
            return BitConverter.DoubleToInt64Bits(leftDouble) == BitConverter.DoubleToInt64Bits(rightDouble);
        }
        return leftValue is IMessage leftMessage && rightValue is IMessage rightMessage
            ? QsoRecordEquality.AreMessagesEqual(leftMessage, rightMessage)
            : Equals(leftValue, rightValue);
    }

    private static void MergeExtraFields(QsoRecord original, QsoRecord desired, QsoRecord current,
        QsoRecord result, List<QsoMergeConflictGroup> conflicts)
    {
        foreach (var key in original.ExtraFields.Keys.Union(desired.ExtraFields.Keys, StringComparer.Ordinal))
        {
            bool hadOriginal = original.ExtraFields.TryGetValue(key, out var before);
            bool hasDesired = desired.ExtraFields.TryGetValue(key, out var after);
            if (hadOriginal == hasDesired && (!hadOriginal || before == after))
            {
                continue;
            }

            bool hasCurrent = current.ExtraFields.TryGetValue(key, out var now);
            if ((hadOriginal != hasCurrent || (hadOriginal && before != now)) &&
                (hasDesired != hasCurrent || (hasDesired && after != now)))
            {
                var conflict = new QsoMergeConflictGroup();
                conflict.FieldPaths.Add("extra_fields");
                conflict.ExtraFieldKeys.Add(key);
                conflicts.Add(conflict);
                continue;
            }
            if (hasDesired)
            {
                result.ExtraFields[key] = after!;
            }
            else
            {
                result.ExtraFields.Remove(key);
            }
        }
    }

    private static int CompareGroups(QsoMergeConflictGroup left, QsoMergeConflictGroup right)
    {
        int result = CompareStrings(left.FieldPaths, right.FieldPaths);
        return result != 0 ? result : CompareStrings(left.ExtraFieldKeys, right.ExtraFieldKeys);
    }

    private static int CompareStrings(Google.Protobuf.Collections.RepeatedField<string> left, Google.Protobuf.Collections.RepeatedField<string> right)
    {
        using var a = left.GetEnumerator();
        using var b = right.GetEnumerator();
        while (true)
        {
            bool hasA = a.MoveNext();
            bool hasB = b.MoveNext();
            if (!hasA || !hasB)
            {
                return hasA.CompareTo(hasB);
            }

            int comparison = string.CompareOrdinal(a.Current, b.Current);
            if (comparison != 0)
            {
                return comparison;
            }
        }
    }
}

internal sealed class QsoMergeConflictException : Exception
{
    public QsoMergeConflictException() { }
    public QsoMergeConflictException(string message) : base(message) { }
    public QsoMergeConflictException(string message, Exception innerException) : base(message, innerException) { }
}
