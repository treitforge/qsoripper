using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Globalization;
using System.Linq;
using System.Text.Json;
using CommunityToolkit.Mvvm.ComponentModel;
using Google.Protobuf;
using Google.Protobuf.Reflection;
using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Gui.ViewModels;

internal sealed record QsoConflictResolutionResult(
    QsoRecord CurrentQso,
    IReadOnlyList<QsoMergeResolution> Resolutions);

internal sealed class QsoConflictResolutionViewModel : ObservableObject
{
    private static readonly HashSet<int> EngineFields =
        [1, 2, 3, 10, 17, 32, 33, 70, 71, 72, 73, 74, 118, 119, 120, 121, 122];

    private readonly QsoRecord _current;
    private readonly ObservableCollection<QsoConflictResolutionGroup> _groups = [];

    public QsoConflictResolutionViewModel(QsoRecord original, QsoRecord draft, QsoMergeConflict conflict)
    {
        ArgumentNullException.ThrowIfNull(original);
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(conflict);
        if (conflict.CurrentQso is null || string.IsNullOrEmpty(original.LocalId) ||
            original.LocalId != draft.LocalId || original.LocalId != conflict.CurrentQso.LocalId ||
            conflict.Groups.Count == 0)
        {
            throw new ArgumentException("The conflict does not match the edited QSO.", nameof(conflict));
        }

        _current = conflict.CurrentQso.Clone();
        Groups = new ReadOnlyObservableCollection<QsoConflictResolutionGroup>(_groups);
        var seenFields = new HashSet<string>(StringComparer.Ordinal);
        var seenKeys = new HashSet<string>(StringComparer.Ordinal);
        foreach (var group in conflict.Groups)
        {
            if (group.FieldPaths.Count == 0 && group.ExtraFieldKeys.Count == 0)
            {
                throw new ArgumentException("A conflict group has no fields.", nameof(conflict));
            }

            var fields = new List<FieldDescriptor>();
            if (group.ExtraFieldKeys.Count > 0 &&
                (group.FieldPaths.Count != 1 || group.FieldPaths[0] != "extra_fields"))
            {
                throw new ArgumentException("The conflict contains an invalid extra field group.", nameof(conflict));
            }
            foreach (var path in group.FieldPaths)
            {
                if (path == "extra_fields" && group.ExtraFieldKeys.Count > 0)
                {
                    continue;
                }
                var field = QsoRecord.Descriptor.FindFieldByName(path);
                if (field is null || field.IsMap || field.IsRepeated || EngineFields.Contains(field.FieldNumber) ||
                    !seenFields.Add(path))
                {
                    throw new ArgumentException("The conflict contains an unsupported field.", nameof(conflict));
                }
                fields.Add(field);
            }

            foreach (var key in group.ExtraFieldKeys)
            {
                if (!seenKeys.Add(key))
                {
                    throw new ArgumentException("The conflict contains an invalid extra field.", nameof(conflict));
                }
            }

            var item = new QsoConflictResolutionGroup(group, fields, original, _current, draft);
            item.PropertyChanged += (_, _) => OnPropertyChanged(nameof(CanResolve));
            _groups.Add(item);
        }
    }

    public ReadOnlyObservableCollection<QsoConflictResolutionGroup> Groups { get; }

    public bool CanResolve => Groups.Count > 0 && Groups.All(group => group.ChoiceIndex is 0 or 1);

    public QsoConflictResolutionResult BuildResult()
    {
        if (!CanResolve)
        {
            throw new InvalidOperationException("Choose a value for each conflict.");
        }

        return new QsoConflictResolutionResult(
            _current.Clone(),
            Groups.Select(group => new QsoMergeResolution
            {
                Group = group.CopyGroup(),
                Choice = group.ChoiceIndex == 0 ? QsoMergeChoice.Draft : QsoMergeChoice.Current,
            }).ToArray());
    }
}

internal sealed class QsoConflictResolutionGroup : ObservableObject
{
    private readonly QsoMergeConflictGroup _group;
    private int _choiceIndex = -1;

    public QsoConflictResolutionGroup(QsoMergeConflictGroup group, IReadOnlyList<FieldDescriptor> fields,
        QsoRecord original, QsoRecord current, QsoRecord draft)
    {
        _group = group.Clone();
        Label = string.Join(", ", group.FieldPaths.Concat(group.ExtraFieldKeys.Select(key =>
            key.Length == 0 ? "Extra: (empty key)" : $"Extra: {key}")));
        OriginalText = FormatValues(fields, group.ExtraFieldKeys, original);
        CurrentText = FormatValues(fields, group.ExtraFieldKeys, current);
        DraftText = FormatValues(fields, group.ExtraFieldKeys, draft);
    }

    public string Label { get; }
    public string OriginalText { get; }
    public string CurrentText { get; }
    public string DraftText { get; }

    // Index -1 forces an explicit operator choice.
    public int ChoiceIndex
    {
        get => _choiceIndex;
        set => SetProperty(ref _choiceIndex, value);
    }

    internal QsoMergeConflictGroup CopyGroup() => _group.Clone();

    private static string FormatValues(IReadOnlyList<FieldDescriptor> fields, IEnumerable<string> keys, QsoRecord qso)
    {
        var lines = new List<string>();
        foreach (var field in fields)
        {
            string value = field.HasPresence && !field.Accessor.HasValue(qso)
                ? "(not set)"
                : FormatValue(field.Accessor.GetValue(qso));
            lines.Add($"{field.Name}: {value}");
        }
        foreach (var key in keys)
        {
            string value = qso.ExtraFields.TryGetValue(key, out var text)
                ? JsonSerializer.Serialize(text)
                : "(not set)";
            lines.Add($"{key}: {value}");
        }
        return string.Join(Environment.NewLine, lines);
    }

    private static string FormatValue(object value) => value switch
    {
        string text => JsonSerializer.Serialize(text),
        IMessage message => JsonFormatter.Default.Format(message),
        IFormattable formattable => formattable.ToString(null, CultureInfo.InvariantCulture),
        _ => value.ToString() ?? string.Empty,
    };
}
