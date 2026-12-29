using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Platform.Storage;
using QsoRipper.Gui.ViewModels;

namespace QsoRipper.Gui.Views;

internal sealed partial class ActivationWindow : Window
{
    public ActivationWindow()
    {
        InitializeComponent();
        AddHandler(KeyDownEvent, OnShortcut, RoutingStrategies.Tunnel);
    }

    protected override async void OnOpened(EventArgs e)
    {
        base.OnOpened(e);
        if (DataContext is ActivationPanelViewModel model)
        {
            model.SiteAccepted += OnSiteAccepted;
            await model.OpenAsync();
            if (IsVisible)
            { VisitReferences.Focus(); }
        }
    }

    protected override void OnClosed(EventArgs e)
    {
        if (DataContext is ActivationPanelViewModel model)
        { model.SiteAccepted -= OnSiteAccepted; }
        base.OnClosed(e);
    }

    private void OnSiteAccepted(object? sender, EventArgs e) => Close();

    private void ReturnToLog(object? sender, RoutedEventArgs e) => Close();

    private async void ExportAdif(object? sender, RoutedEventArgs e)
    {
        if (DataContext is not ActivationPanelViewModel { SelectedVisit: { } visit } model)
        { return; }
        if (!StorageProvider.CanSave)
        {
            model.Message = "Use activation export in the CLI. File selection is unavailable.";
            return;
        }
        try
        {
            var file = await StorageProvider.SaveFilePickerAsync(new FilePickerSaveOptions
            {
                Title = "Export this visit to a new ADIF file",
                SuggestedFileName = $"activation-{visit.Session.SessionId}.adi",
                DefaultExtension = "adi",
                FileTypeChoices = [new FilePickerFileType("ADIF") { Patterns = ["*.adi", "*.adif"] }],
            });
            if (file is null)
            { return; }
            using (file)
            {
                if (file.TryGetLocalPath() is not { } path || model.SelectedVisit != visit)
                { model.Message = "Select a visit and a new local file."; return; }
                await model.ExportAsync(path);
            }
        }
        catch (Exception ex) when (ex is InvalidOperationException or IOException or UnauthorizedAccessException or NotSupportedException)
        { model.Message = "File selection is unavailable. Use activation export in the CLI."; }
    }

    private async void OnShortcut(object? sender, KeyEventArgs e)
    {
        if (DataContext is not ActivationPanelViewModel model)
        { return; }
        if (e.Key == Key.Escape)
        {
            e.Handled = true;
            if (model.HasConfirmation)
            { model.CancelLinkCommand.Execute(null); }
            else
            { Close(); }
            return;
        }
        if (model.Busy)
        { return; }
        if (e.KeyModifiers == KeyModifiers.Control)
        {
            switch (e.Key)
            {
                case Key.F:
                    SiteQuery.Focus();
                    SiteQuery.SelectAll();
                    break;
                case Key.L:
                    VisitReferences.Focus();
                    VisitReferences.SelectAll();
                    break;
                case Key.G:
                    model.UseWorkedCommand.Execute(null);
                    break;
                case Key.Enter:
                    model.StartCommand.Execute(null);
                    break;
                default:
                    return;
            }
        }
        else if (e.Key == Key.F5)
        { model.RefreshCommand.Execute(null); }
        else if (e.Key == Key.Enter && SiteQuery.IsFocused)
        {
            e.Handled = true;
            await model.SearchCommand.ExecuteAsync(null);
            if (model.HasSite && IsVisible)
            {
                SiteResults.ScrollIntoView(0);
                SiteResults.UpdateLayout();
                SiteResults.ContainerFromIndex(0)?.Focus();
            }
            else if (IsVisible)
            { SiteQuery.Focus(); }
        }
        else if (e.Key == Key.Enter && SiteResults.IsKeyboardFocusWithin)
        {
            model.UseLocalCommand.Execute(null);
            VisitReferences.Focus();
        }
        else
        { return; }
        e.Handled = true;
    }
}
