using System.Threading.Tasks;
using Avalonia.Controls;
using Avalonia.Interactivity;
using QsoRipper.Domain;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Services;

namespace QsoRipper.Gui.Views;

internal sealed partial class QsoConflictResolutionWindow : Window
{
    private readonly QsoConflictResolutionViewModel? _viewModel;

    public QsoConflictResolutionWindow()
    {
        InitializeComponent();
    }

    internal QsoConflictResolutionWindow(QsoConflictResolutionViewModel viewModel)
        : this()
    {
        _viewModel = viewModel;
        DataContext = viewModel;
    }

    internal static Task<QsoConflictResolutionResult?> ShowAsync(
        Window owner, QsoRecord original, QsoRecord draft, QsoMergeConflict conflict)
    {
        var window = new QsoConflictResolutionWindow(new QsoConflictResolutionViewModel(original, draft, conflict));
        return window.ShowDialog<QsoConflictResolutionResult?>(owner);
    }

    private void OnCancel(object? sender, RoutedEventArgs e) => Close(null);

    private void OnApply(object? sender, RoutedEventArgs e)
    {
        if (_viewModel is { CanResolve: true })
        {
            Close(_viewModel.BuildResult());
        }
    }
}
