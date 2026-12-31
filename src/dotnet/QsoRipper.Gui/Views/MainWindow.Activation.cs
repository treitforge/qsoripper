using Avalonia.Controls;
using Avalonia.Interactivity;
using Avalonia.VisualTree;

namespace QsoRipper.Gui.Views;

internal sealed partial class MainWindow
{
    private void FocusWorkedSites()
    {
        if (_viewModel?.IsFullQsoCardOpen == true)
        {
            this.GetVisualDescendants().OfType<FullQsoCardView>().LastOrDefault()?.FocusWorkedSites();
        }
        else
        {
            var field = this.FindControl<TextBox>("LoggerWorkedSitesBox");
            field?.Focus();
            field?.SelectAll();
        }
    }

    private void OnActivationClick(object? sender, RoutedEventArgs e) => OpenActivations(sender, e);

    private async void OnLiveSpotsClick(object? sender, RoutedEventArgs e)
    {
        if (_viewModel is not { } main || main.IsWizardOpen || main.IsEngineSwitching ||
            OwnedWindows.OfType<LiveSpotWindow>().Any(w => w.IsVisible) ||
            (IsAnyOverlayOpen(includeInspector: false) && !main.IsFullQsoCardOpen))
        {
            return;
        }
        var focus = FocusManager?.GetFocusedElement();
        using var model = main.OpenLiveSpots();
        if (model is null)
        {
            main.Logger.LogStatusText = "This engine does not support live spots.";
            return;
        }
        var window = new LiveSpotWindow { DataContext = model };
        await window.ShowDialog(this);
        if (!model.Prepared)
        {
            focus?.Focus();
        }
        else if (main.IsFullQsoCardOpen)
        {
            FocusFullQsoCard();
        }
        else
        {
            main.Logger.FocusLogger();
        }
    }

    private async void OpenActivations(object? sender, EventArgs e)
    {
        if (_viewModel is not { } main || main.IsWizardOpen || main.IsEngineSwitching || OwnedWindows.OfType<ActivationWindow>().Any(w => w.IsVisible) ||
            (IsAnyOverlayOpen(includeInspector: false) && !main.IsFullQsoCardOpen) || main.FullQsoCard is { IsSaving: true } or { HasPendingCreate: true })
        { return; }
        var focus = FocusManager?.GetFocusedElement();
        using var model = main.OpenActivationPanel();
        if (model is null)
        {
            main.Logger.LogStatusText = "This engine does not support POTA or SOTA.";
            return;
        }
        var window = new ActivationWindow { DataContext = model };
        model.ContextChanged += OnContextChanged;
        try
        { await window.ShowDialog(this); }
        finally
        { model.ContextChanged -= OnContextChanged; }
        if (model.UseWorkedRequested)
        { FocusWorkedSites(); }
        else
        { focus?.Focus(); }
        _ = main.RefreshActivationAsync(refreshLocation: true);

        void OnContextChanged(object? s, EventArgs args) => _ = main.RefreshActivationAsync(refreshLocation: true);
    }
}
