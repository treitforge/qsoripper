using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Input.Raw;
using Avalonia.Threading;
using Avalonia.VisualTree;
using QsoRipper.Domain;
using QsoRipper.Gui;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Gui.Views;
using QsoRipper.Services;

namespace QsoRipper.Gui.Tests;

public sealed class QsoConflictResolutionViewModelTests
{
    [Fact]
    public void ResolvingConflictReturnsExplicitChoicesAndCurrentSnapshot()
    {
        var original = new QsoRecord { LocalId = "one", WorkedCallsign = "K1ABC", Comment = "old" };
        original.ExtraFields["APP_A"] = "old";
        var draft = original.Clone();
        draft.Comment = "mine";
        draft.Notes = "local note";
        draft.ExtraFields.Remove("APP_A");
        var current = original.Clone();
        current.Comment = "theirs";
        current.WorkedGrid = "FN31";
        current.ExtraFields["APP_A"] = "their value";
        var conflict = new QsoMergeConflict { CurrentQso = current };
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "comment" } });
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "extra_fields" }, ExtraFieldKeys = { "APP_A" } });

        var vm = new QsoConflictResolutionViewModel(original, draft, conflict);
        Assert.False(vm.CanResolve);
        vm.Groups[0].ChoiceIndex = 1;
        vm.Groups[1].ChoiceIndex = 0;
        Assert.True(vm.CanResolve);
        var result = vm.BuildResult();

        Assert.Equal("theirs", result.CurrentQso.Comment);
        Assert.Equal("FN31", result.CurrentQso.WorkedGrid);
        Assert.Equal(QsoMergeChoice.Current, result.Resolutions[0].Choice);
        Assert.Equal(QsoMergeChoice.Draft, result.Resolutions[1].Choice);
        Assert.Equal("APP_A", Assert.Single(result.Resolutions[1].Group.ExtraFieldKeys));
        Assert.Equal("mine", draft.Comment);
        Assert.Equal("their value", current.ExtraFields["APP_A"]);
    }

    [Fact]
    public void CoupledFieldsResolveTogetherAndMissingDiffersFromEmpty()
    {
        var original = new QsoRecord { LocalId = "one", Band = Band._20M, FrequencyHz = 14_074_000 };
        var draft = original.Clone();
        draft.Band = Band._40M;
        draft.FrequencyHz = 7_031_250;
        draft.Notes = "";
        var current = original.Clone();
        current.Band = Band._10M;
        current.FrequencyHz = 28_074_000;
        current.Notes = "theirs";
        var conflict = new QsoMergeConflict { CurrentQso = current };
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "band", "frequency_hz" } });
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "notes" } });
        var vm = new QsoConflictResolutionViewModel(original, draft, conflict);

        vm.Groups[0].ChoiceIndex = 0;
        vm.Groups[1].ChoiceIndex = 0;
        var result = vm.BuildResult();

        Assert.Equal(QsoMergeChoice.Draft, result.Resolutions[0].Choice);
        Assert.Collection(result.Resolutions[0].Group.FieldPaths,
            field => Assert.Equal("band", field),
            field => Assert.Equal("frequency_hz", field));
        Assert.Equal(QsoMergeChoice.Draft, result.Resolutions[1].Choice);
        Assert.Contains("not set", vm.Groups[1].OriginalText, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void InvalidMetadataOrUnresolvedChoiceCannotOverwriteData()
    {
        var record = new QsoRecord { LocalId = "one" };
        var bad = new QsoMergeConflict { CurrentQso = record.Clone() };
        bad.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "station_callsign" } });
        Assert.Throws<ArgumentException>(() => new QsoConflictResolutionViewModel(record, record, bad));

        var conflict = new QsoMergeConflict { CurrentQso = record.Clone() };
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "comment" } });
        var vm = new QsoConflictResolutionViewModel(record, record, conflict);
        Assert.Throws<InvalidOperationException>(() => vm.BuildResult());
    }

    [Fact]
    public void ResolutionCopiesSnapshotAndConflictGroups()
    {
        var original = new QsoRecord { LocalId = "one", Comment = "original" };
        var current = original.Clone();
        current.Comment = "current";
        var draft = original.Clone();
        draft.Comment = "draft";
        var conflict = new QsoMergeConflict { CurrentQso = current };
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "comment" } });
        var vm = new QsoConflictResolutionViewModel(original, draft, conflict);
        conflict.CurrentQso.Comment = "later";
        conflict.Groups[0].FieldPaths.Clear();
        vm.Groups[0].ChoiceIndex = 0;

        var result = vm.BuildResult();
        Assert.Equal("current", result.CurrentQso.Comment);
        Assert.Equal("comment", Assert.Single(result.Resolutions[0].Group.FieldPaths));
        result.CurrentQso.Comment = "modified";
        Assert.Equal("current", vm.BuildResult().CurrentQso.Comment);
    }

    [Fact]
    public void EmptyExtraFieldKeyCanBeResolved()
    {
        var original = new QsoRecord { LocalId = "one" };
        original.ExtraFields[""] = "original";
        var draft = original.Clone();
        draft.ExtraFields[""] = "draft";
        var current = original.Clone();
        current.ExtraFields[""] = "current";
        var conflict = new QsoMergeConflict { CurrentQso = current };
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "extra_fields" }, ExtraFieldKeys = { "" } });

        var vm = new QsoConflictResolutionViewModel(original, draft, conflict);
        vm.Groups[0].ChoiceIndex = 0;
        var result = vm.BuildResult();

        Assert.Equal("", Assert.Single(result.Resolutions[0].Group.ExtraFieldKeys));
        Assert.Equal(QsoMergeChoice.Draft, result.Resolutions[0].Choice);
        Assert.Contains("empty", vm.Groups[0].Label, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("original", vm.Groups[0].OriginalText, StringComparison.Ordinal);
        Assert.Contains("draft", vm.Groups[0].DraftText, StringComparison.Ordinal);
        Assert.Contains("current", vm.Groups[0].CurrentText, StringComparison.Ordinal);
    }

    [Fact]
    public void DuplicateFieldOrMapKeyMetadataIsRejected()
    {
        var record = new QsoRecord { LocalId = "one" };
        var conflict = new QsoMergeConflict { CurrentQso = record.Clone() };
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "comment" } });
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "comment" } });
        Assert.Throws<ArgumentException>(() => new QsoConflictResolutionViewModel(record, record, conflict));

        conflict.Groups.Clear();
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "extra_fields" }, ExtraFieldKeys = { "APP_X" } });
        conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "extra_fields" }, ExtraFieldKeys = { "APP_X" } });
        Assert.Throws<ArgumentException>(() => new QsoConflictResolutionViewModel(record, record, conflict));
    }

    [Fact]
    public void WindowRequiresAKeyboardChoiceBeforeApply()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
            }
            var record = new QsoRecord { LocalId = "one", Comment = "before" };
            var draft = record.Clone();
            draft.Comment = "yours";
            var current = record.Clone();
            current.Comment = "current";
            var conflict = new QsoMergeConflict { CurrentQso = current };
            conflict.Groups.Add(new QsoMergeConflictGroup { FieldPaths = { "comment" } });
            var vm = new QsoConflictResolutionViewModel(record, draft, conflict);
            var window = new QsoConflictResolutionWindow(vm);
            window.Show();
            window.Activate();
            try
            {
                Dispatcher.UIThread.RunJobs();
                var apply = window.FindControl<Button>("ApplyChoicesButton")!;
                Assert.False(apply.IsEnabled);
                var choices = window.GetVisualDescendants().OfType<ComboBox>().Single();
                choices.Focus();
                window.KeyPressQwerty(PhysicalKey.ArrowDown, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.ArrowDown, RawInputModifiers.None);
                window.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                Dispatcher.UIThread.RunJobs();
                Assert.True(vm.CanResolve);
                Assert.True(apply.IsEnabled);
            }
            finally
            {
                window.Close();
            }
        });
    }
}
