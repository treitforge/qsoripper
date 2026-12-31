using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Threading;
using QsoRipper.Gui.ViewModels;

namespace QsoRipper.Gui.Views;

internal sealed partial class LiveSpotWindow : Window
{
    private readonly DispatcherTimer _age = new() { Interval = TimeSpan.FromSeconds(5) };
    private bool _tuneHeld;

    public LiveSpotWindow()
    {
        InitializeComponent();
        AddHandler(KeyDownEvent, OnShortcut, RoutingStrategies.Tunnel);
        AddHandler(KeyUpEvent, (_, e) => { if (e.Key == Key.F6) { _tuneHeld = false; } }, RoutingStrategies.Tunnel);
        _age.Tick += (_, _) => (DataContext as LiveSpotPanelViewModel)?.UpdateAge();
    }

    protected override void OnOpened(EventArgs e)
    {
        base.OnOpened(e);
        _age.Start();
        Refresh(this, new RoutedEventArgs());
    }

    protected override void OnClosed(EventArgs e)
    {
        _age.Stop();
        base.OnClosed(e);
    }

    private void OnShortcut(object? sender, KeyEventArgs e)
    {
        if (e.KeyModifiers != KeyModifiers.None || DataContext is not LiveSpotPanelViewModel model)
        {
            return;
        }

        switch (e.Key)
        {
            case Key.Escape:
                Close();
                break;
            case Key.F5:
                Refresh(sender, e);
                break;
            case Key.F6:
                if (!_tuneHeld)
                {
                    _tuneHeld = true;
                    Tune(sender, e);
                }
                break;
            case Key.Space when SpotList.IsKeyboardFocusWithin && model.CanPair:
                model.IncludeCompanion = !model.IncludeCompanion;
                break;
            case Key.Enter when SpotList.IsKeyboardFocusWithin:
                Prepare(sender, e);
                break;
            default:
                return;
        }
        e.Handled = true;
    }

    private async void Refresh(object? sender, RoutedEventArgs e)
    {
        if (DataContext is LiveSpotPanelViewModel model)
        {
            await model.RefreshAsync();
            FocusSelection();
        }
    }

    private async void Tune(object? sender, RoutedEventArgs e)
    {
        if (DataContext is LiveSpotPanelViewModel model)
        {
            await model.TuneAsync();
            FocusSelection();
        }
    }

    private void FocusSelection()
    {
        if (!IsVisible)
        {
            return;
        }
        if (SpotList.SelectedIndex < 0)
        {
            RefreshButton.Focus();
            return;
        }
        SpotList.ScrollIntoView(SpotList.SelectedIndex);
        SpotList.UpdateLayout();
        SpotList.ContainerFromIndex(SpotList.SelectedIndex)?.Focus();
    }

    private void Prepare(object? sender, RoutedEventArgs e)
    {
        if (DataContext is LiveSpotPanelViewModel model && model.Prepare())
        {
            Close();
        }
    }

    private void ReturnToLog(object? sender, RoutedEventArgs e) => Close();
}
